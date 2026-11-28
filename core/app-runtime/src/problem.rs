use std::fmt;

#[cfg(unix)]
use serde_json::{Value, json};

/// The prefix of a problem `type`; the suffix is the problem code.
pub(crate) const PROBLEM_TYPE: &str = "urn:rentnerproxy:problem:";

/// An RFC 9457 problem with a stable machine code, as the platform and apps answer failures.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Problem {
    /// The HTTP status, 400 to 599.
    pub status: u16,
    /// The stable machine code, for example `staleGeneration`.
    pub code: String,
    /// A short human-readable summary without private details.
    pub title: String,
    /// The request ID that correlates the failure in the platform logs.
    pub request_id: String,
}

impl Problem {
    /// Read a problem from a document the contract already validated.
    #[cfg(unix)]
    pub(crate) fn from_document(document: &Value) -> Option<Self> {
        Some(Self {
            status: document["status"].as_u64()?.try_into().ok()?,
            code: document["code"].as_str()?.to_owned(),
            title: document["title"].as_str()?.to_owned(),
            request_id: document["requestId"].as_str()?.to_owned(),
        })
    }

    /// The problem `type` URN, `urn:rentnerproxy:problem:<code>`.
    pub fn problem_type(&self) -> String {
        format!("{PROBLEM_TYPE}{}", self.code)
    }

    #[cfg(unix)]
    pub(crate) fn document(status: u16, code: &str, title: &str, request_id: &str) -> Value {
        json!({
            "type": format!("{PROBLEM_TYPE}{code}"),
            "title": title,
            "status": status,
            "code": code,
            "requestId": request_id,
        })
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.status, self.code)
    }
}
