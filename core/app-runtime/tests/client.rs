#![cfg(unix)]

mod common;

use std::time::Duration;

use common::{
    CORE_CREDENTIAL, FakeCore, INSTALLATION, Recorded, Step, fixtures, head, json_reply,
    no_content, problem, reply,
};
use rentnerproxy_app_runtime::{
    AppIdentity, Bootstrap, CallOptions, Capability, ContextError, ContractError, HttpOperation,
    Operation, OperationStatus, PlatformError, UiBridge, new_idempotency_key,
};
use serde_json::{Value, json};

const NOTIFICATION: &str = r#"{"category":"greeting","severity":"info","title":"Greeting saved","message":"A new greeting is live."}"#;

fn options<'a>(fixture: &'a Value) -> CallOptions<'a> {
    let options = &fixture["options"];
    let mut call = CallOptions::new();
    if let Some(value) = options["pathParameter"].as_str() {
        call = call.path_parameter(value);
    }
    if let Some(key) = options["idempotencyKey"].as_str() {
        call = call.idempotency_key(key);
    }
    if let Some(body) = options.get("body") {
        call = call.body(body);
    }
    call
}

fn operation(fixture: &Value) -> HttpOperation {
    HttpOperation::from_id(fixture["operation"].as_str().unwrap()).unwrap()
}

fn is_core_call(operation: HttpOperation) -> bool {
    let descriptor = operation.descriptor();
    descriptor.socket == rentnerproxy_app_contracts::HttpSocket::Core && descriptor.event.is_none()
}

#[tokio::test]
async fn shared_request_fixtures_send_exactly_the_prepared_request() {
    let fixtures = fixtures("http-fixtures.json");
    for fixture in fixtures["requests"].as_array().unwrap() {
        let title = fixture["title"].as_str().unwrap();
        let operation = operation(fixture);
        let core = FakeCore::start(|_, _| problem(500, "internalError"));
        let client = core.client();
        let outcome = if is_core_call(operation) {
            client.call(operation, options(fixture)).await.map(drop)
        } else if operation == HttpOperation::SubscribeToEvents {
            let cursor = fixture["options"]["resumeCursor"].as_str();
            client.events(cursor).await.map(drop)
        } else {
            // The TypeScript client accepts only core.sock operations by type.
            let outcome = client.call(operation, options(fixture)).await;
            assert!(
                matches!(outcome, Err(PlatformError::Contract(_))),
                "{title}"
            );
            assert!(core.requests().is_empty(), "{title}");
            continue;
        };
        let Some(expected) = fixture.get("expected") else {
            assert!(
                matches!(
                    outcome,
                    Err(PlatformError::Contract(ContractError::InvalidShape))
                ),
                "{title}"
            );
            assert!(core.requests().is_empty(), "{title}");
            continue;
        };
        assert!(matches!(outcome, Err(PlatformError::Api(_))), "{title}");
        let [request] = core.requests().try_into().unwrap();
        assert_eq!(request.method, expected["method"], "{title}");
        assert_eq!(request.path, expected["path"], "{title}");
        assert_eq!(
            request.header("authorization"),
            Some(format!("Bearer {CORE_CREDENTIAL}").as_str())
        );
        assert_eq!(request.header("x-app-installation"), Some(INSTALLATION));
        assert_eq!(request.header("x-app-generation"), Some("1"));
        assert_eq!(
            request.header("idempotency-key"),
            fixture["options"]["idempotencyKey"].as_str(),
            "{title}"
        );
        assert_eq!(
            request.header("last-event-id"),
            fixture["options"]["resumeCursor"].as_str(),
            "{title}"
        );
        match fixture["options"].get("body") {
            Some(body) => {
                assert_eq!(&request.json(), body, "{title}");
                assert_eq!(request.header("content-type"), Some("application/json"));
            }
            None => {
                assert!(request.body.is_empty(), "{title}");
                assert_eq!(request.header("content-type"), None, "{title}");
            }
        }
    }
}

#[tokio::test]
async fn shared_response_fixtures_classify_replies_like_the_typescript_client() {
    let fixtures = fixtures("http-fixtures.json");
    let requests = fixtures["requests"].as_array().unwrap();
    for fixture in fixtures["responses"].as_array().unwrap() {
        let title = fixture["title"].as_str().unwrap();
        let operation = operation(fixture);
        let status = fixture["status"].as_u64().unwrap() as u16;
        let body = fixture.get("body").map(Value::to_string);
        let valid = fixture["valid"].as_bool().unwrap();
        let core = FakeCore::start(move |_, _| match &body {
            Some(body) => reply(status, "application/json", body.as_bytes()),
            None => vec![Step::Write(head(status, "application/json", Some(0)))],
        });
        let client = core.client();
        if operation == HttpOperation::SubscribeToEvents {
            // Opening a stream is checked by its media type, not by a JSON body.
            if status == 200 {
                continue;
            }
            let outcome = client.events(None).await;
            match outcome {
                Err(PlatformError::Api(error)) => {
                    assert!(valid, "{title}");
                    assert_eq!(error.problem().status, status);
                }
                Err(PlatformError::Contract(_)) => assert!(!valid, "{title}"),
                other => panic!("{title}: {other:?}"),
            }
            continue;
        }
        if !is_core_call(operation) {
            continue;
        }
        // A valid request of the same operation, from the request fixtures.
        let request = requests
            .iter()
            .find(|request| {
                request["operation"] == fixture["operation"] && request.get("expected").is_some()
            })
            .unwrap_or_else(|| panic!("{title}: no valid request fixture"));
        let repeatable = operation.descriptor().method
            == rentnerproxy_app_contracts::HttpMethod::Get
            || request["options"].get("idempotencyKey").is_some();
        assert!(
            !(repeatable && matches!(status, 503 | 504)),
            "{title}: would be repeated"
        );
        let outcome = client.call(operation, options(request)).await;
        match outcome {
            Ok(result) => {
                assert!(
                    valid && status == operation.descriptor().success_status,
                    "{title}"
                );
                assert_eq!(result.as_ref(), fixture.get("body"), "{title}");
            }
            Err(PlatformError::Api(error)) => {
                assert!(valid, "{title}");
                assert_eq!(
                    Some(error.problem().code.as_str()),
                    fixture["body"]["code"].as_str()
                );
            }
            Err(PlatformError::Contract(_)) => assert!(!valid, "{title}"),
            Err(other) => panic!("{title}: {other:?}"),
        }
        assert_eq!(core.requests().len(), 1, "{title}");
    }
}

#[tokio::test]
async fn docker_inventory_reads_only_the_authorized_projection() {
    let inventory = json!({
        "connectionId": "platform-docker",
        "configurationRevision": 3,
        "configured": true,
        "enabled": true,
        "status": "ready",
        "stale": false,
        "error": null,
        "candidates": [{
            "containerId": "a".repeat(64),
            "sourceId": "label:docs",
            "domains": ["docs.example"],
            "target": { "scheme": "http", "address": "172.20.0.12", "port": 8080, "network": "proxy" },
            "issues": [],
        }],
    });
    let response = inventory.clone();
    let core = FakeCore::start(move |_, attempt| {
        let mut document = response.clone();
        match attempt {
            2 => document["endpoint"] = json!("http://synthetic-broker.invalid:2375"),
            3 => {
                document["candidates"][0]["certificateId"] =
                    json!("0193c005-0000-7000-8000-000000000022");
            }
            4 => document["candidates"][0]["target"]["containerPortName"] = json!("internal"),
            _ => {}
        }
        json_reply(200, &document)
    });

    let client = core.client();
    let operation = HttpOperation::GetDockerInventory;
    let outcome = client.call(operation, CallOptions::new()).await;
    assert_eq!(outcome.unwrap(), Some(inventory));
    for field in ["endpoint", "certificateId", "containerPortName"] {
        let outcome = client.call(operation, CallOptions::new()).await;
        assert!(
            matches!(
                outcome,
                Err(PlatformError::Contract(ContractError::InvalidShape))
            ),
            "accepted a projection containing {field}"
        );
    }

    let requests = core.requests();
    assert_eq!(requests.len(), 4);
    let authorization = format!("Bearer {CORE_CREDENTIAL}");
    for request in requests {
        assert_eq!(request.method, "GET");
        assert_eq!(request.path, "/platform/v1/docker-inventory");
        assert_eq!(
            request.header("authorization"),
            Some(authorization.as_str())
        );
        assert_eq!(request.header("x-app-installation"), Some(INSTALLATION));
        assert_eq!(request.header("x-app-generation"), Some("1"));
        assert_eq!(request.header("content-type"), None);
        assert_eq!(request.header("transfer-encoding"), None);
        assert!(request.body.is_empty());
    }
}

/// Publish the fixture notification with one key and return the key.
async fn publish(core: &FakeCore) -> (String, Result<Option<Value>, PlatformError>) {
    let notification: Value = serde_json::from_str(NOTIFICATION).unwrap();
    let key = new_idempotency_key();
    let options = CallOptions::new().idempotency_key(&key).body(&notification);
    let result = core
        .client()
        .call(HttpOperation::PublishNotification, options)
        .await;
    (key, result)
}

fn assert_same_change(requests: &[Recorded], key: &str) {
    let notification: Value = serde_json::from_str(NOTIFICATION).unwrap();
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert_eq!(request.header("idempotency-key"), Some(key));
        assert_eq!(request.json(), notification);
    }
}

#[tokio::test]
async fn a_change_is_repeated_with_its_key_while_the_platform_is_unavailable() {
    let core = FakeCore::start(|_, attempt| match attempt {
        1 => problem(503, "platformUnavailable"),
        _ => no_content(),
    });
    let (key, result) = publish(&core).await;
    assert_eq!(result.unwrap(), None);
    assert_same_change(&core.requests(), &key);
}

#[tokio::test]
async fn a_change_is_repeated_with_its_key_when_its_response_is_lost() {
    // The platform applies the change, but the connection ends inside the response.
    let core = FakeCore::start(|_, attempt| match attempt {
        1 => {
            let mut bytes = head(202, "application/json", Some(64));
            bytes.extend_from_slice(b"{\"id\":");
            vec![Step::Write(bytes)]
        }
        _ => no_content(),
    });
    let (key, result) = publish(&core).await;
    assert_eq!(result.unwrap(), None);
    assert_same_change(&core.requests(), &key);
}

#[tokio::test(start_paused = true)]
async fn the_deadline_ends_the_repetitions() {
    let core = FakeCore::start(|_, _| problem(503, "platformUnavailable"));
    let (_, result) = publish(&core).await;
    assert!(matches!(&result, Err(PlatformError::Deadline)));
    assert!(result.unwrap_err().is_transient());
    assert!(!core.requests().is_empty());
}

#[tokio::test]
async fn a_change_without_a_key_is_never_repeated() {
    let body = json!({
        "capability": { "id": "proxy.hosts.read.v1", "scope": "proxyHosts" },
        "resourceId": "host-1",
    });
    let options = CallOptions::new().body(&body);
    let unavailable = FakeCore::start(|_, _| problem(503, "platformUnavailable"));
    let outcome = unavailable
        .client()
        .call(HttpOperation::CheckAuthorization, options)
        .await;
    assert!(matches!(&outcome, Err(error) if error.is_transient() && error.api().is_some()));
    assert_eq!(unavailable.requests().len(), 1);

    // The connection closes before any reply.
    let closed = FakeCore::start(|_, _| Vec::new());
    let outcome = closed
        .client()
        .call(HttpOperation::CheckAuthorization, options)
        .await;
    assert!(matches!(outcome, Err(PlatformError::Transport(_))));
    assert_eq!(closed.requests().len(), 1);
}

fn context() -> Value {
    json!({
        "appId": "rentnerproxy.greeting",
        "installationId": INSTALLATION,
        "generation": 1,
        "runtimeProfile": "rentnerproxy-linux-v1",
        "versions": { "appProtocol": "1.0.0", "platformApi": "1.0.0", "uiBridge": "1.0.0" },
        "capabilities": [{ "id": "proxy.hosts.read.v1", "scope": "proxyHosts" }],
    })
}

#[tokio::test]
async fn a_read_is_repeated_when_its_response_is_lost_while_it_arrives() {
    let body = context().to_string();
    let core = FakeCore::start(move |_, attempt| {
        let mut bytes = head(200, "application/json", Some(body.len()));
        // The first connection ends after the first bytes of the body.
        let sent = if attempt == 1 { &body[..9] } else { &body[..] };
        bytes.extend_from_slice(sent.as_bytes());
        vec![Step::Write(bytes)]
    });
    let result = core
        .client()
        .call(HttpOperation::GetPlatformContext, CallOptions::new())
        .await
        .unwrap();
    assert_eq!(result, Some(context()));
    assert_eq!(core.requests().len(), 2);
}

#[tokio::test]
async fn undecodable_and_oversized_replies_are_final() {
    let undecodable = FakeCore::start(|_, _| reply(200, "application/json", &[0x7b, 0xff, 0x7d]));
    let outcome = undecodable
        .client()
        .call(HttpOperation::GetPlatformContext, CallOptions::new())
        .await;
    assert!(matches!(
        outcome,
        Err(PlatformError::Response(HttpOperation::GetPlatformContext))
    ));
    assert_eq!(undecodable.requests().len(), 1);

    let duplicate = FakeCore::start(|_, _| {
        reply(
            200,
            "application/json",
            br#"{"allowed":true,"allowed":false}"#,
        )
    });
    let outcome = duplicate
        .client()
        .call(HttpOperation::GetPlatformContext, CallOptions::new())
        .await;
    assert!(matches!(outcome, Err(PlatformError::Response(_))));

    let padding = format!(r#"{{"padding":"{}"}}"#, "x".repeat(1_048_576));
    let oversized = FakeCore::start(move |_, _| reply(200, "application/json", padding.as_bytes()));
    let outcome = oversized
        .client()
        .call(HttpOperation::GetPlatformContext, CallOptions::new())
        .await;
    assert!(matches!(outcome, Err(PlatformError::TooLarge)));
    assert_eq!(oversized.requests().len(), 1);
}

#[tokio::test]
async fn problems_tell_stale_generations_conflicts_and_missing_grants_apart() {
    for (status, code, stale, conflict) in [
        (412, "staleGeneration", true, false),
        (401, "appCredentialRejected", true, false),
        (403, "installationContextRejected", true, false),
        (403, "scopeDenied", false, false),
        (409, "conflict", false, true),
    ] {
        let core = FakeCore::start(move |_, _| problem(status, code));
        let error = core
            .client()
            .call(HttpOperation::GetPlatformContext, CallOptions::new())
            .await
            .unwrap_err();
        assert_eq!(error.stale_generation(), stale, "{code}");
        assert_eq!(error.conflict(), conflict, "{code}");
        assert!(!error.is_transient(), "{code}");
        let api = error.api().unwrap();
        assert_eq!(api.operation(), HttpOperation::GetPlatformContext);
        assert_eq!(api.problem().code, code);
        assert_eq!(
            error.to_string(),
            format!("getPlatformContext failed with {status} {code}")
        );
    }
}

#[tokio::test]
async fn durable_operations_are_polled_until_they_settle() {
    let core = FakeCore::start(|request: &Recorded, attempt| {
        assert_eq!(request.path, "/platform/v1/operations/operation-1");
        match attempt {
            1 => json_reply(200, &json!({ "id": "operation-1", "status": "running" })),
            _ => json_reply(
                200,
                &json!({
                    "id": "operation-1",
                    "status": "failed",
                    "problem": common::problem_document(409, "hostRevisionConflict"),
                }),
            ),
        }
    });
    let accepted =
        Operation::try_from(json!({ "id": "operation-1", "status": "accepted" })).unwrap();
    assert_eq!(accepted.status(), OperationStatus::Accepted);
    let settled = core
        .client()
        .wait_for_operation(accepted, Duration::from_millis(5))
        .await
        .unwrap();
    assert_eq!(settled.status(), OperationStatus::Failed);
    assert_eq!(settled.problem().unwrap().code, "hostRevisionConflict");
    assert_eq!(core.requests().len(), 2);
    assert!(Operation::try_from(json!({ "id": "operation-1", "status": "failed" })).is_err());
}

#[tokio::test]
async fn results_deserialize_into_the_apps_own_types() {
    #[derive(serde::Deserialize)]
    struct Authorization {
        allowed: bool,
    }
    let core =
        FakeCore::start(|_, _| json_reply(200, &json!({ "allowed": true, "reason": "granted" })));
    let body = json!({
        "capability": { "id": "proxy.hosts.read.v1", "scope": "proxyHosts" },
        "resourceId": "host-1",
    });
    let client = core.client();
    let options = CallOptions::new().body(&body);
    let result: Authorization = client
        .call_as(HttpOperation::CheckAuthorization, options)
        .await
        .unwrap();
    assert!(result.allowed);
    let mismatch = client
        .call_as::<String>(HttpOperation::CheckAuthorization, options)
        .await;
    assert!(matches!(mismatch, Err(PlatformError::Decode(_))));
}

fn bootstrap(core: &FakeCore) -> Bootstrap {
    let document = json!({
        "formatVersion": 1,
        "appId": "rentnerproxy.greeting",
        "installationId": INSTALLATION,
        "generation": 1,
        "runtimeProfile": "rentnerproxy-linux-v1",
        "versions": { "appProtocol": "1.0.0", "platformApi": "1.0.0", "uiBridge": "1.0.0" },
        "appSocket": core.socket.with_file_name("app.sock"),
        "coreSocket": core.socket,
        "appCredential": common::APP_CREDENTIAL,
        "coreCredential": CORE_CREDENTIAL,
    });
    let identity = AppIdentity::new(
        "rentnerproxy.greeting",
        "rentnerproxy-linux-v1",
        UiBridge::Declared,
    );
    Bootstrap::parse(document.to_string().as_bytes(), &identity).unwrap()
}

#[tokio::test]
async fn the_context_must_confirm_this_generation_and_its_requested_grants() {
    let requested = [Capability::new("proxy.hosts.read.v1", "proxyHosts")];
    let core = FakeCore::start(|_, _| json_reply(200, &context()));
    let client =
        rentnerproxy_app_runtime::PlatformClient::from_bootstrap(&bootstrap(&core)).unwrap();
    assert_eq!(
        client
            .verify_context(&bootstrap(&core), &requested)
            .await
            .unwrap(),
        context()
    );
    let mismatch = client.verify_context(&bootstrap(&core), &[]).await;
    assert!(matches!(mismatch, Err(ContextError::Mismatch)));

    for (field, value) in [
        ("generation", json!(2)),
        ("installationId", json!("other-install")),
        (
            "versions",
            json!({ "appProtocol": "1.0.0", "platformApi": "1.0.0" }),
        ),
    ] {
        let mut changed = context();
        changed[field] = value;
        let core = FakeCore::start(move |_, _| json_reply(200, &changed));
        let outcome = core
            .client()
            .verify_context(&bootstrap(&core), &requested)
            .await;
        assert!(matches!(outcome, Err(ContextError::Mismatch)), "{field}");
    }

    let rejected = FakeCore::start(|_, _| problem(401, "appCredentialRejected"));
    let outcome = rejected
        .client()
        .verify_context(&bootstrap(&rejected), &requested)
        .await;
    assert!(matches!(outcome, Err(ContextError::Platform(error)) if error.stale_generation()));
}
