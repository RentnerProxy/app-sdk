use serde_json::Value;

use super::UiExtensionError;
use crate::gateway::{APP_API_PREFIX, filterable_response, response_schema, valid_field, valid_id};
use crate::validation::protocol_order;

pub(super) fn check(manifest: &Value, document: &Value) -> Result<(), UiExtensionError> {
    let Some(paths) = document["paths"].as_object() else {
        return Ok(());
    };
    for (path, methods) in paths {
        let Some(id) = path.strip_prefix(APP_API_PREFIX).filter(|id| valid_id(id)) else {
            continue;
        };
        let post = &methods["post"];
        let Some(results) = post["x-rentnerproxy-access"].get("results") else {
            continue;
        };
        let operation = format!("/paths/~1app~1v1~1api~1{id}/post");
        let access = |code, message| {
            UiExtensionError::new(
                format!("{operation}/x-rentnerproxy-access/results"),
                code,
                message,
            )
        };
        let field = |key| results[key].as_str().filter(|name| valid_field(name));
        let (Some(list_field), Some(id_field)) = (field("listField"), field("resourceIdField"))
        else {
            return Err(access(
                "invalidResults",
                "Invalid x-rentnerproxy-access.results",
            ));
        };
        let minimum = manifest["requires"]["platformApi"]
            .as_str()
            .and_then(|range| range.strip_prefix(">=")?.split_once(" <"))
            .and_then(|(minimum, _)| protocol_order(minimum));
        if !minimum
            .zip(protocol_order("1.1.0"))
            .is_some_and(|(minimum, floor)| minimum >= floor)
        {
            return Err(access(
                "platformApiTooOld",
                "Results require a platformApi minimum of 1.1.0 or newer",
            ));
        }
        let response = response_schema(document, post);
        if !response.is_some_and(|schema| filterable_response(&schema, list_field, id_field)) {
            return Err(UiExtensionError::new(
                format!("{operation}/responses/200"),
                "unfilterableResults",
                "Results require a filterable 200 application/json response schema",
            ));
        }
    }
    Ok(())
}
