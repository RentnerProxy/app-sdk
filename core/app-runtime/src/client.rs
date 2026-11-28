mod context;
mod error;
mod events;
mod operation;
mod sse;
mod transport;

use std::{
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use bytes::Bytes;
use http_body_util::Full;
use hyper::{
    Method, Request,
    header::{AUTHORIZATION, CONTENT_TYPE, HOST, HeaderName, HeaderValue},
};
use rentnerproxy_app_contracts::{
    ContractError, DEFAULT_DEADLINE_MS, HttpMethod, HttpOperation, HttpRequestOptions, HttpSocket,
    ProtocolContracts,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::time::{sleep, timeout};

pub use context::{Capability, ContextError};
pub use error::{ApiError, BoxError, EventError, PlatformError};
pub use events::{EventHandler, EventStream, FollowError, PlatformEvent};
pub use operation::{Operation, OperationStatus};

use crate::{Bootstrap, Problem, contracts, secret::Secret, wire};

const INSTALLATION: HeaderName = HeaderName::from_static("x-app-installation");
const GENERATION: HeaderName = HeaderName::from_static("x-app-generation");
const DEADLINE: Duration = Duration::from_millis(DEFAULT_DEADLINE_MS);

/// Create a key once per intended change and reuse it for every retry, also after a restart.
/// The platform then applies the change once; the same key with different input conflicts
/// (409).
pub fn new_idempotency_key() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Where and as whom a client calls the platform API: the core socket, the core credential and
/// the installation generation. [`Bootstrap`] provides all of them.
#[derive(Debug, Clone)]
pub struct PlatformBinding {
    core_socket: PathBuf,
    core_credential: Secret,
    installation_id: String,
    generation: u64,
}

impl PlatformBinding {
    pub fn new(
        core_socket: impl Into<PathBuf>,
        core_credential: impl Into<String>,
        installation_id: impl Into<String>,
        generation: u64,
    ) -> Self {
        Self {
            core_socket: core_socket.into(),
            core_credential: Secret::new(core_credential.into()),
            installation_id: installation_id.into(),
            generation,
        }
    }
}

impl From<&Bootstrap> for PlatformBinding {
    fn from(bootstrap: &Bootstrap) -> Self {
        Self::new(
            bootstrap.core_socket(),
            bootstrap.core_credential(),
            bootstrap.installation_id(),
            bootstrap.generation(),
        )
    }
}

/// The controls of one platform call. Which ones an operation needs is declared by its
/// [`HttpOperation::descriptor`]; the call rejects missing or undeclared controls.
#[derive(Debug, Default, Clone, Copy)]
pub struct CallOptions<'a> {
    path_parameter: Option<&'a str>,
    idempotency_key: Option<&'a str>,
    body: Option<&'a Value>,
}

impl<'a> CallOptions<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The value of the operation's path parameter, such as an operation ID.
    pub fn path_parameter(mut self, value: &'a str) -> Self {
        self.path_parameter = Some(value);
        self
    }

    /// The key of the intended change. Reuse it for every retry of the same change.
    pub fn idempotency_key(mut self, key: &'a str) -> Self {
        self.idempotency_key = Some(key);
        self
    }

    /// The JSON request document.
    pub fn body(mut self, body: &'a Value) -> Self {
        self.body = Some(body);
        self
    }
}

/// A client of the platform API on `core.sock`.
///
/// Requests and replies are validated against the bundled contract. Reads and changes with an
/// idempotency key repeat with the same key while the platform is briefly unreachable, so a
/// change never applies twice. Cloning is cheap and shares the binding.
#[derive(Debug, Clone)]
pub struct PlatformClient {
    inner: Arc<Inner>,
}

struct Inner {
    socket: PathBuf,
    authorization: HeaderValue,
    installation: HeaderValue,
    generation: HeaderValue,
    contracts: &'static ProtocolContracts,
}

impl fmt::Debug for Inner {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Inner")
            .field("socket", &self.socket)
            .finish_non_exhaustive()
    }
}

/// One request, prepared once and sent again unchanged by every attempt.
struct Prepared {
    method: Method,
    path: String,
    headers: Vec<(&'static str, String)>,
    body: Option<Bytes>,
}

enum Exchange {
    Reply {
        status: u16,
        body: Option<Bytes>,
    },
    /// A repeatable call met a platform that is briefly unavailable (503 or 504).
    Unavailable,
}

impl PlatformClient {
    /// # Errors
    ///
    /// Returns [`ContractError::InvalidSchema`] when the bundled contract cannot be compiled,
    /// and [`ContractError::InvalidShape`] for a credential or installation ID that cannot be
    /// sent as a header.
    pub fn new(binding: PlatformBinding) -> Result<Self, ContractError> {
        let header = |value: &str| {
            let mut header =
                HeaderValue::from_str(value).map_err(|_| ContractError::InvalidShape)?;
            header.set_sensitive(true);
            Ok::<_, ContractError>(header)
        };
        Ok(Self {
            inner: Arc::new(Inner {
                authorization: header(&format!("Bearer {}", binding.core_credential.expose()))?,
                installation: header(&binding.installation_id)?,
                generation: header(&binding.generation.to_string())?,
                socket: binding.core_socket,
                contracts: contracts()?,
            }),
        })
    }

    /// Create the client of the installation generation this process serves.
    ///
    /// # Errors
    ///
    /// See [`PlatformClient::new`].
    pub fn from_bootstrap(bootstrap: &Bootstrap) -> Result<Self, ContractError> {
        Self::new(PlatformBinding::from(bootstrap))
    }

    pub fn core_socket(&self) -> &Path {
        &self.inner.socket
    }

    /// Call a platform operation on `core.sock` and return its validated JSON result, or `None`
    /// for an operation that succeeds without a body.
    ///
    /// The call has the contract's default deadline of 10 seconds; drop the future to cancel it
    /// earlier. GET requests and changes with an idempotency key repeat with the same key after
    /// transport failures and 503 or 504 replies, with a backoff from 25 ms up to 1 s. Other
    /// failures are final: platform problems, undecodable or invalid replies and replies over
    /// the size limit fail the same way again.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::Contract`] for an app socket operation, the event subscription
    /// (use [`PlatformClient::events`]), invalid controls or an invalid reply, and the other
    /// [`PlatformError`] variants for problems, transport failures and the deadline.
    pub async fn call(
        &self,
        operation: HttpOperation,
        options: CallOptions<'_>,
    ) -> Result<Option<Value>, PlatformError> {
        let descriptor = operation.descriptor();
        if descriptor.socket != HttpSocket::Core || descriptor.event.is_some() {
            return Err(ContractError::InvalidShape.into());
        }
        let prepared = self.prepare(operation, options, None)?;
        let repeatable = prepared.method == Method::GET || options.idempotency_key.is_some();
        let attempts = async {
            let mut attempt = 0_u32;
            loop {
                match self.exchange(&prepared, repeatable).await {
                    Ok(Exchange::Reply { status, body }) => {
                        return self.result(operation, status, body.as_deref());
                    }
                    Ok(Exchange::Unavailable) => {}
                    // Only the transport can fail while sending and receiving, besides the
                    // size limit, which is final.
                    Err(error @ PlatformError::Transport(_)) if !repeatable => return Err(error),
                    Err(PlatformError::Transport(_)) => {}
                    Err(error) => return Err(error),
                }
                sleep(Duration::from_millis((25_u64 << attempt.min(6)).min(1_000))).await;
                attempt = attempt.saturating_add(1);
            }
        };
        timeout(DEADLINE, attempts)
            .await
            .map_err(|_| PlatformError::Deadline)?
    }

    /// Call a platform operation and deserialize its validated result into the app's own type.
    /// An operation without a result body deserializes from `null`, so `()` fits it.
    ///
    /// # Errors
    ///
    /// The errors of [`PlatformClient::call`], and [`PlatformError::Decode`] when the result
    /// does not fit `T`.
    pub async fn call_as<T: DeserializeOwned>(
        &self,
        operation: HttpOperation,
        options: CallOptions<'_>,
    ) -> Result<T, PlatformError> {
        let result = self.call(operation, options).await?.unwrap_or(Value::Null);
        serde_json::from_value(result).map_err(PlatformError::Decode)
    }

    fn prepare(
        &self,
        operation: HttpOperation,
        options: CallOptions<'_>,
        resume_cursor: Option<&str>,
    ) -> Result<Prepared, PlatformError> {
        let request = self.inner.contracts.prepare_http_request(
            operation,
            HttpRequestOptions {
                path_value: options.path_parameter,
                idempotency_key: options.idempotency_key,
                resume_cursor,
                body: options.body,
            },
        )?;
        let body = request
            .body()
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|_| ContractError::InvalidShape)?;
        Ok(Prepared {
            method: match request.method() {
                HttpMethod::Get => Method::GET,
                HttpMethod::Post => Method::POST,
            },
            path: request.path().to_owned(),
            headers: request
                .headers()
                .map(|(name, value)| (name, value.to_owned()))
                .collect(),
            body: body.map(Bytes::from),
        })
    }

    fn request(&self, prepared: &Prepared) -> Result<Request<Full<Bytes>>, PlatformError> {
        let mut builder = Request::builder()
            .method(prepared.method.clone())
            .uri(prepared.path.as_str())
            .header(HOST, "localhost")
            .header(AUTHORIZATION, &self.inner.authorization)
            .header(INSTALLATION, &self.inner.installation)
            .header(GENERATION, &self.inner.generation);
        for (name, value) in &prepared.headers {
            builder = builder.header(*name, value.as_str());
        }
        if prepared.body.is_some() {
            builder = builder.header(CONTENT_TYPE, "application/json");
        }
        builder
            .body(Full::new(prepared.body.clone().unwrap_or_default()))
            .map_err(|_| ContractError::InvalidShape.into())
    }

    async fn exchange(
        &self,
        prepared: &Prepared,
        repeatable: bool,
    ) -> Result<Exchange, PlatformError> {
        let (response, _connection) = transport::send(&self.inner.socket, self.request(prepared)?)
            .await
            .map_err(PlatformError::Transport)?;
        let status = response.status().as_u16();
        if repeatable && matches!(status, 503 | 504) {
            return Ok(Exchange::Unavailable);
        }
        if status == 204 {
            return Ok(Exchange::Reply { status, body: None });
        }
        let body = transport::collect(response.into_body()).await?;
        Ok(Exchange::Reply {
            status,
            body: (!body.is_empty()).then_some(body),
        })
    }

    /// Decode and validate a reply. Decoding, contract and platform failures are final: the
    /// same reply fails again.
    fn result(
        &self,
        operation: HttpOperation,
        status: u16,
        body: Option<&[u8]>,
    ) -> Result<Option<Value>, PlatformError> {
        let document = body
            .map(|bytes| wire::parse(bytes).ok_or(PlatformError::Response(operation)))
            .transpose()?;
        self.inner
            .contracts
            .validate_http_response(operation, status, document.as_ref())?;
        if status == operation.descriptor().success_status {
            return Ok(document);
        }
        let problem = document
            .as_ref()
            .and_then(Problem::from_document)
            .ok_or(ContractError::InvalidShape)?;
        Err(PlatformError::Api(ApiError::new(operation, problem)))
    }
}
