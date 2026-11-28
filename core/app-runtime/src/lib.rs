//! Runtime for RentnerProxy app backends written in Rust.
//!
//! An app ships a native `bin/app`. The platform starts it with a bootstrap descriptor on
//! standard input and two private Unix sockets: the app serves its operations, providers and
//! readiness on `app.sock` and calls the platform API on `core.sock`. This crate implements
//! both sides with the same behavior as the TypeScript app template:
//!
//! - [`Bootstrap`] reads and checks the descriptor.
//! - [`PlatformClient`] calls the platform API with contract validation, idempotent retries,
//!   durable operations and the resumable event stream.
//! - [`AppServer`] serves `app.sock` for an [`App`]: authentication, health, readiness,
//!   lifecycle changes, app operations and providers.
//! - [`AppDatabase`] reads the connection of the app database.
//!
//! Requests and replies are validated against the bundled contract of
//! [`rentnerproxy_app_contracts`], whose version this crate carries.
//!
//! The sockets need Tokio. The crate starts no threads of its own, so it runs on a
//! current-thread runtime, which suits the process limit of the app sandbox.
//!
//! ```no_run
//! # #[cfg(unix)]
//! # mod app {
//! use rentnerproxy_app_runtime::{
//!     ApiRequest, App, AppIdentity, AppProblem, AppServer, Bootstrap, PlatformClient,
//!     Readiness, UiBridge,
//! };
//! use serde_json::{Value, json};
//!
//! struct Greeting;
//!
//! impl App for Greeting {
//!     async fn call(&self, request: ApiRequest) -> Result<Value, AppProblem> {
//!         match request.operation_id() {
//!             "get-greeting" => Ok(json!({ "greeting": "Gude!" })),
//!             _ => Err(AppProblem::not_found()),
//!         }
//!     }
//! }
//!
//! async fn run() -> Result<(), Box<dyn std::error::Error>> {
//!     let identity = AppIdentity::new("rentnerproxy.greeting", "rentnerproxy-linux-v1", UiBridge::Declared);
//!     let bootstrap = Bootstrap::read(&identity)?;
//!     let platform = PlatformClient::from_bootstrap(&bootstrap)?;
//!     platform.verify_context(&bootstrap, &[]).await?;
//!     let server = AppServer::bind(&bootstrap, Readiness::new(), Greeting)?;
//!     server.serve(std::future::pending()).await?;
//!     Ok(())
//! }
//! # }
//! ```

mod bootstrap;
mod database;
mod problem;
mod provider;
mod secret;
mod wire;

#[cfg(unix)]
mod client;
#[cfg(unix)]
mod headers;
#[cfg(unix)]
mod server;

use std::sync::LazyLock;

pub use bootstrap::{
    AppIdentity, BOOTSTRAP_FD_VARIABLE, Bootstrap, BootstrapError, UiBridge, Versions,
};
pub use database::{AppDatabase, DATABASE_URL_FILE_VARIABLE, DatabaseError};
pub use problem::Problem;
pub use provider::{ProviderRegistration, provider_result_answers};
pub use rentnerproxy_app_contracts::{
    CONTRACT_VERSION, ContractError, HttpOperation, PROTOCOL_VERSION,
};

#[cfg(unix)]
pub use client::{
    ApiError, BoxError, CallOptions, Capability, ContextError, EventError, EventHandler,
    EventStream, FollowError, Operation, OperationStatus, PlatformBinding, PlatformClient,
    PlatformError, PlatformEvent, new_idempotency_key,
};
#[cfg(unix)]
pub use server::{
    ApiRequest, App, AppProblem, AppServer, Lifecycle, LifecycleChange, ProviderInvocation,
    Readiness, ServerError,
};

use rentnerproxy_app_contracts::ProtocolContracts;

static CONTRACTS: LazyLock<Result<ProtocolContracts, ContractError>> =
    LazyLock::new(ProtocolContracts::new);

// The registry limits of http-operations.json. This crate keeps its own copy instead of the
// constants of rentnerproxy-app-contracts, so it builds against every contracts release since
// 1.2.0; a test keeps the copy equal to the registry.

/// The largest JSON body, and the largest data of one event, in bytes (`rpcLimits.maxJsonBytes`).
#[cfg(unix)]
const MAX_JSON_BYTES: usize = 1_048_576;
/// The deadline of a platform call that names none, in milliseconds
/// (`rpcLimits.defaultDeadlineMs`).
#[cfg(unix)]
const DEFAULT_DEADLINE_MS: u64 = 10_000;

/// The protocol validators, compiled once per process.
fn contracts() -> Result<&'static ProtocolContracts, ContractError> {
    CONTRACTS.as_ref().map_err(|error| *error)
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn limits_equal_the_http_registry() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../contracts/v1/http-operations.json"
        );
        let registry: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).expect("read the HTTP registry"))
                .expect("a JSON registry");
        assert_eq!(registry["limits"]["maxJsonBytes"], super::MAX_JSON_BYTES);
        assert_eq!(
            registry["limits"]["defaultDeadlineMs"],
            super::DEFAULT_DEADLINE_MS
        );
    }
}
