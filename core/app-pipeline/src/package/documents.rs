use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

use rentnerproxy_app_contracts::{
    ProtocolContracts, UiExtensionError, check_ui_extensions_detailed, ui_extensions_bytes,
};
use serde_json::Value;

use super::references;
use super::ustar::Entry;
use super::{PackageExtensionError, invalid};

const DOCUMENT_LIMIT: u64 = 4 * 1024 * 1024;
const EXTENSION_LIMIT: usize = 8 * 1024;

pub(super) struct Files<'a> {
    directory: &'a Path,
    sizes: HashMap<&'a str, u64>,
}

impl<'a> Files<'a> {
    pub fn new(directory: &'a Path, entries: &'a [Entry]) -> Self {
        let sizes = entries
            .iter()
            .filter(|entry| !entry.directory && entry.size != 0)
            .map(|entry| (entry.path.as_str(), entry.size))
            .collect();
        Self { directory, sizes }
    }

    pub fn required(&self, path: &str) -> io::Result<u64> {
        self.sizes
            .get(path)
            .copied()
            .ok_or_else(|| invalid(format!("Missing or empty candidate package file: {path}")))
    }

    pub fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        if self.required(path)? > DOCUMENT_LIMIT {
            return Err(invalid("Candidate document exceeds its size limit"));
        }
        fs::read(self.directory.join(path))
    }

    pub fn json(&self, path: &str) -> io::Result<Value> {
        decode_json(&self.read(path)?, path)
    }

    fn text(&self, path: &str) -> io::Result<String> {
        String::from_utf8(self.read(path)?)
            .ok()
            .filter(|text| !text.contains('\0') && !trim_wire(text).is_empty())
            .ok_or_else(|| invalid(format!("Invalid UTF-8 candidate document: {path}")))
    }
}

pub(super) fn decode_json(bytes: &[u8], path: &str) -> io::Result<Value> {
    let candidate_error = |_| invalid(format!("Invalid or ambiguous candidate JSON: {path}"));
    let json = rentnerproxy_artifacts::parse_json(bytes).map_err(candidate_error)?;
    rentnerproxy_artifacts::validate_wire_json(&json).map_err(candidate_error)?;
    Ok(json)
}

fn trim_wire(text: &str) -> &str {
    text.trim_matches(|character| {
        matches!(character, '\u{9}'..='\u{d}' | ' ' | '\u{a0}' | '\u{1680}'
            | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}'
            | '\u{205f}' | '\u{3000}' | '\u{feff}')
    })
}

fn nonempty_string(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|text| !trim_wire(text).is_empty() && text.encode_utf16().count() <= 256)
}

fn open_api_document(value: &Value) -> io::Result<()> {
    let version = value["openapi"].as_str().and_then(|version| {
        version
            .strip_prefix("3.0.")
            .or_else(|| version.strip_prefix("3.1."))
    });
    if !version.is_some_and(|patch| {
        (1..=3).contains(&patch.len()) && patch.bytes().all(|b| b.is_ascii_digit())
    }) || !nonempty_string(&value["info"]["title"])
        || !nonempty_string(&value["info"]["version"])
        || !value["paths"].as_object().is_some_and(|paths| {
            paths.iter().all(|(path, item)| {
                path.starts_with("x-")
                    || (path.starts_with('/') && !path.starts_with("//") && item.is_object())
            })
        })
        || value
            .get("components")
            .is_some_and(|components| !components.is_object())
    {
        return Err(invalid("Invalid candidate OpenAPI document"));
    }
    Ok(())
}

/// Check UI extension declarations and filtered operations before admitting the package.
fn ui_extensions(manifest: &Value, api: &Value, path: &str) -> io::Result<()> {
    let rejection = |issue| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            PackageExtensionError {
                document: path.to_owned(),
                issue,
            },
        )
    };
    if ui_extensions_bytes(api).is_some_and(|bytes| bytes > EXTENSION_LIMIT) {
        return Err(rejection(UiExtensionError {
            pointer: "/x-rentnerproxy-extensions".to_owned(),
            code: "extensionSizeLimit",
            message: "UI extension JSON exceeds 8 KiB",
        }));
    }
    let protocol = ProtocolContracts::new()
        .map_err(|error| invalid(format!("Could not load UI extension contract: {error}")))?;
    check_ui_extensions_detailed(&protocol, manifest, api)
        .map(|_| ())
        .map_err(rejection)
}

pub(super) fn validate(files: &Files<'_>, manifest: &Value) -> io::Result<()> {
    let license = files.text("LICENSE")?;
    let missing_license = |name: &str| {
        ["NOASSERTION", "NONE", "UNLICENSED"]
            .iter()
            .any(|unlicensed| name.eq_ignore_ascii_case(unlicensed))
    };
    if missing_license(field(&manifest["display"], "license"))
        || missing_license(trim_wire(&license))
    {
        return Err(invalid(
            "Candidate requires declared license metadata and a package license",
        ));
    }
    files.required(field(manifest, "entrypoint"))?;
    if let Some(ui) = manifest.get("ui") {
        files.text(field(ui, "entrypoint"))?;
    }

    let api_path = field(manifest, "api");
    let api = files.json(api_path)?;
    open_api_document(&api)?;
    ui_extensions(manifest, &api, api_path)?;
    let mut documents = vec![(api_path, api, references::Node::Api)];
    if let Some(schema_path) = manifest["configSchema"].as_str() {
        let schema = files.json(schema_path)?;
        if !(schema.is_boolean() || schema.is_object()) {
            return Err(invalid("Invalid candidate JSON configuration schema"));
        }
        documents.push((schema_path, schema, references::Node::Schema));
    }
    references::verify(files, documents)?;

    if let Some(migrations) = manifest["data"]["migrations"].as_array() {
        for migration in migrations {
            let path = field(migration, "path");
            if path.ends_with(".json") {
                files.json(path)?;
            } else {
                files.text(path)?;
            }
        }
    }
    Ok(())
}

fn field<'a>(record: &'a Value, key: &str) -> &'a str {
    record[key].as_str().expect("validated manifest string")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{decode_json, ui_extensions};

    #[test]
    fn admission_checks_declared_extensions_against_the_app() {
        let manifest = json!({
            "ui": {"entrypoint": "ui/index.html", "slots": []},
            "permissions": ["view"],
            "capabilities": [{"id": "proxy.hosts.read.v1", "scope": "proxyHosts"}],
        });
        let page = |entry: &str| {
            json!({"x-rentnerproxy-extensions": {"version": "1.0.0", "extensions": [{
                "target": "app.page", "id": "checks", "title": "Checks", "entry": entry,
                "navigation": {"group": "operations", "icon": "activity"},
            }]}})
        };
        let path = "api/openapi.json";
        assert!(ui_extensions(&manifest, &json!({"paths": {}}), path).is_ok());
        assert!(ui_extensions(&manifest, &page("overview"), path).is_ok());
        assert!(ui_extensions(&manifest, &page("settings"), path).is_err());
        let broken = json!({"x-rentnerproxy-extensions": {"version": "2.0.0", "extensions": []}});
        assert!(ui_extensions(&manifest, &broken, path).is_err());
    }

    #[test]
    fn admission_checks_results_when_the_app_has_no_extensions() {
        let manifest = json!({"requires": {"platformApi": ">=1.1.0 <2.0.0"}});
        let api = json!({"paths": {"/app/v1/api/list-hosts": {"post": {
            "x-rentnerproxy-access": {
                "permissionKey": "view",
                "results": {
                    "capability": {"id": "proxy.hosts.read.v1", "scope": "proxyHosts"},
                    "listField": "hosts",
                    "resourceIdField": "proxyHostId",
                },
            },
        }}}});
        let failure = ui_extensions(&manifest, &api, "api/openapi.json").unwrap_err();
        let issue = failure
            .get_ref()
            .unwrap()
            .downcast_ref::<super::PackageExtensionError>()
            .unwrap();
        assert_eq!(issue.issue.code, "unfilterableResults");
        assert_eq!(
            issue.issue.pointer,
            "/paths/~1app~1v1~1api~1list-hosts/post/responses/200"
        );
    }

    #[test]
    fn package_json_rejects_duplicate_names_and_malformed_utf8() {
        let path = "schemas/config.json";
        for bytes in [
            &br#"{"healthy":false,"healthy":true}"#[..],
            &br#"{"healthy":false,"\u0068ealthy":true}"#[..],
            &[0x22, 0xc0, 0xaf, 0x22],
        ] {
            assert!(decode_json(bytes, path).is_err());
        }
        let distinct =
            decode_json(br#"{"healthy":true,"nested":{"healthy":false}}"#, path).unwrap();
        assert_eq!(distinct["healthy"], true);
        assert_eq!(distinct["nested"]["healthy"], false);
    }
}
