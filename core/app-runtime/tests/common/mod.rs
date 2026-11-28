#![allow(
    dead_code,
    reason = "each test target uses a different part of the support code"
)]

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use rentnerproxy_app_runtime::{PlatformBinding, PlatformClient};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::mpsc,
    task::JoinHandle,
    time::sleep,
};

pub const INSTALLATION: &str = "greeting-fixture";
pub const CORE_CREDENTIAL: &str = "cccccccccccccccccccccccccccccccccccccccccccc";
pub const APP_CREDENTIAL: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// A directory whose path the bootstrap socket pattern admits: no dot-prefixed segment.
pub fn directory() -> TempDir {
    tempfile::Builder::new()
        .prefix("rentnerproxy-test-")
        .tempdir_in("/tmp")
        .expect("create a socket directory")
}

/// One request as the fake platform received it.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Recorded {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("a JSON request body")
    }
}

/// What the fake platform writes for one request, step by step.
pub enum Step {
    Write(Vec<u8>),
    Pause(Duration),
    /// Write each chunk the test sends, until the test drops the sender.
    Hold(mpsc::UnboundedReceiver<Vec<u8>>),
}

type Handler = dyn Fn(&Recorded, usize) -> Vec<Step> + Send + Sync;

/// A `core.sock` stand-in whose handler decides every byte of every response.
pub struct FakeCore {
    pub socket: PathBuf,
    recorded: Arc<Mutex<Vec<Recorded>>>,
    task: JoinHandle<()>,
    _directory: TempDir,
}

impl Drop for FakeCore {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeCore {
    /// `handler` receives each request and its 1-based number.
    pub fn start(handler: impl Fn(&Recorded, usize) -> Vec<Step> + Send + Sync + 'static) -> Self {
        let directory = directory();
        let socket = directory.path().join("core.sock");
        let listener = UnixListener::bind(&socket).expect("bind the fake core socket");
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let handler: Arc<Handler> = Arc::new(handler);
        let task = tokio::spawn({
            let recorded = Arc::clone(&recorded);
            async move {
                while let Ok((stream, _)) = listener.accept().await {
                    let recorded = Arc::clone(&recorded);
                    let handler = Arc::clone(&handler);
                    tokio::spawn(async move {
                        let _ = serve(stream, &recorded, handler.as_ref()).await;
                    });
                }
            }
        });
        Self {
            socket,
            recorded,
            task,
            _directory: directory,
        }
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.recorded.lock().expect("requests").clone()
    }

    pub fn binding(&self) -> PlatformBinding {
        PlatformBinding::new(&self.socket, CORE_CREDENTIAL, INSTALLATION, 1)
    }

    pub fn client(&self) -> PlatformClient {
        PlatformClient::new(self.binding()).expect("a platform client")
    }
}

async fn serve(
    stream: UnixStream,
    recorded: &Mutex<Vec<Recorded>>,
    handler: &Handler,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let mut headers = Vec::new();
    loop {
        line.clear();
        reader.read_line(&mut line).await?;
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.push((name.trim().to_owned(), value.trim().to_owned()));
        }
    }
    let length = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    let request = Recorded {
        method,
        path,
        headers,
        body,
    };
    let number = {
        let mut recorded = recorded.lock().expect("requests");
        recorded.push(request.clone());
        recorded.len()
    };
    let mut stream = reader.into_inner();
    for step in handler(&request, number) {
        match step {
            Step::Write(bytes) => {
                stream.write_all(&bytes).await?;
                stream.flush().await?;
            }
            Step::Pause(duration) => sleep(duration).await,
            Step::Hold(mut chunks) => {
                while let Some(chunk) = chunks.recv().await {
                    stream.write_all(&chunk).await?;
                    stream.flush().await?;
                }
            }
        }
    }
    stream.shutdown().await
}

pub fn head(status: u16, content_type: &str, length: Option<usize>) -> Vec<u8> {
    let length = length.map_or_else(String::new, |length| {
        format!("Content-Length: {length}\r\n")
    });
    format!("HTTP/1.1 {status} Fixture\r\nContent-Type: {content_type}\r\n{length}Connection: close\r\n\r\n")
        .into_bytes()
}

pub fn reply(status: u16, content_type: &str, body: &[u8]) -> Vec<Step> {
    let mut bytes = head(status, content_type, Some(body.len()));
    bytes.extend_from_slice(body);
    vec![Step::Write(bytes)]
}

pub fn json_reply(status: u16, body: &Value) -> Vec<Step> {
    reply(status, "application/json", body.to_string().as_bytes())
}

pub fn no_content() -> Vec<Step> {
    vec![Step::Write(
        b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_vec(),
    )]
}

pub fn problem_document(status: u16, code: &str) -> Value {
    json!({
        "type": format!("urn:rentnerproxy:problem:{code}"),
        "title": "Fixture problem",
        "status": status,
        "code": code,
        "requestId": "request-1",
    })
}

pub fn problem(status: u16, code: &str) -> Vec<Step> {
    reply(
        status,
        "application/problem+json",
        problem_document(status, code).to_string().as_bytes(),
    )
}

/// An event stream whose body ends when the connection closes.
pub fn stream(chunks: &[&[u8]]) -> Vec<Step> {
    let mut steps = vec![Step::Write(head(200, "text/event-stream", None))];
    for chunk in chunks {
        steps.push(Step::Pause(Duration::from_millis(20)));
        steps.push(Step::Write(chunk.to_vec()));
    }
    steps
}

pub fn event(cursor: &str, resource: &str) -> Value {
    json!({
        "id": format!("event-{cursor}"),
        "cursor": cursor,
        "type": "proxyHostUpdated",
        "occurredAt": "2026-11-28T10:00:00.000Z",
        "resourceId": resource,
    })
}

pub fn frame(event: &Value) -> Vec<u8> {
    format!(
        "id: {}\ndata: {event}\n\n",
        event["cursor"].as_str().unwrap_or_default()
    )
    .into_bytes()
}

pub fn fixtures(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/v1")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).expect("read shared fixtures")).expect("fixtures")
}
