use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, LengthLimitError, Limited};
use hyper::{
    HeaderMap, Method, Request,
    body::Incoming,
    header::{AUTHORIZATION, CONTENT_TYPE},
};
use rentnerproxy_app_contracts::MAX_JSON_BYTES;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::time::timeout;

use super::{
    ApiRequest, App, AppProblem, Lifecycle, LifecycleChange, ProviderInvocation, Scope, State,
    response::{self, Reply},
};
use crate::{
    headers::{has_media_type, unique},
    provider_result_answers, wire,
};

const BODY_TIMEOUT: Duration = Duration::from_secs(10);
const IDEMPOTENCY_KEY: &str = "idempotency-key";

enum Route<'a> {
    Health,
    Ready,
    Lifecycle(Lifecycle),
    Api(&'a str),
    Provider(&'a str),
}

impl<'a> Route<'a> {
    fn of(path: &'a str) -> Option<Self> {
        Some(match path {
            "/app/v1/health" => Self::Health,
            "/app/v1/ready" => Self::Ready,
            "/app/v1/lifecycle/activate" => Self::Lifecycle(Lifecycle::Activate),
            "/app/v1/lifecycle/drain" => Self::Lifecycle(Lifecycle::Drain),
            "/app/v1/lifecycle/deactivate" => Self::Lifecycle(Lifecycle::Deactivate),
            _ => {
                if let Some(operation) = path.strip_prefix("/app/v1/api/") {
                    Self::Api(operation)
                } else {
                    Self::Provider(path.strip_prefix("/app/v1/providers/")?)
                }
            }
        })
    }

    fn method(&self) -> (Method, &'static str) {
        match self {
            Self::Health | Self::Ready => (Method::GET, "GET"),
            Self::Lifecycle(_) | Self::Api(_) | Self::Provider(_) => (Method::POST, "POST"),
        }
    }
}

impl Scope {
    /// The app credential in constant time, the installation and the generation, each exactly
    /// once.
    fn admits(&self, headers: &HeaderMap) -> bool {
        let matches = |name: &str, expected: &str| {
            unique(headers, name).is_some_and(|value| value.as_bytes() == expected.as_bytes())
        };
        let authorized = unique(headers, AUTHORIZATION.as_str())
            .is_some_and(|value| bool::from(value.as_bytes().ct_eq(&self.authorization)));
        authorized
            & matches("x-app-installation", &self.installation)
            & matches("x-app-generation", &self.generation)
    }
}

fn not_found() -> AppProblem {
    AppProblem::not_found()
}

pub(super) async fn handle<A: App>(state: &State<A>, request: Request<Incoming>) -> Reply {
    match route(state, request).await {
        Ok(reply) => reply,
        Err(problem) => response::problem(state.contracts, &problem),
    }
}

async fn route<A: App>(state: &State<A>, request: Request<Incoming>) -> Result<Reply, AppProblem> {
    if !state.scope.admits(request.headers()) {
        return Err(AppProblem::new(
            403,
            "scopeDenied",
            "Installation context rejected",
        ));
    }
    let uri = request.uri();
    if uri.query().is_some() || uri.scheme().is_some() || uri.authority().is_some() {
        return Err(not_found());
    }
    let path = uri.path().to_owned();
    let route = Route::of(&path).ok_or_else(not_found)?;
    // An unknown operation or provider is not found, whatever the method.
    let provider = match route {
        Route::Api(operation_id) => {
            if state
                .contracts
                .validate("RecordId", &Value::from(operation_id))
                .is_err()
            {
                return Err(not_found());
            }
            None
        }
        Route::Provider(provider_id) => Some(
            state
                .providers
                .iter()
                .find(|provider| provider.id() == provider_id)
                .ok_or_else(not_found)?
                .clone(),
        ),
        Route::Health | Route::Ready | Route::Lifecycle(_) => None,
    };
    let (method, allow) = route.method();
    if request.method() != method {
        return Ok(response::method_not_allowed(allow));
    }
    match (route, provider) {
        (Route::Health, _) => {
            if !state.app.healthy().await {
                return Err(AppProblem::new(503, "unhealthy", "The app is unhealthy"));
            }
            Ok(response::json_value(&json!({ "healthy": true })))
        }
        (Route::Ready, _) => {
            if !state.app.ready().await {
                return Err(AppProblem::new(503, "notReady", "The app is not ready"));
            }
            Ok(response::json(state.readiness.clone()))
        }
        (Route::Lifecycle(lifecycle), _) => {
            let idempotency_key = idempotency_key(state, request.headers())?;
            // Lifecycle changes carry no body.
            read_body(request.into_body(), 0).await?;
            let change = LifecycleChange {
                lifecycle,
                idempotency_key,
            };
            state.app.lifecycle(change).await?;
            Ok(response::no_content())
        }
        (Route::Api(operation_id), _) => {
            let idempotency_key = idempotency_key(state, request.headers())?;
            let payload = json_body(state, request, "AppApiPayload").await?;
            let request = ApiRequest {
                operation_id: operation_id.to_owned(),
                idempotency_key,
                payload,
            };
            let result = state.app.call(request).await?;
            // The gateway checks results against the installed package API; the object shape
            // is the part every operation shares.
            state
                .contracts
                .validate("AppApiPayload", &result)
                .map_err(|_| AppProblem::internal())?;
            bounded_json(&result)
        }
        (Route::Provider(_), Some(provider)) => {
            let idempotency_key = idempotency_key(state, request.headers())?;
            let invocation = json_body(state, request, "ProviderRequest").await?;
            if invocation["profile"] != provider.profile() {
                return Err(AppProblem::invalid_request(
                    "The request concerns another profile",
                ));
            }
            let profile = provider.profile().to_owned();
            let invocation = ProviderInvocation {
                provider,
                idempotency_key,
                request: invocation,
            };
            let payload = state.app.invoke_provider(invocation.clone()).await?;
            let result = json!({ "profile": profile, "payload": payload });
            // The platform rejects a result that is invalid or answers another request, so the
            // app never sends one.
            if state.contracts.validate("ProviderResult", &result).is_err()
                || !provider_result_answers(&invocation.request, &result)
            {
                return Err(AppProblem::internal());
            }
            bounded_json(&result)
        }
        (Route::Provider(_), None) => Err(not_found()),
    }
}

/// Answer a result only within the JSON size limit: the platform discards a larger reply.
fn bounded_json(result: &Value) -> Result<Reply, AppProblem> {
    let body = serde_json::to_vec(result).map_err(|_| AppProblem::internal())?;
    if body.len() > MAX_JSON_BYTES {
        return Err(AppProblem::internal());
    }
    Ok(response::json(Bytes::from(body)))
}

fn idempotency_key<A>(state: &State<A>, headers: &HeaderMap) -> Result<String, AppProblem> {
    unique(headers, IDEMPOTENCY_KEY)
        .and_then(|value| value.to_str().ok())
        .filter(|key| {
            state
                .contracts
                .validate("RecordId", &Value::from(*key))
                .is_ok()
        })
        .map(str::to_owned)
        .ok_or_else(|| AppProblem::invalid_request("Invalid idempotency key"))
}

/// Read a JSON request body within the body limit and validate it against `schema`.
async fn json_body<A>(
    state: &State<A>,
    request: Request<Incoming>,
    schema: &str,
) -> Result<Value, AppProblem> {
    if !has_media_type(request.headers(), CONTENT_TYPE.as_str(), "application/json") {
        return Err(AppProblem::new(
            415,
            "unsupportedMediaType",
            "Expected a JSON request",
        ));
    }
    let body = read_body(request.into_body(), state.body_limit).await?;
    wire::parse(&body)
        .filter(|document| state.contracts.validate(schema, document).is_ok())
        .ok_or_else(|| AppProblem::invalid_request("Invalid request body"))
}

async fn read_body(body: Incoming, limit: usize) -> Result<Bytes, AppProblem> {
    match timeout(BODY_TIMEOUT, Limited::new(body, limit).collect()).await {
        Ok(Ok(collected)) => Ok(collected.to_bytes()),
        Ok(Err(error)) if error.is::<LengthLimitError>() => Err(AppProblem::new(
            413,
            "payloadTooLarge",
            "The request body exceeds the size limit",
        )),
        Ok(Err(_)) | Err(_) => Err(AppProblem::invalid_request(
            "The request body is incomplete",
        )),
    }
}
