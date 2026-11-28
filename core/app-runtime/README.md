# rentnerproxy-app-runtime

Write RentnerProxy app backends in Rust. The crate gives a Rust backend what the TypeScript app template gives a Bun
backend, with the same behavior:

| Piece            | What it does                                                                                                                                                                                                                                                    |
| ---------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Bootstrap`      | Reads the descriptor from stdin (or fd 3 for the isolated `serve` check), checks it against the contract and the app's ID, runtime profile and versions, and redacts the credentials in `Debug`.                                                                |
| `PlatformClient` | Calls the platform API on `core.sock`: contract-validated requests and replies, a 10 s deadline, retries with the same idempotency key after transport failures and 503/504, `wait_for_operation`, and `follow_events` with cursor resume and resync after 410. |
| `AppServer`      | Serves `app.sock` for an `App`: authenticates every request, answers health and readiness, dispatches app operations, provider invocations and lifecycle changes, and validates results before it answers.                                                      |
| `AppDatabase`    | Reads `RENTNERPROXY_APP_DATABASE_URL_FILE` into role, password, database, socket directory and pool size for the driver of your choice.                                                                                                                         |

The crate version is the contract version of [`rentnerproxy-app-contracts`](https://crates.io/crates/rentnerproxy-app-contracts).
The socket client and server are available on Unix; they need a Tokio runtime and start no threads of their own, so a
current-thread runtime is enough.

```toml
[dependencies]
rentnerproxy-app-runtime = "1"
serde_json = "1"
tokio = { version = "1", features = ["macros", "rt", "signal"] }
```

```rust,no_run
use rentnerproxy_app_runtime::{
    ApiRequest, App, AppIdentity, AppProblem, AppServer, Bootstrap, PlatformClient, Readiness,
    UiBridge,
};
use serde_json::{Value, json};

struct Greeting;

impl App for Greeting {
    async fn call(&self, request: ApiRequest) -> Result<Value, AppProblem> {
        match request.operation_id() {
            "get-greeting" => Ok(json!({ "greeting": "Gude!" })),
            _ => Err(AppProblem::not_found()),
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let identity = AppIdentity::new("rentnerproxy.greeting", "rentnerproxy-linux-v1", UiBridge::Declared);
    let bootstrap = Bootstrap::read(&identity)?;
    let platform = PlatformClient::from_bootstrap(&bootstrap)?;
    // core.sock must serve this generation before the app reports readiness.
    platform.verify_context(&bootstrap, &[]).await?;
    let server = AppServer::bind(&bootstrap, Readiness::new(), Greeting)?;
    server.serve(async { let _ = tokio::signal::ctrl_c().await; }).await?;
    Ok(())
}
```

## Errors

`PlatformError` mirrors the TypeScript client: `Api` carries the platform problem with `stale_generation()`,
`conflict()` and `cursor_expired()`; `Contract`, `Response`, `Event`, `TooLarge` and `Decode` are final; `Transport`,
`Deadline` and problems with 429 or 5xx are transient (`is_transient()`). A stale generation cannot heal: stop
background work and let the platform drain the process.

Licensed under the MIT license.
