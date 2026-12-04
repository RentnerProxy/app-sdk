mod results;

use std::{collections::HashSet, fmt};

use serde_json::Value;

use crate::{ContractError, ProtocolContracts};

pub(crate) const EXTENSIONS: &str = "x-rentnerproxy-extensions";

/// A location and reason for rejecting an app UI declaration or operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiExtensionError {
    /// JSON Pointer relative to the app's OpenAPI document.
    pub pointer: String,
    pub code: &'static str,
    pub message: &'static str,
}

impl UiExtensionError {
    pub(crate) fn new(
        pointer: impl Into<String>,
        code: &'static str,
        message: &'static str,
    ) -> Self {
        Self {
            pointer: pointer.into(),
            code,
            message,
        }
    }
}

impl fmt::Display for UiExtensionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: {}",
            self.pointer.escape_debug(),
            self.message
        )
    }
}

impl std::error::Error for UiExtensionError {}

/// UTF-8 bytes of the compact JSON representation of a declared UI extension document.
pub fn ui_extensions_bytes(api: &Value) -> Option<usize> {
    api.get(EXTENSIONS).map(crate::protocol::json_text_len)
}

/// Check UI extensions and result policies in an app's OpenAPI document against its already
/// validated manifest. Returns `Ok(false)` when the app declares no extensions.
///
/// Pages and row actions open declared routes, permissions come from the manifest, and every
/// column operation filters its cells per proxy host, so the platform can drop the cells a user
/// may not see. This mirrors `checkUiExtensions` of the TypeScript SDK.
pub fn check_ui_extensions(
    protocol: &ProtocolContracts,
    manifest: &Value,
    api: &Value,
) -> Result<bool, ContractError> {
    check_ui_extensions_detailed(protocol, manifest, api)
        .map_err(|_| ContractError::InvalidExtensions)
}

/// Check UI declarations and report the first rejected field as a JSON Pointer.
pub fn check_ui_extensions_detailed(
    protocol: &ProtocolContracts,
    manifest: &Value,
    api: &Value,
) -> Result<bool, UiExtensionError> {
    let declared = check_extension_declarations(protocol, manifest, api)?;
    results::check(manifest, api)?;
    Ok(declared)
}

fn check_extension_declarations(
    protocol: &ProtocolContracts,
    manifest: &Value,
    api: &Value,
) -> Result<bool, UiExtensionError> {
    let Some(document) = api.get(EXTENSIONS) else {
        return Ok(false);
    };
    protocol.validate_extension_document(document)?;
    if manifest.get("ui").is_none() {
        return Err(UiExtensionError::new(
            format!("/{EXTENSIONS}"),
            "missingAppUi",
            "App manifest must declare a UI",
        ));
    }
    let mut routes = HashSet::from(["overview"]);
    if let Some(declared) = api["x-rentnerproxy-ui"]["routes"].as_array() {
        routes.extend(declared.iter().filter_map(Value::as_str));
    }
    let permissions: HashSet<&str> = manifest["permissions"]
        .as_array()
        .map(|keys| keys.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let reads_hosts = manifest["capabilities"]
        .as_array()
        .is_some_and(|capabilities| capabilities.iter().any(is_host_read));
    for (index, extension) in document["extensions"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let error = |field, code, message| {
            UiExtensionError::new(
                format!("/{EXTENSIONS}/extensions/{index}/{field}"),
                code,
                message,
            )
        };
        if extension
            .get("permission")
            .is_some_and(|key| !key.as_str().is_some_and(|key| permissions.contains(key)))
        {
            return Err(error(
                "permission",
                "undeclaredPermission",
                "Permission must be declared in the app manifest",
            ));
        }
        let entry = extension["entry"].as_str().unwrap_or_default();
        if extension["target"] != "proxyHosts.table.column" {
            if !routes.contains(entry) {
                return Err(error(
                    "entry",
                    "undeclaredRoute",
                    "Route must be declared in x-rentnerproxy-ui.routes or be overview",
                ));
            }
            continue;
        }
        let post = &api["paths"][format!("/app/v1/api/{entry}").as_str()]["post"];
        let access = &post["x-rentnerproxy-access"];
        if post["operationId"] != entry {
            return Err(error(
                "entry",
                "undeclaredOperation",
                "Column must name a POST operation at /app/v1/api/{entry} with the same operationId",
            ));
        }
        if !reads_hosts {
            return Err(error(
                "entry",
                "missingHostReadCapability",
                "App manifest must declare proxy.hosts.read.v1 scoped to proxyHosts",
            ));
        }
        let access_pointer = format!("/paths/~1app~1v1~1api~1{entry}/post/x-rentnerproxy-access");
        let access_error = |suffix, code, message| {
            UiExtensionError::new(format!("{access_pointer}{suffix}"), code, message)
        };
        protocol.validate_extension_schema("OperationAccess", access, &access_pointer)?;
        if !access["permissionKey"]
            .as_str()
            .is_some_and(|key| permissions.contains(key))
        {
            return Err(access_error(
                "/permissionKey",
                "undeclaredPermission",
                "Permission must be declared in the app manifest",
            ));
        }
        if access.get("resource").is_some() {
            return Err(access_error(
                "/resource",
                "unexpectedResource",
                "Column operations authorize returned hosts through results",
            ));
        }
        let results = &access["results"];
        for (field, valid, message) in [
            (
                "capability",
                is_host_read(&results["capability"]),
                "Expected proxy.hosts.read.v1 scoped to proxyHosts",
            ),
            (
                "listField",
                results["listField"] == "cells",
                "Expected cells",
            ),
            (
                "resourceIdField",
                results["resourceIdField"] == "proxyHostId",
                "Expected proxyHostId",
            ),
        ] {
            if !valid {
                return Err(access_error(
                    &format!("/results/{field}"),
                    "invalidHostResults",
                    message,
                ));
            }
        }
    }
    Ok(true)
}

fn is_host_read(capability: &Value) -> bool {
    capability["id"] == "proxy.hosts.read.v1" && capability["scope"] == "proxyHosts"
}
