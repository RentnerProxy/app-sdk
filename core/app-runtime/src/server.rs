mod response;
mod routes;

use std::{
    borrow::Cow, convert::Infallible, error::Error, fmt, fs, future::Future, io,
    os::unix::fs::PermissionsExt, path::PathBuf, pin::pin, sync::Arc, time::Duration,
};

use bytes::Bytes;
use hyper::{server::conn::http1, service::service_fn};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    server::graceful::GracefulShutdown,
};
use rentnerproxy_app_contracts::{ContractError, ProtocolContracts};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::{net::UnixListener, sync::Semaphore, task::JoinSet, time::sleep};

use crate::{Bootstrap, MAX_JSON_BYTES, ProviderRegistration, contracts};

const MAX_CONNECTIONS: usize = 32;
const MAX_HEADER_BYTES: usize = 16_384;
const HEADER_TIMEOUT: Duration = Duration::from_secs(5);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);

/// The operations an app serves on `app.sock`. Every method has a default, so an app
/// implements only what it offers. Implement the methods with `async fn`.
///
/// The server authenticates every request and validates documents in both directions before
/// a method runs and before its result is answered.
pub trait App: Send + Sync + 'static {
    /// Whether the process is healthy (`GET /app/v1/health`).
    fn healthy(&self) -> impl Future<Output = bool> + Send {
        async { true }
    }

    /// Whether the app can serve its operations now, for example because its database is
    /// reachable (`GET /app/v1/ready`). The readiness document itself is fixed at bind.
    fn ready(&self) -> impl Future<Output = bool> + Send {
        async { true }
    }

    /// Run an app-owned operation declared by the package (`POST /app/v1/api/{operationId}`)
    /// and return its JSON object result. Operations the app does not know answer with
    /// [`AppProblem::not_found`].
    fn call(&self, request: ApiRequest) -> impl Future<Output = Result<Value, AppProblem>> + Send {
        drop(request);
        async { Err(AppProblem::not_found()) }
    }

    /// Run a provider operation (`POST /app/v1/providers/{providerId}`) and return the result
    /// payload. The server wraps it with the provider profile and answers only a valid result
    /// that answers the request.
    fn invoke_provider(
        &self,
        invocation: ProviderInvocation,
    ) -> impl Future<Output = Result<Value, AppProblem>> + Send {
        drop(invocation);
        async { Err(AppProblem::not_found()) }
    }

    /// Activate, drain or deactivate this generation (`POST /app/v1/lifecycle/...`). Repeated
    /// changes carry the same idempotency key. The default accepts every change.
    fn lifecycle(
        &self,
        change: LifecycleChange,
    ) -> impl Future<Output = Result<(), AppProblem>> + Send {
        drop(change);
        async { Ok(()) }
    }
}

/// Serve an app whose state other tasks share, such as an event follower.
impl<T: App> App for Arc<T> {
    fn healthy(&self) -> impl Future<Output = bool> + Send {
        T::healthy(self)
    }

    fn ready(&self) -> impl Future<Output = bool> + Send {
        T::ready(self)
    }

    fn call(&self, request: ApiRequest) -> impl Future<Output = Result<Value, AppProblem>> + Send {
        T::call(self, request)
    }

    fn invoke_provider(
        &self,
        invocation: ProviderInvocation,
    ) -> impl Future<Output = Result<Value, AppProblem>> + Send {
        T::invoke_provider(self, invocation)
    }

    fn lifecycle(
        &self,
        change: LifecycleChange,
    ) -> impl Future<Output = Result<(), AppProblem>> + Send {
        T::lifecycle(self, change)
    }
}

/// A lifecycle step of the installation generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    Activate,
    Drain,
    Deactivate,
}

/// A lifecycle change the platform requests.
#[derive(Debug, Clone)]
pub struct LifecycleChange {
    lifecycle: Lifecycle,
    idempotency_key: String,
}

impl LifecycleChange {
    pub fn lifecycle(&self) -> Lifecycle {
        self.lifecycle
    }

    pub fn idempotency_key(&self) -> &str {
        &self.idempotency_key
    }
}

/// A call of an app-owned operation, with its validated JSON object payload.
#[derive(Debug, Clone)]
pub struct ApiRequest {
    operation_id: String,
    idempotency_key: String,
    payload: Value,
}

impl ApiRequest {
    /// The operation ID from the path, such as `save-greeting`.
    pub fn operation_id(&self) -> &str {
        &self.operation_id
    }

    /// The key of the intended change. A repeated request with the same key and payload must
    /// apply once.
    pub fn idempotency_key(&self) -> &str {
        &self.idempotency_key
    }

    /// The JSON object payload.
    pub fn payload(&self) -> &Value {
        &self.payload
    }

    /// Deserialize the payload into the operation's own type.
    ///
    /// # Errors
    ///
    /// Returns [`AppProblem::invalid_request`] when the payload does not fit `T`.
    pub fn payload_as<T: DeserializeOwned>(&self) -> Result<T, AppProblem> {
        T::deserialize(&self.payload).map_err(|_| AppProblem::invalid_request("Invalid payload"))
    }
}

/// An invocation of a registered provider, with its validated `ProviderRequest`.
#[derive(Debug, Clone)]
pub struct ProviderInvocation {
    provider: ProviderRegistration,
    idempotency_key: String,
    request: Value,
}

impl ProviderInvocation {
    pub fn provider(&self) -> &ProviderRegistration {
        &self.provider
    }

    pub fn idempotency_key(&self) -> &str {
        &self.idempotency_key
    }

    /// The request payload of the provider profile, such as `{"limit": 100}` for `monitoring`.
    pub fn payload(&self) -> &Value {
        &self.request["payload"]
    }

    /// The whole `ProviderRequest` document with `profile` and `payload`.
    pub fn request(&self) -> &Value {
        &self.request
    }
}

/// A failure the app answers as an RFC 9457 problem. The code is a stable machine code such as
/// `greetingTooLong`, the title a short summary without private details. A problem the contract
/// rejects is answered as `500 internalError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppProblem {
    status: u16,
    code: Cow<'static, str>,
    title: Cow<'static, str>,
}

impl AppProblem {
    pub fn new(
        status: u16,
        code: impl Into<Cow<'static, str>>,
        title: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            status,
            code: code.into(),
            title: title.into(),
        }
    }

    /// `400 invalidRequest`.
    pub fn invalid_request(title: impl Into<Cow<'static, str>>) -> Self {
        Self::new(400, "invalidRequest", title)
    }

    /// `404 notFound` for an unknown operation.
    pub fn not_found() -> Self {
        Self::new(404, "notFound", "Operation not found")
    }

    /// `409 conflict`, for example for a change based on outdated state.
    pub fn conflict(title: impl Into<Cow<'static, str>>) -> Self {
        Self::new(409, "conflict", title)
    }

    /// `503 unavailable`, for a dependency that is briefly unavailable.
    pub fn unavailable(title: impl Into<Cow<'static, str>>) -> Self {
        Self::new(503, "unavailable", title)
    }

    /// `500 internalError`.
    pub fn internal() -> Self {
        Self::new(500, "internalError", "App operation failed")
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn title(&self) -> &str {
        &self.title
    }
}

impl fmt::Display for AppProblem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}: {}", self.status, self.code, self.title)
    }
}

impl Error for AppProblem {}

/// The readiness document of this generation: the data version and the providers. The
/// platform records the first advertised providers for the whole generation, so they are fixed
/// when the server binds.
#[derive(Debug, Clone, Default)]
pub struct Readiness {
    data_version: Option<u32>,
    providers: Vec<ProviderRegistration>,
}

impl Readiness {
    /// An app without persisted data and without providers.
    pub fn new() -> Self {
        Self::default()
    }

    /// The data version the app's state and migrations have reached, as `data.targetVersion`
    /// in the manifest declares it.
    pub fn data_version(mut self, version: u32) -> Self {
        self.data_version = Some(version);
        self
    }

    /// Advertise a provider. IDs must be unique, at most 32 providers.
    pub fn provider(mut self, registration: ProviderRegistration) -> Self {
        self.providers.push(registration);
        self
    }

    fn document(&self, protocol_version: &str) -> Value {
        let mut document = json!({
            "ready": true,
            "protocolVersion": protocol_version,
            "providers": self.providers.iter().map(ProviderRegistration::document).collect::<Vec<_>>(),
        });
        if let Some(version) = self.data_version {
            document["dataVersion"] = version.into();
        }
        document
    }
}

/// Why the server cannot start.
#[derive(Debug)]
#[non_exhaustive]
pub enum ServerError {
    /// The readiness document violates the contract, for example with a duplicate provider ID.
    InvalidReadiness(ContractError),
    /// The bundled contract cannot be compiled.
    Contracts(ContractError),
    /// The app socket cannot be bound or protected.
    Bind(io::Error),
}

impl fmt::Display for ServerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidReadiness(_) => "The readiness document violates the app contract",
            Self::Contracts(_) => "The app contract cannot be compiled",
            Self::Bind(_) => "The app socket cannot be bound",
        })
    }
}

impl Error for ServerError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidReadiness(error) | Self::Contracts(error) => Some(error),
            Self::Bind(error) => Some(error),
        }
    }
}

/// The installation scope every request must carry.
struct Scope {
    authorization: Vec<u8>,
    installation: String,
    generation: String,
}

struct State<A> {
    app: A,
    scope: Scope,
    readiness: Bytes,
    providers: Vec<ProviderRegistration>,
    body_limit: usize,
    contracts: &'static ProtocolContracts,
}

/// The server of `app.sock`.
///
/// It authenticates every request with the app credential, installation and generation, serves
/// health, readiness and lifecycle changes, and dispatches app operations and provider
/// invocations to the [`App`]. Failures are answered as `application/problem+json`.
pub struct AppServer<A> {
    listener: UnixListener,
    socket: PathBuf,
    state: State<A>,
}

impl<A> fmt::Debug for AppServer<A> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AppServer")
            .field("socket", &self.socket)
            .finish_non_exhaustive()
    }
}

impl<A: App> AppServer<A> {
    /// Check the readiness document and bind `app.sock` with mode `0660`, so the platform can
    /// connect. Call it inside a Tokio runtime.
    ///
    /// # Errors
    ///
    /// Returns [`ServerError::InvalidReadiness`] for a readiness document the contract rejects
    /// and [`ServerError::Bind`] when the socket cannot be bound or protected.
    pub fn bind(bootstrap: &Bootstrap, readiness: Readiness, app: A) -> Result<Self, ServerError> {
        let contracts = contracts().map_err(ServerError::Contracts)?;
        let document = readiness.document(bootstrap.versions().reported_protocol());
        contracts
            .validate("AppReadiness", &document)
            .map_err(ServerError::InvalidReadiness)?;
        let socket = bootstrap.app_socket().to_path_buf();
        let listener = UnixListener::bind(&socket).map_err(ServerError::Bind)?;
        // The platform starts the app with umask 0077; the platform side needs group access.
        if let Err(error) = fs::set_permissions(&socket, fs::Permissions::from_mode(0o660)) {
            drop(listener);
            let _ = fs::remove_file(&socket);
            return Err(ServerError::Bind(error));
        }
        Ok(Self {
            listener,
            socket,
            state: State {
                app,
                scope: Scope {
                    authorization: format!("Bearer {}", bootstrap.app_credential()).into_bytes(),
                    installation: bootstrap.installation_id().to_owned(),
                    generation: bootstrap.generation().to_string(),
                },
                readiness: Bytes::from(document.to_string()),
                providers: readiness.providers,
                body_limit: MAX_JSON_BYTES,
                contracts,
            },
        })
    }

    /// Lower the body limit of app operations and provider invocations below the contract's
    /// 1 MiB.
    pub fn body_limit(mut self, bytes: usize) -> Self {
        self.state.body_limit = bytes.min(MAX_JSON_BYTES);
        self
    }

    /// Serve until `shutdown` completes, then stop accepting connections and let open requests
    /// finish for up to 10 seconds. Requests still running then are cancelled, so no [`App`]
    /// method runs after `serve` returns. At most 32 connections are served at once.
    ///
    /// # Errors
    ///
    /// Returns an error only when the connection limit cannot be acquired.
    pub async fn serve(self, shutdown: impl Future<Output = ()>) -> io::Result<()> {
        let Self {
            listener, state, ..
        } = self;
        let state = Arc::new(state);
        let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
        let graceful = GracefulShutdown::new();
        let mut connections = JoinSet::new();
        let mut shutdown = pin!(shutdown);
        loop {
            // Forget finished connections, so the set holds at most the open ones.
            while connections.try_join_next().is_some() {}
            let permit = tokio::select! {
                () = &mut shutdown => break,
                permit = Arc::clone(&permits).acquire_owned() => permit.map_err(io::Error::other)?,
            };
            let stream = tokio::select! {
                () = &mut shutdown => break,
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => stream,
                    // Running out of descriptors heals when connections close.
                    Err(_) => {
                        sleep(Duration::from_millis(50)).await;
                        continue;
                    }
                },
            };
            let state = Arc::clone(&state);
            let service = service_fn(move |request| {
                let state = Arc::clone(&state);
                async move { Ok::<_, Infallible>(routes::handle(&state, request).await) }
            });
            let connection = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEADER_TIMEOUT)
                .max_buf_size(MAX_HEADER_BYTES)
                .serve_connection(TokioIo::new(stream), service);
            let connection = graceful.watch(connection);
            connections.spawn(async move {
                let _permit = permit;
                // A failed connection only concerns its own request.
                let _ = connection.await;
            });
        }
        drop(listener);
        let _ = tokio::time::timeout(SHUTDOWN_GRACE, graceful.shutdown()).await;
        connections.shutdown().await;
        Ok(())
    }
}
