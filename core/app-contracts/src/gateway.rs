//! OpenAPI declarations and operation validators for the app UI gateway.

mod schema;

use std::collections::{BTreeMap, BTreeSet};

use jsonschema::Validator;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::UiExtensionError;

pub(super) use schema::filterable_response;

pub const APP_API_PREFIX: &str = "/app/v1/api/";
pub const UI_DOCUMENT_LIMIT: u64 = 4 * 1024 * 1024;
pub const UI_DECLARATION_LIMIT: usize = 8 * 1024;
const MAX_UI_ENTRIES: usize = 32;
const MAX_APP_CURSOR_LENGTH: usize = 256;
const UI: &str = "x-rentnerproxy-ui";
const ACCESS: &str = "x-rentnerproxy-access";

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiDeclarations {
    pub routes: Vec<String>,
    pub dialogs: Vec<String>,
    pub events: Vec<String>,
}

/// App UI documents use OpenAPI 3.1, the gateway's JSON Schema dialect.
pub fn check_openapi_version(document: &Value) -> Result<(), UiExtensionError> {
    let patch = document["openapi"]
        .as_str()
        .and_then(|version| version.strip_prefix("3.1."));
    if patch.is_some_and(|patch| {
        (1..=3).contains(&patch.len()) && patch.bytes().all(|byte| byte.is_ascii_digit())
    }) {
        return Ok(());
    }
    Err(UiExtensionError::new(
        "/openapi",
        "uiOpenApiVersion",
        "UI packages require OpenAPI 3.1",
    ))
}

/// Read declared UI routes, dialogs and events. `overview` is always the first route.
pub fn read_ui_declarations(document: &Value) -> Result<UiDeclarations, UiExtensionError> {
    let mut declarations = match document.get(UI) {
        Some(value) => {
            let invalid = || {
                UiExtensionError::new(
                    format!("/{UI}"),
                    "invalidUiDeclarations",
                    "Expected an object with routes, dialogs and events lists",
                )
            };
            if !value.is_object() {
                return Err(invalid());
            }
            UiDeclarations::deserialize(value).map_err(|_| invalid())?
        }
        None => UiDeclarations::default(),
    };
    for (field, entries) in [
        ("routes", &declarations.routes),
        ("dialogs", &declarations.dialogs),
        ("events", &declarations.events),
    ] {
        let pointer = format!("/{UI}/{field}");
        if entries.len() > MAX_UI_ENTRIES
            || (field == "routes"
                && entries.len() == MAX_UI_ENTRIES
                && !entries.iter().any(|entry| entry == "overview"))
        {
            return Err(UiExtensionError::new(
                pointer,
                "uiDeclarationLimit",
                "Expected at most 32 entries (routes include the default overview)",
            ));
        }
        if entries.iter().any(|entry| !valid_id(entry))
            || entries.iter().collect::<BTreeSet<_>>().len() != entries.len()
        {
            return Err(UiExtensionError::new(
                pointer,
                "invalidUiEntry",
                "Expected unique gateway identifiers",
            ));
        }
    }
    declarations.routes.retain(|route| route != "overview");
    declarations.routes.insert(0, "overview".into());
    Ok(declarations)
}

/// Read a top-level declaration interpreted by the host, limited to 8 KiB of compact JSON.
pub fn read_ui_object<'a>(
    document: &'a Value,
    key: &str,
) -> Result<Option<&'a Value>, UiExtensionError> {
    let Some(value) = document.get(key) else {
        return Ok(None);
    };
    let error = |code, message| UiExtensionError::new(format!("/{key}"), code, message);
    if !value.is_object() {
        return Err(error("invalidUiObject", "Expected a UI declaration object"));
    }
    if !serde_json::to_vec(value).is_ok_and(|bytes| bytes.len() <= UI_DECLARATION_LIMIT) {
        return Err(error(
            "uiObjectSizeLimit",
            "UI declaration JSON exceeds 8 KiB",
        ));
    }
    Ok(Some(value))
}

pub struct Operation {
    pub access: Access,
    pub request: Validator,
    pub response: Validator,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Access {
    permission_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resource: Option<Resource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    results: Option<Results>,
}

impl Access {
    pub fn valid_resource(&self, payload: &Value) -> bool {
        self.resource.as_ref().is_none_or(|resource| {
            payload[&resource.resource_id_field]
                .as_str()
                .is_some_and(valid_id)
        })
    }
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Capability {
    id: String,
    scope: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Resource {
    capability: Capability,
    resource_id_field: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Results {
    capability: Capability,
    list_field: String,
    resource_id_field: String,
}

/// Valid operations and the declarations the gateway would ignore. The runtime can use the
/// accepted operations directly and app author tooling can report the rejected ones.
#[derive(Default)]
pub struct Operations {
    pub accepted: BTreeMap<String, Operation>,
    pub rejected: Vec<UiExtensionError>,
}

/// Compile the gateway operations against a validated app manifest.
pub fn read_operations(document: &Value, manifest: &Value) -> Operations {
    let Some(paths) = document["paths"].as_object() else {
        return Operations::default();
    };
    let permissions = manifest["permissions"].as_array().into_iter().flatten();
    let permissions: BTreeSet<_> = permissions.filter_map(Value::as_str).collect();
    let capabilities: Vec<Capability> =
        serde_json::from_value(manifest["capabilities"].clone()).unwrap_or_default();
    let mut operations = Operations::default();
    let mut entries = Vec::new();
    for (path, declaration) in paths {
        let Some(id) = path.strip_prefix(APP_API_PREFIX) else {
            continue;
        };
        if declaration.get("$ref").is_some() {
            operations.rejected.push(path_issue(
                path,
                "/$ref",
                "unsupportedGatewayPathReference",
                "Declare the gateway path item inline",
            ));
            continue;
        }
        let Some(post) = declaration.get("post") else {
            continue;
        };
        if !valid_id(id) {
            operations.rejected.push(path_issue(
                path,
                "/post",
                "invalidOperationPath",
                "Gateway operation paths must end in a gateway identifier",
            ));
            continue;
        }
        entries.push((path, id, post));
        if entries.len() > schema::MAX_ENTRIES {
            return Operations {
                accepted: BTreeMap::new(),
                rejected: vec![UiExtensionError::new(
                    "/paths",
                    "gatewayOperationLimit",
                    "The gateway accepts at most 100 POST operations",
                )],
            };
        }
    }
    for (path, id, post) in entries {
        match read_operation(document, &permissions, &capabilities, path, id, post) {
            Ok(operation) => {
                operations.accepted.insert(id.to_owned(), operation);
            }
            Err(error) => operations.rejected.push(error),
        }
    }
    operations
}

fn read_operation(
    document: &Value,
    permissions: &BTreeSet<&str>,
    capabilities: &[Capability],
    path: &str,
    id: &str,
    post: &Value,
) -> Result<Operation, UiExtensionError> {
    let issue =
        |field: &str, code, message| path_issue(path, &format!("/post{field}"), code, message);
    if post["operationId"] != id {
        return Err(issue(
            "/operationId",
            "invalidOperationId",
            "Expected operationId to match the gateway path suffix",
        ));
    }
    let access = &post[ACCESS];
    let access_issue = || {
        issue(
            "/x-rentnerproxy-access",
            "invalidOperationAccess",
            "Expected a declared permission and valid resource or results policy",
        )
    };
    if !access.is_object()
        || ["resource", "results"]
            .iter()
            .filter_map(|member| access.get(member))
            .any(|policy| !policy.is_object() || !policy["capability"].is_object())
    {
        return Err(access_issue());
    }
    let access = Access::deserialize(access).map_err(|_| access_issue())?;
    if !permissions.contains(access.permission_key.as_str())
        || access.resource.as_ref().is_some_and(|resource| {
            !valid_field(&resource.resource_id_field)
                || !capabilities.contains(&resource.capability)
        })
        || access.results.as_ref().is_some_and(|results| {
            !valid_field(&results.list_field)
                || !valid_field(&results.resource_id_field)
                || !capabilities.contains(&results.capability)
        })
    {
        return Err(access_issue());
    }

    let response_issue = || {
        issue(
            "/responses/200",
            "invalidResponseSchema",
            "Expected a supported 200 application/json response schema within gateway limits",
        )
    };
    let mut response = response_schema(document, post).ok_or_else(response_issue)?;
    if let Some(results) = &access.results {
        if !filterable_response(&response, &results.list_field, &results.resource_id_field) {
            return Err(issue(
                "/responses/200",
                "unfilterableResults",
                "Results require a filterable 200 application/json response schema",
            ));
        }
        if let Some(cursor) = response["properties"].get_mut("nextCursor") {
            *cursor = json!({
                "allOf": [
                    cursor.take(),
                    { "minLength": 1, "maxLength": MAX_APP_CURSOR_LENGTH, "pattern": "^[A-Za-z0-9_-]+$" },
                ],
            });
        }
    }
    let request = schema::content_schema(document, &post["requestBody"])
        .and_then(|value| schema::expand(document, value))
        .and_then(|value| schema::compile(&value))
        .ok_or_else(|| {
            issue(
                "/requestBody",
                "invalidRequestSchema",
                "Expected a supported application/json request schema within gateway limits",
            )
        })?;
    Ok(Operation {
        access,
        request,
        response: schema::compile(&response).ok_or_else(response_issue)?,
    })
}

fn path_issue(
    path: &str,
    field: &str,
    code: &'static str,
    message: &'static str,
) -> UiExtensionError {
    let path = path.replace('~', "~0").replace('/', "~1");
    UiExtensionError::new(format!("/paths/{path}{field}"), code, message)
}

pub(super) fn response_schema(document: &Value, post: &Value) -> Option<Value> {
    schema::expand(
        document,
        schema::content_schema(document, &post["responses"]["200"])?,
    )
}

pub(super) fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    let alphanumeric = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    bytes.len() <= 64
        && bytes.first().is_some_and(alphanumeric)
        && bytes
            .iter()
            .all(|byte| alphanumeric(byte) || matches!(byte, b'_' | b'-'))
}

pub(super) fn valid_field(field: &str) -> bool {
    let bytes = field.as_bytes();
    bytes.len() <= 64
        && bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}
