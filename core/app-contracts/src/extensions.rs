use std::collections::HashSet;

use serde_json::Value;

use crate::{ContractError, ProtocolContracts};

/// Check the `x-rentnerproxy-extensions` member of an app's OpenAPI document against the app's
/// already validated manifest. Returns `Ok(false)` when the app declares no extensions.
///
/// Pages and row actions open declared routes, permissions come from the manifest, and every
/// column operation filters its cells per proxy host, so the platform can drop the cells a user
/// may not see. This mirrors `checkUiExtensions` of the TypeScript SDK.
pub fn check_ui_extensions(
    protocol: &ProtocolContracts,
    manifest: &Value,
    api: &Value,
) -> Result<bool, ContractError> {
    let Some(document) = api.get("x-rentnerproxy-extensions") else {
        return Ok(false);
    };
    let invalid = ContractError::InvalidExtensions;
    protocol
        .validate("UiExtensions", document)
        .map_err(|_| invalid)?;
    if manifest.get("ui").is_none() {
        return Err(invalid);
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
    for extension in document["extensions"].as_array().into_iter().flatten() {
        if extension
            .get("permission")
            .is_some_and(|key| !key.as_str().is_some_and(|key| permissions.contains(key)))
        {
            return Err(invalid);
        }
        let entry = extension["entry"].as_str().unwrap_or_default();
        if extension["target"] != "proxyHosts.table.column" {
            if !routes.contains(entry) {
                return Err(invalid);
            }
            continue;
        }
        let post = &api["paths"][format!("/app/v1/api/{entry}").as_str()]["post"];
        let access = &post["x-rentnerproxy-access"];
        let results = &access["results"];
        let filters_hosts = post["operationId"] == entry
            && protocol.validate("OperationAccess", access).is_ok()
            && access["permissionKey"]
                .as_str()
                .is_some_and(|key| permissions.contains(key))
            && access.get("resource").is_none()
            && reads_hosts
            && is_host_read(&results["capability"])
            && results["listField"] == "cells"
            && results["resourceIdField"] == "proxyHostId";
        if !filters_hosts {
            return Err(invalid);
        }
    }
    Ok(true)
}

fn is_host_read(capability: &Value) -> bool {
    capability["id"] == "proxy.hosts.read.v1" && capability["scope"] == "proxyHosts"
}
