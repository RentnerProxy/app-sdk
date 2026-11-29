#![cfg(unix)]

mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use bytes::Bytes;
use common::{APP_CREDENTIAL, CORE_CREDENTIAL, INSTALLATION, fixtures};
use http_body_util::{BodyExt, Full};
use hyper::{Request, client::conn::http1};
use hyper_util::rt::TokioIo;
use rentnerproxy_app_runtime::{
    ApiRequest, App, AppIdentity, AppProblem, AppServer, Bootstrap, Lifecycle, LifecycleChange,
    PROTOCOL_VERSION, ProviderInvocation, ProviderRegistration, Readiness, ServerError, UiBridge,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    net::UnixStream,
    sync::{Notify, oneshot},
    task::JoinHandle,
};

/// An app that records what it receives and answers as the test configured it.
#[derive(Default)]
struct Fixture {
    calls: Mutex<Vec<String>>,
    lifecycle: Mutex<Vec<(Lifecycle, String)>>,
    provider_payloads: Mutex<Vec<Value>>,
    unready: bool,
    provider_result: Option<Value>,
    /// Signalled when the `hang` operation runs; set when its future is dropped.
    hanging: Notify,
    cancelled: Arc<AtomicBool>,
}

/// Sets its flag when dropped, so a test sees that a request future was cancelled.
struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl App for Fixture {
    async fn ready(&self) -> bool {
        !self.unready
    }

    async fn call(&self, request: ApiRequest) -> Result<Value, AppProblem> {
        self.calls
            .lock()
            .unwrap()
            .push(request.idempotency_key().to_owned());
        match request.operation_id() {
            "echo" => Ok(request.payload().clone()),
            "list" => Ok(json!([1, 2])),
            "huge" => Ok(json!({ "padding": "x".repeat(1_048_576) })),
            "hang" => {
                let _flag = DropFlag(Arc::clone(&self.cancelled));
                self.hanging.notify_one();
                std::future::pending::<()>().await;
                Ok(json!({}))
            }
            "too-long" => Err(AppProblem::new(
                400,
                "greetingTooLong",
                "The greeting is too long",
            )),
            "broken-problem" => Err(AppProblem::new(400, "Not A Code", "Invalid")),
            "typed" => {
                #[derive(serde::Deserialize)]
                struct Greeting {
                    greeting: String,
                }
                let input: Greeting = request.payload_as()?;
                Ok(json!({ "greeting": input.greeting }))
            }
            _ => Err(AppProblem::not_found()),
        }
    }

    async fn invoke_provider(&self, invocation: ProviderInvocation) -> Result<Value, AppProblem> {
        self.provider_payloads
            .lock()
            .unwrap()
            .push(invocation.payload().clone());
        self.provider_result
            .clone()
            .ok_or_else(AppProblem::internal)
    }

    async fn lifecycle(&self, change: LifecycleChange) -> Result<(), AppProblem> {
        self.lifecycle
            .lock()
            .unwrap()
            .push((change.lifecycle(), change.idempotency_key().to_owned()));
        Ok(())
    }
}

fn bootstrap(directory: &Path) -> Bootstrap {
    bootstrap_negotiating(directory, "1.0.0")
}

fn bootstrap_negotiating(directory: &Path, version: &str) -> Bootstrap {
    let document = json!({
        "formatVersion": 1,
        "appId": "rentnerproxy.greeting",
        "installationId": INSTALLATION,
        "generation": 3,
        "runtimeProfile": "rentnerproxy-linux-v1",
        "versions": { "appProtocol": version, "platformApi": version, "uiBridge": version },
        "appSocket": directory.join("app.sock"),
        "coreSocket": directory.join("core.sock"),
        "appCredential": APP_CREDENTIAL,
        "coreCredential": CORE_CREDENTIAL,
    });
    let identity = AppIdentity::new(
        "rentnerproxy.greeting",
        "rentnerproxy-linux-v1",
        UiBridge::Declared,
    );
    Bootstrap::parse(document.to_string().as_bytes(), &identity).unwrap()
}

struct Running {
    socket: std::path::PathBuf,
    app: Arc<Fixture>,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<std::io::Result<()>>,
    _directory: TempDir,
}

impl Running {
    async fn stop(mut self) {
        let _ = self.stop.take().map(|stop| stop.send(()));
        (&mut self.task).await.unwrap().unwrap();
    }
}

fn providers() -> Readiness {
    [
        "monitoring",
        "docker-discovery",
        "load-balancer",
        "dns",
        "oidc",
        "crowdsec",
    ]
    .into_iter()
    .fold(Readiness::new().data_version(2), |readiness, profile| {
        readiness.provider(ProviderRegistration::new(profile, profile))
    })
}

fn start(app: Fixture, readiness: Readiness) -> Running {
    start_negotiating(app, readiness, "1.0.0")
}

fn start_negotiating(app: Fixture, readiness: Readiness, version: &str) -> Running {
    let directory = common::directory();
    let app = Arc::new(app);
    let bootstrap = bootstrap_negotiating(directory.path(), version);
    let server = AppServer::bind(&bootstrap, readiness, Arc::clone(&app))
        .unwrap()
        .body_limit(4096);
    let (stop, stopped) = oneshot::channel();
    let task = tokio::spawn(server.serve(async {
        let _ = stopped.await;
    }));
    Running {
        socket: directory.path().join("app.sock"),
        app,
        stop: Some(stop),
        task,
        _directory: directory,
    }
}

struct Answer {
    status: u16,
    headers: hyper::HeaderMap,
    body: Bytes,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn problem_code(&self) -> String {
        assert_eq!(self.headers["content-type"], "application/problem+json");
        let problem = self.json();
        assert_eq!(problem["status"], self.status);
        assert_eq!(
            problem["type"],
            format!(
                "urn:rentnerproxy:problem:{}",
                problem["code"].as_str().unwrap()
            )
        );
        problem["code"].as_str().unwrap().to_owned()
    }
}

/// Send one request with the installation scope plus `headers`; a header value of `None`
/// removes that scope header.
async fn send(
    socket: &Path,
    method: &str,
    path: &str,
    headers: &[(&str, Option<&str>)],
    body: &[u8],
) -> Answer {
    let stream = UnixStream::connect(socket).await.unwrap();
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await.unwrap();
    tokio::spawn(connection);
    let authorization = format!("Bearer {APP_CREDENTIAL}");
    let mut scope = vec![
        ("authorization", Some(authorization.as_str())),
        ("x-app-installation", Some(INSTALLATION)),
        ("x-app-generation", Some("3")),
    ];
    for &(name, value) in headers {
        scope.retain(|&(scoped, _)| scoped != name);
        scope.push((name, value));
    }
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "localhost");
    for (name, value) in scope {
        if let Some(value) = value {
            request = request.header(name, value);
        }
    }
    let request = request
        .body(Full::new(Bytes::copy_from_slice(body)))
        .unwrap();
    let response = sender.send_request(request).await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    Answer {
        status,
        headers,
        body,
    }
}

const JSON: (&str, Option<&str>) = ("content-type", Some("application/json"));
const KEY: (&str, Option<&str>) = ("idempotency-key", Some("change-1"));

#[tokio::test]
async fn requests_outside_the_installation_scope_are_rejected() {
    let server = start(Fixture::default(), Readiness::new());
    let short = format!("Bearer {}", &APP_CREDENTIAL[1..]);
    for headers in [
        vec![("authorization", Some(format!("Bearer {CORE_CREDENTIAL}")))],
        vec![("authorization", Some(short))],
        vec![("authorization", None)],
        vec![("x-app-installation", Some("other-install".to_owned()))],
        vec![("x-app-generation", Some("2".to_owned()))],
        vec![("x-app-generation", None)],
    ] {
        let headers: Vec<_> = headers
            .iter()
            .map(|(name, value)| (*name, value.as_deref()))
            .collect();
        let answer = send(&server.socket, "GET", "/app/v1/health", &headers, b"").await;
        assert_eq!(answer.status, 403, "{headers:?}");
        assert_eq!(answer.problem_code(), "scopeDenied");
    }
    server.stop().await;
}

#[tokio::test]
async fn a_repeated_scope_header_is_rejected() {
    let server = start(Fixture::default(), Readiness::new());
    let stream = UnixStream::connect(&server.socket).await.unwrap();
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await.unwrap();
    tokio::spawn(connection);
    let request = Request::get("/app/v1/health")
        .header("host", "localhost")
        .header("authorization", format!("Bearer {APP_CREDENTIAL}"))
        .header("x-app-installation", INSTALLATION)
        .header("x-app-installation", INSTALLATION)
        .header("x-app-generation", "3")
        .body(Full::new(Bytes::new()))
        .unwrap();
    assert_eq!(sender.send_request(request).await.unwrap().status(), 403);
    server.stop().await;
}

/// The app reports the protocol version the platform negotiated, capped at the one this runtime
/// implements: a 1.0.0 platform that compares it with what it advertised and a 1.3.0 platform
/// both accept it.
#[tokio::test]
async fn readiness_reports_the_negotiated_protocol_version() {
    assert_eq!(PROTOCOL_VERSION, "1.3.0");
    for (negotiated, reported) in [
        ("1.0.0", "1.0.0"),
        ("1.1.0", "1.1.0"),
        ("1.2.0", "1.2.0"),
        ("1.3.0", "1.3.0"),
        ("1.4.0", PROTOCOL_VERSION),
        ("1.10.0", PROTOCOL_VERSION),
    ] {
        let server = start_negotiating(Fixture::default(), providers(), negotiated);
        let ready = send(&server.socket, "GET", "/app/v1/ready", &[], b"").await;
        assert_eq!(ready.status, 200, "{negotiated}");
        assert_eq!(ready.json()["protocolVersion"], reported, "{negotiated}");
        server.stop().await;
    }
}

#[tokio::test]
async fn health_and_readiness_answer_the_fixed_readiness_document() {
    let server = start(Fixture::default(), providers());
    let mode = std::fs::metadata(&server.socket)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o660);
    let health = send(&server.socket, "GET", "/app/v1/health", &[], b"").await;
    assert_eq!(
        (health.status, health.json()),
        (200, json!({ "healthy": true }))
    );
    let ready = send(&server.socket, "GET", "/app/v1/ready", &[], b"").await;
    assert_eq!(ready.status, 200);
    assert_eq!(ready.headers["content-type"], "application/json");
    let readiness = ready.json();
    assert_eq!(readiness["ready"], true);
    assert_eq!(readiness["protocolVersion"], "1.0.0");
    assert_eq!(readiness["dataVersion"], 2);
    assert_eq!(
        readiness["providers"][0],
        json!({ "id": "monitoring", "profile": "monitoring", "version": "1.0.0" })
    );
    let wrong = send(&server.socket, "POST", "/app/v1/ready", &[], b"").await;
    assert_eq!(wrong.status, 405);
    assert_eq!(wrong.headers["allow"], "GET");
    let query = send(&server.socket, "GET", "/app/v1/ready?x=1", &[], b"").await;
    assert_eq!(
        (query.status, query.problem_code()),
        (404, "notFound".to_owned())
    );
    server.stop().await;

    let unready = start(
        Fixture {
            unready: true,
            ..Fixture::default()
        },
        Readiness::new(),
    );
    let answer = send(&unready.socket, "GET", "/app/v1/ready", &[], b"").await;
    assert_eq!(
        (answer.status, answer.problem_code()),
        (503, "notReady".to_owned())
    );
    let health = send(&unready.socket, "GET", "/app/v1/health", &[], b"").await;
    assert_eq!(health.status, 200);
    unready.stop().await;
}

#[tokio::test]
async fn a_readiness_document_the_contract_rejects_does_not_bind() {
    let directory = common::directory();
    let bootstrap = bootstrap(directory.path());
    for readiness in [
        Readiness::new()
            .provider(ProviderRegistration::new("monitoring", "monitoring"))
            .provider(ProviderRegistration::new("monitoring", "dns")),
        Readiness::new().provider(ProviderRegistration::new("monitoring", "unknown-profile")),
        Readiness::new().provider(ProviderRegistration::new("Not An Id", "monitoring")),
        Readiness::new().data_version(0),
    ] {
        let outcome = AppServer::bind(&bootstrap, readiness, Arc::new(Fixture::default()));
        assert!(matches!(outcome, Err(ServerError::InvalidReadiness(_))));
    }
    assert!(!directory.path().join("app.sock").exists());
}

#[tokio::test]
async fn app_operations_validate_controls_and_payloads_in_both_directions() {
    let server = start(Fixture::default(), Readiness::new());
    let socket = &server.socket;
    let echo = send(
        socket,
        "POST",
        "/app/v1/api/echo",
        &[KEY, JSON],
        br#"{"greeting":"Gude!"}"#,
    )
    .await;
    assert_eq!(
        (echo.status, echo.json()),
        (200, json!({ "greeting": "Gude!" }))
    );
    assert_eq!(server.app.calls.lock().unwrap().as_slice(), ["change-1"]);

    for (path, headers, body, status, code) in [
        ("/app/v1/api/echo", vec![JSON], "{}", 400, "invalidRequest"),
        (
            "/app/v1/api/echo",
            vec![("idempotency-key", Some("Not A Key")), JSON],
            "{}",
            400,
            "invalidRequest",
        ),
        (
            "/app/v1/api/echo",
            vec![KEY],
            "{}",
            415,
            "unsupportedMediaType",
        ),
        (
            "/app/v1/api/echo",
            vec![KEY, ("content-type", Some("text/plain"))],
            "{}",
            415,
            "unsupportedMediaType",
        ),
        (
            "/app/v1/api/echo",
            vec![KEY, JSON],
            "[1]",
            400,
            "invalidRequest",
        ),
        (
            "/app/v1/api/echo",
            vec![KEY, JSON],
            r#"{"a":1,"a":2}"#,
            400,
            "invalidRequest",
        ),
        (
            "/app/v1/api/echo",
            vec![KEY, JSON],
            "{",
            400,
            "invalidRequest",
        ),
        (
            "/app/v1/api/unknown",
            vec![KEY, JSON],
            "{}",
            404,
            "notFound",
        ),
        (
            "/app/v1/api/Not-An-Id",
            vec![KEY, JSON],
            "{}",
            404,
            "notFound",
        ),
        (
            "/app/v1/api/list",
            vec![KEY, JSON],
            "{}",
            500,
            "internalError",
        ),
        (
            "/app/v1/api/huge",
            vec![KEY, JSON],
            "{}",
            500,
            "internalError",
        ),
        (
            "/app/v1/api/too-long",
            vec![KEY, JSON],
            "{}",
            400,
            "greetingTooLong",
        ),
        (
            "/app/v1/api/broken-problem",
            vec![KEY, JSON],
            "{}",
            500,
            "internalError",
        ),
        (
            "/app/v1/api/typed",
            vec![KEY, JSON],
            r#"{"greeting":1}"#,
            400,
            "invalidRequest",
        ),
        ("/app/v1/other", vec![KEY, JSON], "{}", 404, "notFound"),
    ] {
        let answer = send(socket, "POST", path, &headers, body.as_bytes()).await;
        assert_eq!(
            (answer.status, answer.problem_code()),
            (status, code.to_owned()),
            "{path} {body}"
        );
    }
    let oversized = format!(r#"{{"greeting":"{}"}}"#, "x".repeat(4096));
    let answer = send(
        socket,
        "POST",
        "/app/v1/api/echo",
        &[KEY, JSON],
        oversized.as_bytes(),
    )
    .await;
    assert_eq!(
        (answer.status, answer.problem_code()),
        (413, "payloadTooLarge".to_owned())
    );
    let typed = send(
        socket,
        "POST",
        "/app/v1/api/typed",
        &[KEY, JSON],
        br#"{"greeting":"Gude!"}"#,
    )
    .await;
    assert_eq!(typed.json(), json!({ "greeting": "Gude!" }));
    let get = send(socket, "GET", "/app/v1/api/echo", &[], b"").await;
    assert_eq!(get.status, 405);
    assert_eq!(get.headers["allow"], "POST");
    // An unknown operation or provider is not found, whatever the method.
    for path in ["/app/v1/api/Not-An-Id", "/app/v1/providers/unknown"] {
        let answer = send(socket, "GET", path, &[], b"").await;
        assert_eq!(
            (answer.status, answer.problem_code()),
            (404, "notFound".to_owned()),
            "{path}"
        );
    }
    server.stop().await;
}

#[tokio::test]
async fn app_payloads_follow_the_shared_fixtures() {
    let server = start(Fixture::default(), Readiness::new());
    let cases = fixtures("protocol-fixtures.json");
    for case in cases["cases"].as_array().unwrap() {
        if case["schema"] != "AppApiPayload" {
            continue;
        }
        let body = case["document"].to_string();
        let answer = send(
            &server.socket,
            "POST",
            "/app/v1/api/echo",
            &[KEY, JSON],
            body.as_bytes(),
        )
        .await;
        let expected = if case["valid"] == true { 200 } else { 400 };
        assert_eq!(answer.status, expected, "{}", case["title"]);
    }
    server.stop().await;
}

#[tokio::test]
async fn provider_requests_follow_the_shared_fixtures() {
    let server = start(Fixture::default(), providers());
    let cases = fixtures("protocol-fixtures.json");
    for case in cases["cases"].as_array().unwrap() {
        if case["schema"] != "ProviderRequest" {
            continue;
        }
        let title = case["title"].as_str().unwrap();
        let provider = case["document"]["profile"].as_str().filter(|profile| {
            [
                "monitoring",
                "docker-discovery",
                "load-balancer",
                "dns",
                "oidc",
                "crowdsec",
            ]
            .contains(profile)
        });
        let path = format!("/app/v1/providers/{}", provider.unwrap_or("monitoring"));
        let before = server.app.provider_payloads.lock().unwrap().len();
        let body = case["document"].to_string();
        let answer = send(&server.socket, "POST", &path, &[KEY, JSON], body.as_bytes()).await;
        let invoked = server.app.provider_payloads.lock().unwrap().len() > before;
        if case["valid"] == true {
            // The fixture app has no result, so a valid invocation fails inside the app.
            assert!(invoked, "{title}");
            assert_eq!(answer.status, 500, "{title}");
        } else {
            assert!(!invoked, "{title}");
            assert_eq!(
                (answer.status, answer.problem_code()),
                (400, "invalidRequest".to_owned()),
                "{title}"
            );
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn provider_results_must_answer_their_request_before_the_app_answers() {
    let samples = |count: usize| {
        let sample = json!({ "serviceId": "host-1", "observedAt": "2026-11-28T10:00:00.000Z", "healthy": true });
        json!({ "samples": vec![sample; count] })
    };
    let request = br#"{"profile":"monitoring","payload":{"limit":2}}"#;
    let path = "/app/v1/providers/monitoring";

    let answering = start(
        Fixture {
            provider_result: Some(samples(2)),
            ..Fixture::default()
        },
        providers(),
    );
    let answer = send(&answering.socket, "POST", path, &[KEY, JSON], request).await;
    assert_eq!(answer.status, 200);
    assert_eq!(
        answer.json(),
        json!({ "profile": "monitoring", "payload": samples(2) })
    );
    let unknown = send(
        &answering.socket,
        "POST",
        "/app/v1/providers/other",
        &[KEY, JSON],
        request,
    )
    .await;
    assert_eq!(
        (unknown.status, unknown.problem_code()),
        (404, "notFound".to_owned())
    );
    let mismatch = send(
        &answering.socket,
        "POST",
        "/app/v1/providers/dns",
        &[KEY, JSON],
        request,
    )
    .await;
    assert_eq!(
        (mismatch.status, mismatch.problem_code()),
        (400, "invalidRequest".to_owned())
    );
    let keyless = send(&answering.socket, "POST", path, &[JSON], request).await;
    assert_eq!(keyless.status, 400);
    answering.stop().await;

    // Three samples answer no request for two; an invalid sample is no result at all.
    for result in [
        samples(3),
        json!({ "samples": [{ "serviceId": "host-1" }] }),
    ] {
        let server = start(
            Fixture {
                provider_result: Some(result),
                ..Fixture::default()
            },
            providers(),
        );
        let answer = send(&server.socket, "POST", path, &[KEY, JSON], request).await;
        assert_eq!(
            (answer.status, answer.problem_code()),
            (500, "internalError".to_owned())
        );
        server.stop().await;
    }
}

#[tokio::test]
async fn lifecycle_changes_need_a_key_and_no_body() {
    let server = start(Fixture::default(), Readiness::new());
    for (path, lifecycle) in [
        ("/app/v1/lifecycle/activate", Lifecycle::Activate),
        ("/app/v1/lifecycle/drain", Lifecycle::Drain),
        ("/app/v1/lifecycle/deactivate", Lifecycle::Deactivate),
    ] {
        let answer = send(&server.socket, "POST", path, &[KEY], b"").await;
        assert_eq!(answer.status, 204, "{path}");
        assert!(answer.body.is_empty());
        assert_eq!(
            server.app.lifecycle.lock().unwrap().pop(),
            Some((lifecycle, "change-1".to_owned()))
        );
    }
    let keyless = send(
        &server.socket,
        "POST",
        "/app/v1/lifecycle/activate",
        &[],
        b"",
    )
    .await;
    assert_eq!(
        (keyless.status, keyless.problem_code()),
        (400, "invalidRequest".to_owned())
    );
    let body = send(
        &server.socket,
        "POST",
        "/app/v1/lifecycle/activate",
        &[KEY, JSON],
        b"{}",
    )
    .await;
    assert_eq!(
        (body.status, body.problem_code()),
        (413, "payloadTooLarge".to_owned())
    );
    assert!(server.app.lifecycle.lock().unwrap().is_empty());
    server.stop().await;
}

#[tokio::test]
async fn the_default_app_serves_health_and_rejects_operations() {
    struct Minimal;
    impl App for Minimal {}
    let directory = common::directory();
    let server = AppServer::bind(&bootstrap(directory.path()), Readiness::new(), Minimal).unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(server.serve(async {
        let _ = stopped.await;
    }));
    let socket = directory.path().join("app.sock");
    assert_eq!(
        send(&socket, "GET", "/app/v1/health", &[], b"")
            .await
            .status,
        200
    );
    let api = send(&socket, "POST", "/app/v1/api/echo", &[KEY, JSON], b"{}").await;
    assert_eq!(
        (api.status, api.problem_code()),
        (404, "notFound".to_owned())
    );
    let activate = send(&socket, "POST", "/app/v1/lifecycle/activate", &[KEY], b"").await;
    assert_eq!(activate.status, 204);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn shutdown_cancels_requests_that_outlive_the_grace_period() {
    let server = start(Fixture::default(), Readiness::new());
    let app = Arc::clone(&server.app);
    let socket = server.socket.clone();
    let request = tokio::spawn(async move {
        let stream = UnixStream::connect(socket).await.unwrap();
        let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await.unwrap();
        tokio::spawn(connection);
        let request = Request::post("/app/v1/api/hang")
            .header("host", "localhost")
            .header("authorization", format!("Bearer {APP_CREDENTIAL}"))
            .header("x-app-installation", INSTALLATION)
            .header("x-app-generation", "3")
            .header("idempotency-key", "change-1")
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from_static(b"{}")))
            .unwrap();
        sender.send_request(request).await.is_ok()
    });
    app.hanging.notified().await;
    assert!(!app.cancelled.load(Ordering::SeqCst));
    // The grace period elapses on the paused clock; then serve cancels the request.
    server.stop().await;
    assert!(app.cancelled.load(Ordering::SeqCst));
    assert!(!request.await.unwrap(), "the hanging request got no answer");
}
