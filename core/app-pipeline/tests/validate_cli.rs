#![cfg(feature = "pipeline")]

use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use serde_json::{Value, json};
use tempfile::tempdir;

fn manifest() -> Value {
    let mut manifest: Value =
        serde_json::from_str(include_str!("fixtures/app-manifest.json")).unwrap();
    manifest.as_object_mut().unwrap().remove("configSchema");
    manifest["permissions"] = json!(["read"]);
    manifest["capabilities"] = json!([{"id": "proxy.hosts.read.v1", "scope": "proxyHosts"}]);
    manifest
}

fn api() -> Value {
    json!({
        "openapi": "3.1.0", "info": {"title": "Fixture", "version": "1.0.0"},
        "paths": {"/app/v1/api/list": {"post": {
            "operationId": "list", "x-rentnerproxy-access": {"permissionKey": "read"},
            "requestBody": {"content": {"application/json": {"schema": {"type": "object"}}}},
            "responses": {"200": {"content": {"application/json": {"schema": {
                "type": "object", "properties": {"hosts": {"type": "array", "items": {
                    "type": "object", "required": ["id"], "properties": {"id": {"type": "string"}},
                }}}, "additionalProperties": false,
            }}}}},
        }}},
        "x-rentnerproxy-extensions": {"version": "1.0.0", "extensions": [{
            "id": "hello", "title": "Hello", "target": "app.page", "entry": "overview",
            "navigation": {"group": "apps", "icon": "puzzle"},
        }]},
    })
}

fn write(path: &Path, manifest: &Value, api: &Value) {
    fs::create_dir_all(path.join("api")).unwrap();
    fs::write(path.join("app.config.json"), manifest.to_string()).unwrap();
    fs::write(path.join("api/openapi.json"), api.to_string()).unwrap();
}

fn validate(path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rentnerproxy-app"))
        .arg("validate")
        .current_dir(path)
        .output()
        .unwrap()
}

fn assert_rejected(path: &Path, message: &str) {
    let result = validate(path);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success());
    assert!(stderr.contains(message), "{stderr}");
}

#[test]
fn validates_source_config_and_reports_bad_manifest_and_gateway_declarations() {
    let temp = tempdir().unwrap();
    let path = temp.path();
    let definition = manifest();
    let mut api = api();
    write(path, &definition, &api);
    let result = validate(path);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("app.config.json"));

    write(path, &json!({}), &api);
    let result = validate(path);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("app.config.json: invalidShape"));

    api["paths"]["/app/v1/api/list"]["post"]["requestBody"] = json!({});
    write(path, &definition, &api);
    let result = validate(path);
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("api/openapi.json#/paths/~1app~1v1~1api~1list/post/requestBody")
    );
}

#[test]
fn rejects_unsupported_platform_minimum_and_unfilterable_lists_without_extensions() {
    let temp = tempdir().unwrap();
    let path = temp.path();
    let mut definition = manifest();
    let mut api = api();
    api.as_object_mut()
        .unwrap()
        .remove("x-rentnerproxy-extensions");
    api["paths"]["/app/v1/api/list"]["post"]["x-rentnerproxy-access"]["results"] = json!({
        "capability": { "id": "proxy.hosts.read.v1", "scope": "proxyHosts" },
        "listField": "hosts", "resourceIdField": "id",
    });
    write(path, &definition, &api);
    let result = validate(path);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("platformApi minimum of 1.1.0"));

    definition["requires"]["platformApi"] = json!(">=1.1.0 <2.0.0");
    write(path, &definition, &api);
    assert!(validate(path).status.success());
    api["paths"]["/app/v1/api/list"]["post"]["responses"] = json!({});
    write(path, &definition, &api);
    let result = validate(path);
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("filterable 200 application/json response schema")
    );
}

#[test]
fn local_openapi_references_cover_non_gateway_paths_and_components() {
    let temp = tempdir().unwrap();
    let path = temp.path();
    let mut api = api();
    api["paths"]["/info"] = json!({"get": {"responses": {
        "200": {"$ref": "responses.json#/Info"},
    }}});
    api["components"]["schemas"]["Unused"] = json!({"$ref": "#/components/schemas/Info"});
    write(path, &manifest(), &api);
    assert_rejected(
        path,
        "Missing or empty candidate package file: api/responses.json",
    );

    fs::write(
        path.join("api/responses.json"),
        r#"{"Info":{"description":"Info"}}"#,
    )
    .unwrap();
    assert_rejected(
        path,
        "Candidate JSON reference does not resolve inside its package",
    );

    api["components"]["schemas"]["Info"] = json!({"type": "object"});
    write(path, &manifest(), &api);
    assert!(validate(path).status.success());
}

#[test]
fn local_configuration_schema_must_exist_and_its_references_must_resolve() {
    let temp = tempdir().unwrap();
    let path = temp.path();
    let mut definition = manifest();
    definition["configSchema"] = json!("schemas/settings.json");
    write(path, &definition, &api());
    assert_rejected(
        path,
        "Missing or empty candidate package file: schemas/settings.json",
    );

    fs::create_dir(path.join("schemas")).unwrap();
    fs::write(path.join("schemas/settings.json"), "[]").unwrap();
    assert_rejected(path, "Invalid candidate JSON configuration schema");

    fs::write(
        path.join("schemas/settings.json"),
        r#"{"$ref":"values.json#/Enabled"}"#,
    )
    .unwrap();
    fs::write(path.join("schemas/values.json"), "{}").unwrap();
    assert_rejected(
        path,
        "Candidate JSON reference does not resolve inside its package",
    );

    fs::write(path.join("schemas/values.json"), r#"{"Enabled":true}"#).unwrap();
    assert!(validate(path).status.success());
}

#[test]
fn built_ui_requires_its_entrypoint_and_bounds_nested_assets() {
    let temp = tempdir().unwrap();
    let path = temp.path();
    let mut definition = manifest();
    definition["target"] = json!("linux-amd64");
    definition["source"] = json!({"repositoryId": "1", "commit": "0".repeat(40)});
    write(path, &definition, &api());
    fs::rename(path.join("app.config.json"), path.join("app.json")).unwrap();
    assert_rejected(
        path,
        "Missing or empty candidate package file: ui/index.html",
    );

    fs::create_dir_all(path.join("ui/assets")).unwrap();
    fs::write(path.join("ui/index.html"), "<!doctype html>").unwrap();
    let asset = fs::File::create(path.join("ui/assets/bundle.js")).unwrap();
    asset.set_len(8 * 1024 * 1024 + 1).unwrap();
    assert_rejected(path, "UI assets must be regular files no larger than 8 MiB");

    asset.set_len(8 * 1024 * 1024).unwrap();
    assert!(validate(path).status.success());
}
