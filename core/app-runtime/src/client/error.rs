use std::{error::Error, fmt};

use rentnerproxy_app_contracts::{ContractError, HttpOperation};

use crate::Problem;

/// A boxed error that can cross tasks, as transport failures and event handlers return them.
pub type BoxError = Box<dyn Error + Send + Sync + 'static>;

/// Why a platform call or event stream failed.
///
/// [`PlatformError::is_transient`] tells whether asking again can succeed: transport failures
/// and the deadline can heal, while problems with a 4xx status, replies the contract rejects,
/// undecodable replies and events, and the size limit fail the same way again.
#[derive(Debug)]
#[non_exhaustive]
pub enum PlatformError {
    /// The platform answered with a problem.
    Api(ApiError),
    /// The request or the reply violates the contract. The same reply fails again.
    Contract(ContractError),
    /// The platform reply is not valid UTF-8 JSON. Asking again returns the same reply.
    Response(HttpOperation),
    /// An event that cannot be accepted. Reconnecting delivers it again.
    Event(EventError),
    /// The reply exceeds the JSON size limit. Reading it again cannot succeed.
    TooLarge,
    /// A valid reply does not fit the type requested with `call_as`.
    Decode(serde_json::Error),
    /// The platform answered the subscription without an event stream.
    NotEventStream,
    /// Connecting, sending or receiving failed.
    Transport(BoxError),
    /// The call deadline elapsed. It confirms neither success nor failure of a change.
    Deadline,
}

impl PlatformError {
    /// Whether asking again can succeed. Problems are transient only for 429 and 5xx statuses.
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Api(error) => error.problem.status == 429 || error.problem.status >= 500,
            Self::NotEventStream | Self::Transport(_) | Self::Deadline => true,
            Self::Contract(_)
            | Self::Response(_)
            | Self::Event(_)
            | Self::TooLarge
            | Self::Decode(_) => false,
        }
    }

    /// The platform problem, if the platform answered with one.
    pub fn api(&self) -> Option<&ApiError> {
        match self {
            Self::Api(error) => Some(error),
            _ => None,
        }
    }

    /// See [`ApiError::stale_generation`].
    pub fn stale_generation(&self) -> bool {
        self.api().is_some_and(ApiError::stale_generation)
    }

    /// See [`ApiError::conflict`].
    pub fn conflict(&self) -> bool {
        self.api().is_some_and(ApiError::conflict)
    }

    /// See [`ApiError::cursor_expired`].
    pub fn cursor_expired(&self) -> bool {
        self.api().is_some_and(ApiError::cursor_expired)
    }
}

impl fmt::Display for PlatformError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Api(error) => error.fmt(formatter),
            Self::Contract(error) => {
                write!(
                    formatter,
                    "The request or reply violates the app contract: {error}"
                )
            }
            Self::Response(operation) => write!(
                formatter,
                "The platform reply to {} is not valid JSON",
                operation.id()
            ),
            Self::Event(error) => error.fmt(formatter),
            Self::TooLarge => formatter.write_str("The platform reply exceeds the size limit"),
            Self::Decode(_) => formatter.write_str("The platform reply does not fit the type"),
            Self::NotEventStream => {
                formatter.write_str("The platform did not open an event stream")
            }
            Self::Transport(_) => formatter.write_str("The platform is unreachable"),
            Self::Deadline => formatter.write_str("The platform call deadline elapsed"),
        }
    }
}

impl Error for PlatformError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Api(error) => Some(error),
            Self::Contract(error) => Some(error),
            Self::Event(error) => Some(error),
            Self::Decode(error) => Some(error),
            Self::Transport(error) => Some(error.as_ref()),
            Self::Response(_) | Self::TooLarge | Self::NotEventStream | Self::Deadline => None,
        }
    }
}

impl From<ContractError> for PlatformError {
    fn from(error: ContractError) -> Self {
        Self::Contract(error)
    }
}

/// A platform operation that failed with a problem.
#[derive(Debug, Clone)]
pub struct ApiError {
    operation: HttpOperation,
    problem: Problem,
}

impl ApiError {
    pub(super) fn new(operation: HttpOperation, problem: Problem) -> Self {
        Self { operation, problem }
    }

    pub fn operation(&self) -> HttpOperation {
        self.operation
    }

    pub fn problem(&self) -> &Problem {
        &self.problem
    }

    /// The platform replaced this generation (412), or its credential and lease are no longer
    /// current (401, or 403 when the installation context is rejected). Retrying cannot
    /// succeed: stop background work and let the platform drain this process.
    pub fn stale_generation(&self) -> bool {
        let Problem { status, code, .. } = &self.problem;
        *status == 412
            || *status == 401
            || (*status == 403 && code == "installationContextRejected")
    }

    /// The idempotency key was used for different input, or the change conflicts with the
    /// current state (409).
    pub fn conflict(&self) -> bool {
        self.problem.status == 409
    }

    /// The event cursor expired (410). Resynchronize from authorized reads and subscribe
    /// without it.
    pub fn cursor_expired(&self) -> bool {
        self.problem.status == 410
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} failed with {}",
            self.operation.id(),
            self.problem
        )
    }
}

impl Error for ApiError {}

/// Why an event of the stream cannot be accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EventError {
    /// The event, or a line that could never fit into one, exceeds the JSON size limit.
    Oversized,
    /// The stream is not valid UTF-8, or ends inside a UTF-8 sequence.
    InvalidUtf8,
    /// The event data is not JSON without duplicate members.
    InvalidJson,
}

impl fmt::Display for EventError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Oversized => "A platform event exceeds the size limit",
            Self::InvalidUtf8 => "A platform event is not valid UTF-8",
            Self::InvalidJson => "A platform event is not valid JSON",
        })
    }
}

impl Error for EventError {}
