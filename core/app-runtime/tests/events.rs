#![cfg(unix)]

mod common;

use std::{
    ops::ControlFlow,
    sync::{Arc, Mutex},
    time::Duration,
};

use common::{FakeCore, Recorded, Step, event, fixtures, frame, head, problem, reply, stream};
use rentnerproxy_app_runtime::{
    BoxError, CallOptions, ContractError, EventError, EventHandler, FollowError, HttpOperation,
    PlatformClient, PlatformError, PlatformEvent,
};
use tokio::{sync::mpsc, time::timeout};

/// Records delivered cursors and stops after `stop_after` events.
#[derive(Default)]
struct Recorder {
    delivered: Vec<String>,
    resyncs: usize,
    stop_after: usize,
    /// Fail the first delivery with an app error.
    fail_first: bool,
}

impl EventHandler for Recorder {
    async fn on_event(&mut self, event: PlatformEvent) -> Result<ControlFlow<()>, BoxError> {
        if std::mem::take(&mut self.fail_first) {
            return Err("the app database is briefly unavailable".into());
        }
        self.delivered.push(event.cursor().to_owned());
        Ok(if self.delivered.len() >= self.stop_after {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    }

    async fn on_resync(&mut self) -> Result<(), BoxError> {
        self.resyncs += 1;
        Ok(())
    }
}

fn recorder(stop_after: usize) -> Recorder {
    Recorder {
        stop_after,
        ..Recorder::default()
    }
}

async fn follow(
    core: &FakeCore,
    cursor: Option<&str>,
    handler: &mut Recorder,
) -> Result<(), FollowError> {
    timeout(
        Duration::from_secs(8),
        core.client()
            .follow_events(cursor.map(str::to_owned), handler),
    )
    .await
    .expect("following ends in time")
}

#[tokio::test]
async fn shared_event_fixtures_are_validated_against_their_schema() {
    let fixtures = fixtures("http-fixtures.json");
    for fixture in fixtures["events"].as_array().unwrap() {
        if fixture["operation"] != "subscribeToEvents" {
            continue;
        }
        let title = fixture["title"].as_str().unwrap();
        let body = frame(&fixture["body"]);
        let core = FakeCore::start(move |_, _| stream(&[&body]));
        let mut events = core.client().events(None).await.unwrap();
        match events.next().await {
            Some(Ok(event)) => {
                assert!(fixture["valid"].as_bool().unwrap(), "{title}");
                assert_eq!(event.document(), &fixture["body"]);
                assert_eq!(event.cursor(), "Cursor_01");
                assert_eq!(event.resource_id(), Some("host-1"));
            }
            Some(Err(PlatformError::Contract(_))) => {
                assert!(!fixture["valid"].as_bool().unwrap(), "{title}")
            }
            other => panic!("{title}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn the_stream_resumes_after_the_last_cursor_once_it_ends() {
    let core = FakeCore::start(
        |request: &Recorded, _| match request.header("last-event-id") {
            Some("cursor-1") => stream(&[&frame(&event("cursor-2", "host-2"))]),
            _ => stream(&[&frame(&event("cursor-1", "host-1"))]),
        },
    );
    let mut handler = recorder(2);
    follow(&core, None, &mut handler).await.unwrap();
    assert_eq!(handler.delivered, ["cursor-1", "cursor-2"]);
    let cursors: Vec<_> = core
        .requests()
        .iter()
        .map(|request| request.header("last-event-id").map(str::to_owned))
        .collect();
    assert_eq!(cursors, [None, Some("cursor-1".to_owned())]);
}

#[tokio::test]
async fn an_expired_cursor_resynchronizes_and_subscribes_without_it() {
    let core = FakeCore::start(
        |request: &Recorded, _| match request.header("last-event-id") {
            Some(_) => problem(410, "cursorExpired"),
            None => stream(&[&frame(&event("cursor-3", "host-3"))]),
        },
    );
    let mut handler = recorder(1);
    follow(&core, Some("cursor-1"), &mut handler).await.unwrap();
    assert_eq!(handler.resyncs, 1);
    assert_eq!(handler.delivered, ["cursor-3"]);

    let expired = core.client().events(Some("cursor-1")).await.unwrap_err();
    assert!(expired.cursor_expired());
    assert_eq!(expired.api().unwrap().problem().code, "cursorExpired");
}

#[tokio::test]
async fn a_stale_generation_stops_following_and_a_missing_grant_is_final() {
    let stale = FakeCore::start(|_, _| problem(412, "staleGeneration"));
    let error = follow(&stale, None, &mut recorder(1)).await.unwrap_err();
    assert!(error.stale_generation());
    assert!(matches!(error, FollowError::Platform(_)));
    assert_eq!(stale.requests().len(), 1);

    let denied = FakeCore::start(|_, _| problem(403, "scopeDenied"));
    let error = follow(&denied, None, &mut recorder(1)).await.unwrap_err();
    assert!(!error.stale_generation());
    assert_eq!(
        error.platform().unwrap().api().unwrap().problem().code,
        "scopeDenied"
    );
    assert_eq!(denied.requests().len(), 1);
}

#[tokio::test]
async fn an_oversized_event_never_reaches_the_app_and_is_not_fetched_again() {
    let data = format!("data: {{\"padding\":\"{}\"}}\n\n", "x".repeat(1_048_576));
    let core = FakeCore::start(move |_, _| stream(&[data.as_bytes()]));
    let mut handler = recorder(1);
    let error = follow(&core, None, &mut handler).await.unwrap_err();
    assert!(matches!(
        error.platform(),
        Some(PlatformError::Event(EventError::Oversized))
    ));
    assert!(handler.delivered.is_empty());
    assert_eq!(core.requests().len(), 1);
}

#[tokio::test]
async fn an_event_with_invalid_or_truncated_utf8_is_final() {
    for chunks in [
        vec![b"data: {\"x\":\"\xff\"}\n\n".to_vec()],
        vec![b"data: {\"x\":\"".to_vec(), vec![0xc3]],
    ] {
        let core = FakeCore::start(move |_, _| {
            let chunks: Vec<&[u8]> = chunks.iter().map(Vec::as_slice).collect();
            stream(&chunks)
        });
        let mut handler = recorder(1);
        let error = follow(&core, None, &mut handler).await.unwrap_err();
        assert!(matches!(
            error.platform(),
            Some(PlatformError::Event(EventError::InvalidUtf8))
        ));
        assert!(handler.delivered.is_empty());
        assert_eq!(core.requests().len(), 1);
    }
}

#[tokio::test]
async fn an_event_the_contract_rejects_is_final() {
    let padding = format!("{{\"padding\":\"{}\"}}", "x".repeat(1_048_576 - 14));
    assert_eq!(padding.len(), 1_048_576);
    let data = format!("data: {padding}\r\n\r\n");
    let core = FakeCore::start(move |_, _| stream(&[data.as_bytes()]));
    let error = follow(&core, None, &mut recorder(1)).await.unwrap_err();
    // The size check admits it; the contract rejects the padding document.
    assert!(matches!(error.platform(), Some(PlatformError::Contract(_))));
    assert_eq!(core.requests().len(), 1);
}

#[tokio::test]
async fn an_undecodable_subscription_reply_is_final() {
    let core = FakeCore::start(|_, _| reply(500, "application/json", &[0x7b, 0xff, 0x7d]));
    let error = follow(&core, None, &mut recorder(1)).await.unwrap_err();
    assert!(matches!(error.platform(), Some(PlatformError::Response(_))));
    assert_eq!(core.requests().len(), 1);
}

#[tokio::test]
async fn a_reply_without_an_event_stream_is_rejected() {
    let core = FakeCore::start(|_, _| reply(200, "application/json", b"{}"));
    let outcome = core.client().events(None).await;
    assert!(matches!(outcome, Err(PlatformError::NotEventStream)));
}

#[tokio::test]
async fn a_stopping_handler_receives_no_buffered_event() {
    let mut chunk = frame(&event("cursor-1", "host-1"));
    chunk.extend(frame(&event("cursor-2", "host-2")));
    let core = FakeCore::start(move |_, _| stream(&[&chunk]));
    let mut handler = recorder(1);
    follow(&core, None, &mut handler).await.unwrap();
    assert_eq!(handler.delivered, ["cursor-1"]);
}

#[tokio::test]
async fn a_failing_handler_receives_the_event_again_after_reconnecting() {
    let core = FakeCore::start(|_, _| stream(&[&frame(&event("cursor-1", "host-1"))]));
    let mut handler = Recorder {
        stop_after: 1,
        fail_first: true,
        ..Recorder::default()
    };
    follow(&core, None, &mut handler).await.unwrap();
    assert_eq!(handler.delivered, ["cursor-1"]);
    let requests = core.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].header("last-event-id"), None);
}

#[tokio::test]
async fn events_are_delivered_on_an_open_stream_without_waiting_for_more_bytes() {
    let (sender, receiver) = mpsc::unbounded_channel();
    let receiver = Arc::new(Mutex::new(Some(receiver)));
    let core = FakeCore::start(move |_, _| {
        let receiver = receiver.lock().unwrap().take().expect("one subscription");
        vec![
            Step::Write(head(200, "text/event-stream", None)),
            Step::Hold(receiver),
        ]
    });
    let mut events = core.client().events(None).await.unwrap();

    // A CR-only event ends with a CR that no LF follows: it is complete at once.
    let cr: Vec<u8> = frame(&event("cursor-1", "host-1"))
        .into_iter()
        .map(|byte| if byte == b'\n' { b'\r' } else { byte })
        .collect();
    sender.send(cr).unwrap();
    let first = timeout(Duration::from_secs(2), events.next())
        .await
        .unwrap();
    assert_eq!(first.unwrap().unwrap().cursor(), "cursor-1");

    // One event whose data lines are joined. The CRLFs are split after each CR.
    let json = event("cursor-2", "host-2").to_string();
    let split = json.find(',').unwrap() + 1;
    for chunk in [
        format!("data: {}\r", &json[..split]),
        format!("\ndata: {}\r", &json[split..]),
        "\n\r".to_owned(),
        "\n".to_owned(),
    ] {
        sender.send(chunk.into_bytes()).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let second = timeout(Duration::from_secs(2), events.next())
        .await
        .unwrap();
    assert_eq!(second.unwrap().unwrap().cursor(), "cursor-2");
    drop(sender);
    assert!(
        timeout(Duration::from_secs(2), events.next())
            .await
            .unwrap()
            .is_none()
    );
}

/// How a failing handler fails.
#[derive(Clone, Copy)]
enum Failure {
    Malformed,
    Contract,
    /// The handler calls the platform, meets a stale generation and wraps it in its own error.
    WrappedStale,
}

struct Failing {
    failure: Failure,
    stale: PlatformClient,
    calls: usize,
}

impl EventHandler for Failing {
    async fn on_event(&mut self, _: PlatformEvent) -> Result<ControlFlow<()>, BoxError> {
        self.calls += 1;
        Err(match self.failure {
            Failure::Malformed => serde_json::from_str::<u8>("x").unwrap_err().into(),
            Failure::Contract => ContractError::InvalidShape.into(),
            Failure::WrappedStale => {
                let options = CallOptions::new();
                let stale = self
                    .stale
                    .call(HttpOperation::GetPlatformContext, options)
                    .await;
                Box::new(Wrapped(stale.unwrap_err()))
            }
        })
    }

    async fn on_resync(&mut self) -> Result<(), BoxError> {
        Ok(())
    }
}

/// An app error type that wraps the platform failure it ran into.
#[derive(Debug)]
struct Wrapped(PlatformError);

impl std::fmt::Display for Wrapped {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("the app could not apply the event")
    }
}

impl std::error::Error for Wrapped {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

#[tokio::test]
async fn handler_errors_that_cannot_heal_stop_following() {
    let stale = FakeCore::start(|_, _| problem(412, "staleGeneration"));
    for (failure, is_stale) in [
        (Failure::Malformed, false),
        (Failure::Contract, false),
        (Failure::WrappedStale, true),
    ] {
        let core = FakeCore::start(|_, _| stream(&[&frame(&event("cursor-1", "host-1"))]));
        let mut handler = Failing {
            failure,
            stale: stale.client(),
            calls: 0,
        };
        let client = core.client();
        let following = client.follow_events(None, &mut handler);
        let error = timeout(Duration::from_secs(5), following)
            .await
            .unwrap()
            .unwrap_err();
        assert!(matches!(error, FollowError::Handler(_)));
        assert_eq!(error.stale_generation(), is_stale);
        assert_eq!(handler.calls, 1);
        assert_eq!(core.requests().len(), 1);
    }
}

#[tokio::test]
async fn a_briefly_unavailable_subscription_reconnects() {
    let core = FakeCore::start(|_, attempt| match attempt {
        1 => problem(503, "platformUnavailable"),
        _ => stream(&[&frame(&event("cursor-1", "host-1"))]),
    });
    let mut handler = recorder(1);
    follow(&core, None, &mut handler).await.unwrap();
    assert_eq!(handler.delivered, ["cursor-1"]);
    assert_eq!(core.requests().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn opening_a_subscription_has_the_call_deadline() {
    // The platform accepts the connection but never answers the subscription.
    let core = FakeCore::start(|_, _| vec![Step::Pause(Duration::from_secs(3_600))]);
    let outcome = core.client().events(None).await;
    assert!(matches!(outcome, Err(PlatformError::Deadline)));
}
