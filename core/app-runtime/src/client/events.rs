use std::{
    collections::VecDeque, error::Error, fmt, future::Future, ops::ControlFlow, time::Duration,
};

use http_body_util::BodyExt;
use hyper::{body::Incoming, header::CONTENT_TYPE};
use rentnerproxy_app_contracts::{ContractError, HttpOperation};
use serde_json::Value;
use tokio::time::{sleep, timeout};

use super::{
    BoxError, CallOptions, DEADLINE, EventError, PlatformClient, PlatformError,
    sse::SseDecoder,
    transport::{self, Connection},
};
use crate::{headers::has_media_type, wire};

const RECONNECT_DELAY: Duration = Duration::from_secs(1);

/// A durable platform event, validated against `PlatformEvent`. Events arrive at least once:
/// deduplicate by [`PlatformEvent::id`] and persist [`PlatformEvent::cursor`] after applying one.
#[derive(Debug, Clone, PartialEq)]
pub struct PlatformEvent {
    document: Value,
}

impl PlatformEvent {
    fn text(&self, name: &str) -> Option<&str> {
        self.document[name].as_str()
    }

    /// The event ID to deduplicate by.
    pub fn id(&self) -> &str {
        self.text("id").unwrap_or_default()
    }

    /// The cursor to resume after this event.
    pub fn cursor(&self) -> &str {
        self.text("cursor").unwrap_or_default()
    }

    /// The event type, such as `proxyHostUpdated`.
    pub fn event_type(&self) -> &str {
        self.text("type").unwrap_or_default()
    }

    pub fn occurred_at(&self) -> &str {
        self.text("occurredAt").unwrap_or_default()
    }

    pub fn resource_id(&self) -> Option<&str> {
        self.text("resourceId")
    }

    pub fn revision(&self) -> Option<&str> {
        self.text("revision")
    }

    /// The whole event document, including fields of the event type such as `payload`.
    pub fn document(&self) -> &Value {
        &self.document
    }

    pub fn into_document(self) -> Value {
        self.document
    }
}

/// The durable event stream, opened once by [`PlatformClient::events`].
///
/// Events completed before a failure are delivered first; after a failure or the end of the
/// stream, [`EventStream::next`] returns `None`.
pub struct EventStream {
    client: PlatformClient,
    body: Incoming,
    _connection: Connection,
    decoder: SseDecoder,
    ready: VecDeque<String>,
    failure: Option<PlatformError>,
    finished: bool,
}

impl fmt::Debug for EventStream {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EventStream")
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}

impl EventStream {
    /// Wait for the next event.
    pub async fn next(&mut self) -> Option<Result<PlatformEvent, PlatformError>> {
        loop {
            if let Some(data) = self.ready.pop_front() {
                let event = self.client.event(&data);
                if event.is_err() {
                    self.stop();
                }
                return Some(event);
            }
            if let Some(failure) = self.failure.take() {
                self.stop();
                return Some(Err(failure));
            }
            if self.finished {
                return None;
            }
            match self.body.frame().await {
                Some(Ok(frame)) => {
                    if let Ok(chunk) = frame.into_data()
                        && let Err(error) = self.decoder.push(&chunk, &mut self.ready)
                    {
                        self.fail(PlatformError::Event(error));
                    }
                }
                Some(Err(error)) => self.fail(PlatformError::Transport(Box::new(error))),
                None => {
                    self.finished = true;
                    if let Err(error) = self.decoder.finish(&mut self.ready) {
                        self.failure = Some(PlatformError::Event(error));
                    }
                }
            }
        }
    }

    fn fail(&mut self, error: PlatformError) {
        self.finished = true;
        self.failure = Some(error);
    }

    fn stop(&mut self) {
        self.finished = true;
        self.ready.clear();
        self.failure = None;
    }
}

/// Applies platform events for [`PlatformClient::follow_events`].
///
/// Implement the methods with `async fn`. A handler error is retried by reconnecting after one
/// second and delivering the event again. Errors that cannot heal stop following instead: a
/// final [`PlatformError`], a [`ContractError`], a `serde_json::Error` or an [`EventError`],
/// also as the source of the handler's own error type.
pub trait EventHandler: Send {
    /// Apply one event idempotently, then persist its cursor. Return `Break` to stop following;
    /// no further event is delivered.
    fn on_event(
        &mut self,
        event: PlatformEvent,
    ) -> impl Future<Output = Result<ControlFlow<()>, BoxError>> + Send;

    /// The cursor expired. Rebuild state from authorized reads; delivery restarts at the oldest
    /// retained event. An error stops following.
    fn on_resync(&mut self) -> impl Future<Output = Result<(), BoxError>> + Send;
}

/// Why [`PlatformClient::follow_events`] stopped.
#[derive(Debug)]
#[non_exhaustive]
pub enum FollowError {
    /// A final platform failure, such as a stale generation, a missing grant or an invalid
    /// event.
    Platform(PlatformError),
    /// The handler failed finally, or `on_resync` failed.
    Handler(BoxError),
}

impl FollowError {
    /// The platform failure behind this error, also when the handler returned it, directly or
    /// as the source of its own error.
    pub fn platform(&self) -> Option<&PlatformError> {
        match self {
            Self::Platform(error) => Some(error),
            Self::Handler(error) => platform_cause(error.as_ref()),
        }
    }

    /// Whether this generation is stale: stop background work and let the platform drain it.
    pub fn stale_generation(&self) -> bool {
        self.platform().is_some_and(PlatformError::stale_generation)
    }
}

impl fmt::Display for FollowError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Platform(error) => error.fmt(formatter),
            Self::Handler(error) => write!(formatter, "The event handler failed: {error}"),
        }
    }
}

impl Error for FollowError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Platform(error) => Some(error),
            Self::Handler(error) => Some(error.as_ref()),
        }
    }
}

/// What ended one connection of the event stream.
enum Interruption {
    Platform(PlatformError),
    Handler(BoxError),
    Ended,
}

impl Interruption {
    fn into_error(self) -> Option<FollowError> {
        match self {
            Self::Platform(error) => Some(FollowError::Platform(error)),
            Self::Handler(error) => Some(FollowError::Handler(error)),
            Self::Ended => None,
        }
    }
}

impl PlatformClient {
    /// Open the durable event stream once, resuming after `cursor`. Opening has the call
    /// deadline of 10 seconds; the open stream itself has none.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::Contract`] for an invalid cursor, [`PlatformError::Api`] for a
    /// problem such as an expired cursor (410), [`PlatformError::NotEventStream`] when the
    /// platform answers without an event stream, [`PlatformError::Deadline`] when it does not
    /// answer in time, and transport failures.
    pub async fn events(&self, cursor: Option<&str>) -> Result<EventStream, PlatformError> {
        let operation = HttpOperation::SubscribeToEvents;
        let prepared = self.prepare(operation, CallOptions::new(), cursor)?;
        let sending = transport::send(&self.inner.socket, self.request(&prepared)?);
        let (response, connection) = timeout(DEADLINE, sending)
            .await
            .map_err(|_| PlatformError::Deadline)?
            .map_err(PlatformError::Transport)?;
        let status = response.status().as_u16();
        if status != operation.descriptor().success_status {
            let body = timeout(DEADLINE, transport::collect(response.into_body()))
                .await
                .map_err(|_| PlatformError::Deadline)??;
            self.result(operation, status, (!body.is_empty()).then_some(&body[..]))?;
            return Err(PlatformError::NotEventStream);
        }
        if !has_media_type(
            response.headers(),
            CONTENT_TYPE.as_str(),
            "text/event-stream",
        ) {
            return Err(PlatformError::NotEventStream);
        }
        Ok(EventStream {
            client: self.clone(),
            body: response.into_body(),
            _connection: connection,
            decoder: SseDecoder::default(),
            ready: VecDeque::new(),
            failure: None,
            finished: false,
        })
    }

    fn event(&self, data: &str) -> Result<PlatformEvent, PlatformError> {
        let document =
            wire::parse(data.as_bytes()).ok_or(PlatformError::Event(EventError::InvalidJson))?;
        self.inner
            .contracts
            .validate_http_event(HttpOperation::SubscribeToEvents, &document)?;
        Ok(PlatformEvent { document })
    }

    /// Keep the durable event stream open: resume after the last applied event when the stream
    /// ends or fails transiently, and resynchronize after the cursor expired.
    ///
    /// `cursor` is the cursor of the last event the app applied durably, if any. Events arrive
    /// at least once. Following runs until the handler returns `Break`, or until a final
    /// failure; drop the future to stop it from outside.
    ///
    /// # Errors
    ///
    /// Returns [`FollowError::Platform`] for a final platform failure such as a stale
    /// generation (see [`FollowError::stale_generation`]), a missing grant or an invalid event,
    /// and [`FollowError::Handler`] for a final handler failure.
    pub async fn follow_events<H: EventHandler>(
        &self,
        cursor: Option<String>,
        handler: &mut H,
    ) -> Result<(), FollowError> {
        let mut cursor = cursor;
        loop {
            let interruption = match self.events(cursor.as_deref()).await {
                Ok(mut stream) => loop {
                    match stream.next().await {
                        Some(Ok(event)) => {
                            let next = event.cursor().to_owned();
                            match handler.on_event(event).await {
                                Ok(ControlFlow::Continue(())) => cursor = Some(next),
                                Ok(ControlFlow::Break(())) => return Ok(()),
                                Err(error) => break Interruption::Handler(error),
                            }
                        }
                        Some(Err(error)) => break Interruption::Platform(error),
                        None => break Interruption::Ended,
                    }
                },
                Err(error) => Interruption::Platform(error),
            };
            let next = match &interruption {
                Interruption::Platform(error) => classify(error),
                Interruption::Handler(error) => classify(error.as_ref()),
                Interruption::Ended => Next::Reconnect,
            };
            match next {
                Next::Resync => {
                    // An expired cursor resubscribes at once, unless the subscription had no
                    // cursor already: then the platform needs time before it can succeed.
                    if cursor.is_none() {
                        sleep(RECONNECT_DELAY).await;
                    }
                    handler.on_resync().await.map_err(FollowError::Handler)?;
                    cursor = None;
                }
                Next::Stop => {
                    if let Some(error) = interruption.into_error() {
                        return Err(error);
                    }
                }
                Next::Reconnect => sleep(RECONNECT_DELAY).await,
            }
        }
    }
}

/// How following continues after an interruption.
enum Next {
    Resync,
    Stop,
    Reconnect,
}

/// Classify an error and its causes like `isTransient` in the TypeScript client. An expired
/// cursor resynchronizes. A stale generation, a missing grant, a contract violation, undecodable
/// JSON and an invalid event cannot heal by reconnecting and stop following. Anything else, such
/// as an app database that is briefly unavailable, reconnects and delivers the event again.
fn classify(error: &(dyn Error + 'static)) -> Next {
    if let Some(platform) = platform_cause(error) {
        return if platform.cursor_expired() {
            Next::Resync
        } else if platform.is_transient() {
            Next::Reconnect
        } else {
            Next::Stop
        };
    }
    let mut cause = Some(error);
    while let Some(error) = cause {
        if error.is::<ContractError>()
            || error.is::<serde_json::Error>()
            || error.is::<EventError>()
        {
            return Next::Stop;
        }
        cause = error.source();
    }
    Next::Reconnect
}

/// The first platform failure in the chain of an error and its sources.
fn platform_cause<'a>(error: &'a (dyn Error + 'static)) -> Option<&'a PlatformError> {
    let mut cause = Some(error);
    while let Some(error) = cause {
        if let Some(platform) = error.downcast_ref() {
            return Some(platform);
        }
        cause = error.source();
    }
    None
}
