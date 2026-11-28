use std::path::Path;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::{Request, Response, body::Incoming, client::conn::http1};
use hyper_util::rt::TokioIo;
use rentnerproxy_app_contracts::MAX_JSON_BYTES;
use tokio::{net::UnixStream, task::JoinHandle};

use super::{BoxError, PlatformError};

/// The task that drives one HTTP/1.1 connection. Dropping it closes the connection, so a
/// response body stays readable exactly as long as its guard lives.
pub(super) struct Connection(JoinHandle<()>);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Send one request on a new connection. Each request has its own connection: a Unix socket
/// connects in microseconds, and no idle connection can go stale between calls.
pub(super) async fn send(
    socket: &Path,
    request: Request<Full<Bytes>>,
) -> Result<(Response<Incoming>, Connection), BoxError> {
    let stream = UnixStream::connect(socket).await?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await?;
    let guard = Connection(tokio::spawn(async move {
        // A failed connection surfaces as an error of the request or its body.
        let _ = connection.await;
    }));
    sender.ready().await?;
    let response = sender.send_request(request).await?;
    Ok((response, guard))
}

/// Read a body up to the JSON size limit. Only the transport and the limit can fail here.
pub(super) async fn collect(body: Incoming) -> Result<Bytes, PlatformError> {
    match Limited::new(body, MAX_JSON_BYTES).collect().await {
        Ok(collected) => Ok(collected.to_bytes()),
        Err(error) if error.is::<LengthLimitError>() => Err(PlatformError::TooLarge),
        Err(error) => Err(PlatformError::Transport(error)),
    }
}
