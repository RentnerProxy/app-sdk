use bytes::Bytes;
use http_body_util::Full;
use hyper::{
    Response, StatusCode,
    header::{ALLOW, CONTENT_TYPE, HeaderValue},
};
use rentnerproxy_app_contracts::ProtocolContracts;
use serde_json::Value;

use super::AppProblem;
use crate::{Problem, client::new_idempotency_key};

pub(super) type Reply = Response<Full<Bytes>>;

fn reply(status: StatusCode, content_type: Option<&'static str>, body: Bytes) -> Reply {
    let mut response = Response::new(Full::new(body));
    *response.status_mut() = status;
    if let Some(content_type) = content_type {
        response
            .headers_mut()
            .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    }
    response
}

pub(super) fn json(body: Bytes) -> Reply {
    reply(StatusCode::OK, Some("application/json"), body)
}

pub(super) fn json_value(document: &Value) -> Reply {
    json(Bytes::from(document.to_string()))
}

pub(super) fn no_content() -> Reply {
    reply(StatusCode::NO_CONTENT, None, Bytes::new())
}

pub(super) fn method_not_allowed(allow: &'static str) -> Reply {
    let mut response = reply(StatusCode::METHOD_NOT_ALLOWED, None, Bytes::new());
    response
        .headers_mut()
        .insert(ALLOW, HeaderValue::from_static(allow));
    response
}

/// Answer a problem with a fresh request ID. A problem the contract rejects, such as an
/// invalid code or status, is answered as `500 internalError` instead.
pub(super) fn problem(contracts: &ProtocolContracts, problem: &AppProblem) -> Reply {
    let request_id = new_idempotency_key();
    let document = Problem::document(problem.status, &problem.code, &problem.title, &request_id);
    let (status, document) = match StatusCode::from_u16(problem.status) {
        Ok(status) if contracts.validate("Problem", &document).is_ok() => (status, document),
        _ => {
            let internal = AppProblem::internal();
            let document = Problem::document(
                internal.status,
                &internal.code,
                &internal.title,
                &request_id,
            );
            (StatusCode::INTERNAL_SERVER_ERROR, document)
        }
    };
    reply(
        status,
        Some("application/problem+json"),
        Bytes::from(document.to_string()),
    )
}
