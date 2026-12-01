use std::sync::LazyLock;

use rentnerproxy_app_contracts::{
    CONTRACT_SCHEMA, ContractError, Contracts, ManifestEnvironment, PROTOCOL_VERSION,
    ProtocolContracts,
};
use serde_json::{Value, json};

static FIXTURES: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../contracts/v1/fixtures.json")).unwrap()
});
static CONTRACTS: LazyLock<Contracts> = LazyLock::new(|| Contracts::new().unwrap());

fn documents() -> Value {
    profile_documents(&FIXTURES["profiles"][0])
}

fn profile_documents(profile: &Value) -> Value {
    let name = profile["profile"].as_str().unwrap();
    let mut manifest = FIXTURES["manifest"].clone();
    manifest["id"] = json!(format!("rentnerproxy.{name}"));
    manifest["display"]["name"] = profile["name"].clone();
    manifest["providers"] = json!([name]);
    manifest["capabilities"] = profile["capabilities"].clone();
    manifest["requires"]["engineCapabilities"] = profile["engineCapabilities"].clone();
    let records = &FIXTURES["records"];
    let mut release = records["release"].clone();
    release["appId"] = manifest["id"].clone();
    let packages: Vec<_> = FIXTURES["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|fixture| {
            let mut manifest = manifest.clone();
            let mut artifact = fixture.as_object().unwrap().clone();
            manifest["target"] = artifact.remove("target").unwrap();
            artifact.insert("manifest".to_string(), manifest);
            Value::Object(artifact)
        })
        .collect();
    release["packages"] = json!(packages);

    let mut candidate = records["candidate"].clone();
    candidate["release"] = release.clone();
    let mut approval = records["approval"].clone();
    approval["candidate"] = candidate.clone();
    let mut receipt = records["receipt"].clone();
    receipt["release"] = release.clone();
    let mut catalog = records["catalog"].clone();
    catalog["releases"] = json!([release]);
    json!({
        "manifest": manifest,
        "environment": FIXTURES["environment"],
        "candidate": candidate,
        "approval": approval,
        "receipt": receipt,
        "catalog": catalog,
    })
}

fn check_compatibility(manifest: &Value, local: &Value) -> Result<(), ContractError> {
    let engine_capabilities: Vec<_> = local["engineCapabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    CONTRACTS.check_manifest_compatibility(
        manifest,
        &ManifestEnvironment {
            target: local["target"].as_str().unwrap(),
            runtime_profile: local["runtimeProfile"].as_str().unwrap(),
            platform_api: local["platformApi"].as_str().unwrap(),
            app_protocol: local["appProtocol"].as_str().unwrap(),
            ui_bridge: local["uiBridge"].as_str(),
            engine_capabilities: &engine_capabilities,
        },
    )
}

#[test]
fn six_official_profiles_publish_packages_for_both_targets() {
    for profile in FIXTURES["profiles"].as_array().unwrap() {
        let input = profile_documents(profile);
        CONTRACTS
            .check_approval_binding(&input["candidate"], &input["approval"])
            .unwrap();
        CONTRACTS
            .check_publication_binding(&input["approval"], &input["receipt"], &input["catalog"])
            .unwrap();
        let catalog = CONTRACTS.validate_catalog(&input["catalog"]).unwrap();
        let app_id = input["manifest"]["id"].as_str().unwrap();
        let version = input["manifest"]["version"].as_str().unwrap();
        let mut environment = input["environment"].clone();
        environment["engineCapabilities"] = profile["engineCapabilities"].clone();
        for target in FIXTURES["targets"].as_array().unwrap() {
            let architecture = target["target"].as_str().unwrap();
            let package = catalog.package(app_id, version, architecture).unwrap();
            assert_eq!(package.manifest()["providers"], json!([profile["profile"]]));
            environment["target"] = target["target"].clone();
            check_compatibility(package.manifest(), &environment).unwrap();
        }
    }
}

#[test]
fn approved_bytes_are_resolvable_from_the_standalone_catalog() {
    let input = documents();
    CONTRACTS
        .check_approval_binding(&input["candidate"], &input["approval"])
        .unwrap();
    CONTRACTS
        .check_publication_binding(&input["approval"], &input["receipt"], &input["catalog"])
        .unwrap();
    let catalog = CONTRACTS.validate_catalog(&input["catalog"]).unwrap();
    assert_eq!(catalog.releases()[0]["appId"], "rentnerproxy.monitoring");
    assert_eq!(catalog.revocations()[0]["version"], "0.0.9");
    let package = catalog
        .package("rentnerproxy.monitoring", "0.1.0-beta.1", "linux-arm64")
        .unwrap();
    let expected = &FIXTURES["published"];
    assert_eq!(expected["downloadUrl"], package.download_url());
    assert_eq!(expected["archiveSha256"], package.archive_sha256());
    assert_eq!(expected["archiveSizeBytes"], package.archive_size_bytes());
    assert_eq!(expected["manifestSha256"], package.manifest_sha256());
    let assets = package.release_assets();
    assert_eq!(expected["downloadUrl"], assets.archive.url);
    assert_eq!(expected["archiveSha256"], assets.archive.sha256);
    assert_eq!(expected["archiveSizeBytes"], assets.archive.size_bytes);
    assert_eq!(expected["manifestSha256"], assets.manifest_sha256);
    for (key, asset) in [("sbom", assets.sbom), ("provenance", assets.provenance)] {
        assert_eq!(expected[key]["url"], asset.url);
        assert_eq!(expected[key]["sha256"], asset.sha256);
        assert_eq!(expected[key]["sizeBytes"], asset.size_bytes);
    }
    assert_eq!(
        expected["iconPath"],
        catalog
            .icon_path("rentnerproxy.monitoring", "0.1.0-beta.1")
            .unwrap()
    );
    let icon = catalog
        .icon_target("rentnerproxy.monitoring", "0.1.0-beta.1")
        .unwrap();
    assert_eq!(expected["iconPath"], icon.path);
    assert_eq!(expected["iconSha256"], icon.sha256);
    assert_eq!(expected["iconSizeBytes"], icon.size_bytes);
    assert!(
        catalog
            .package("rentnerproxy.monitoring", "0.0.9", "linux-arm64")
            .is_none()
    );
}

#[test]
fn approvals_ignore_lexical_forms_of_the_same_bounded_integer() {
    let mut input = documents();
    input["candidate"]["build"]["attempt"] = json!(1.0);
    input["candidate"]["release"]["packages"][0]["manifest"]["data"]["migrations"][0]["fromVersion"] =
        json!(-0.0);
    CONTRACTS
        .check_approval_binding(&input["candidate"], &input["approval"])
        .unwrap();
}

fn apply_mutation(documents: &mut Value, fixture: &Value) {
    let pointer = fixture["path"].as_str().unwrap();
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    let replacement = fixture["copyFrom"].as_str().map_or_else(
        || fixture["value"].clone(),
        |source| documents.pointer(source).unwrap().clone(),
    );
    let container = documents.pointer_mut(parent).unwrap();
    let remove = fixture["remove"] == true;
    if let Some(array) = container.as_array_mut() {
        let index = key.parse::<usize>().unwrap();
        if remove {
            array.remove(index);
        } else if index == array.len() {
            array.push(replacement);
        } else {
            array[index] = replacement;
        }
    } else if remove {
        container.as_object_mut().unwrap().remove(key);
    } else {
        container[key] = replacement;
    }
}

#[test]
fn shared_cases_agree_with_the_typescript_contract() {
    for fixture in FIXTURES["cases"].as_array().unwrap() {
        let mut input = documents();
        apply_mutation(&mut input, fixture);
        if let Some(additional) = fixture["also"].as_array() {
            for mutation in additional {
                apply_mutation(&mut input, mutation);
            }
        }
        let result = match fixture["check"].as_str().unwrap() {
            "manifest" => CONTRACTS.validate_manifest(&input["manifest"]),
            "compatibility" => check_compatibility(&input["manifest"], &input["environment"]),
            "candidate" => CONTRACTS.validate_candidate(&input["candidate"]),
            "approval" => CONTRACTS.check_approval_binding(&input["candidate"], &input["approval"]),
            "publication" => CONTRACTS.check_publication_binding(
                &input["approval"],
                &input["receipt"],
                &input["catalog"],
            ),
            "catalog" => CONTRACTS.validate_catalog(&input["catalog"]).map(|_| ()),
            other => panic!("Unknown fixture check: {other}"),
        };
        let actual = result.err().map(|error| error.code());
        assert_eq!(actual, fixture["error"].as_str(), "{}", fixture["name"]);
    }
}

/// The schema pins no negotiated protocol version: platforms advertise and apps report any
/// version of major 1, and manifest ranges decide compatibility. What it still pins are two
/// independent wire versions, the provider API and the UI bridge message, both 1.0.0.
#[test]
fn the_schema_pins_no_negotiated_protocol_version() {
    fn collect(value: &Value, versions: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if let Some(Value::String(constant)) = map.get("const")
                    && constant.split('.').count() == 3
                    && constant.split('.').all(|part| part.parse::<u32>().is_ok())
                {
                    versions.push(constant.clone());
                }
                map.values().for_each(|child| collect(child, versions));
            }
            Value::Array(items) => items.iter().for_each(|child| collect(child, versions)),
            _ => {}
        }
    }
    let schema: Value = serde_json::from_str(CONTRACT_SCHEMA).unwrap();
    let mut versions = Vec::new();
    collect(&schema, &mut versions);
    assert!(!versions.is_empty());
    assert!(
        versions.iter().all(|version| version == "1.0.0"),
        "{versions:?}"
    );
    assert_eq!(PROTOCOL_VERSION, "1.3.0");
    for schema in ["AppReadiness", "BootstrapDescriptor"] {
        // A document that names the exposed version, or the version before it, is valid.
        for version in [PROTOCOL_VERSION, "1.0.0"] {
            let document = match schema {
                "AppReadiness" => {
                    json!({ "ready": true, "protocolVersion": version, "providers": [] })
                }
                _ => json!({
                    "formatVersion": 1,
                    "appId": "rentnerproxy.reference",
                    "installationId": "reference-install",
                    "generation": 7,
                    "runtimeProfile": "rentnerproxy-linux-v1",
                    "versions": { "appProtocol": version, "platformApi": version },
                    "appSocket": "/run/rentnerproxy/reference/app.sock",
                    "coreSocket": "/run/rentnerproxy/reference/core.sock",
                    "appCredential": "a".repeat(64),
                    "coreCredential": "b".repeat(64),
                }),
            };
            ProtocolContracts::new()
                .unwrap()
                .validate(schema, &document)
                .unwrap();
        }
    }
}

/// An app that requires protocol 1.0.0 or newer keeps working on a platform that advertises
/// `PROTOCOL_VERSION`, and an app that requires 1.1.0, 1.2.0 or 1.3.0 needs a platform that offers
/// it.
#[test]
fn a_platform_advertising_the_exposed_protocol_version_runs_older_apps() {
    fn environment(version: &str) -> Value {
        let mut environment = FIXTURES["environment"].clone();
        for member in ["platformApi", "appProtocol", "uiBridge"] {
            environment[member] = json!(version);
        }
        environment
    }
    fn requiring(minimum: &str) -> Value {
        let mut manifest = FIXTURES["manifest"].clone();
        for member in ["platformApi", "appProtocol", "uiBridge"] {
            manifest["requires"][member] = json!(format!(">={minimum} <2.0.0"));
        }
        manifest
    }
    let older = requiring("1.0.0");
    for version in ["1.0.0", PROTOCOL_VERSION] {
        check_compatibility(&older, &environment(version)).unwrap();
    }
    let newer = requiring("1.1.0");
    assert_eq!(
        check_compatibility(&newer, &environment("1.0.0")),
        Err(ContractError::IncompatibleManifest)
    );
    check_compatibility(&newer, &environment(PROTOCOL_VERSION)).unwrap();
    for minimum in ["1.2.0", "1.3.0"] {
        let newest = requiring(minimum);
        assert_eq!(
            check_compatibility(&newest, &environment("1.1.0")),
            Err(ContractError::IncompatibleManifest)
        );
        check_compatibility(&newest, &environment(PROTOCOL_VERSION)).unwrap();
    }
    assert_eq!(
        check_compatibility(&requiring("1.3.0"), &environment("1.2.0")),
        Err(ContractError::IncompatibleManifest)
    );
    let mut capped = requiring("1.0.0");
    capped["requires"]["platformApi"] = json!(">=1.0.0 <1.1.0");
    check_compatibility(&capped, &environment("1.0.0")).unwrap();
    assert_eq!(
        check_compatibility(&capped, &environment(PROTOCOL_VERSION)),
        Err(ContractError::IncompatibleManifest)
    );
}

/// The negotiation rule is shared with the TypeScript package through the fixtures: the lower
/// bound of each required range, which the environment must offer.
#[test]
fn negotiation_follows_the_shared_fixtures() {
    for case in FIXTURES["negotiation"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut manifest = FIXTURES["manifest"].clone();
        for member in ["platformApi", "appProtocol", "uiBridge"] {
            match case["requires"].get(member) {
                Some(range) => manifest["requires"][member] = range.clone(),
                None => {
                    manifest["requires"].as_object_mut().unwrap().remove(member);
                }
            }
        }
        if case["requires"].get("uiBridge").is_none() {
            manifest.as_object_mut().unwrap().remove("ui");
        }
        let offered = &case["offered"];
        let environment = ManifestEnvironment {
            target: "linux-amd64",
            runtime_profile: "rentnerproxy-linux-v1",
            platform_api: offered["platformApi"].as_str().unwrap(),
            app_protocol: offered["appProtocol"].as_str().unwrap(),
            ui_bridge: offered["uiBridge"].as_str(),
            engine_capabilities: &[],
        };
        let negotiated = CONTRACTS.negotiate_versions(&manifest, &environment);
        match case["negotiated"].as_object() {
            None => assert_eq!(
                negotiated,
                Err(ContractError::IncompatibleManifest),
                "{name}"
            ),
            Some(expected) => {
                let negotiated = negotiated.expect(name);
                assert_eq!(negotiated.platform_api, expected["platformApi"], "{name}");
                assert_eq!(negotiated.app_protocol, expected["appProtocol"], "{name}");
                assert_eq!(
                    negotiated.ui_bridge.as_deref(),
                    expected.get("uiBridge").and_then(Value::as_str),
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn shared_extension_fixtures_agree_with_the_typescript_checker() {
    let fixtures: Value = serde_json::from_str(include_str!(
        "../../../contracts/v1/extension-fixtures.json"
    ))
    .unwrap();
    let protocol = ProtocolContracts::new().unwrap();
    let cases = fixtures["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases
        .iter()
        .chain(fixtures["resultPolicyCases"].as_array().unwrap())
    {
        let mut manifest = FIXTURES["manifest"].clone();
        for member in ["permissions", "capabilities"] {
            if let Some(value) = case.get(member) {
                manifest[member] = value.clone();
            }
        }
        manifest["requires"]["platformApi"] = case["platformApi"]
            .as_str()
            .unwrap_or(">=1.1.0 <2.0.0")
            .into();
        if case["withoutUi"] == true {
            manifest.as_object_mut().unwrap().remove("ui");
            manifest["requires"]
                .as_object_mut()
                .unwrap()
                .remove("uiBridge");
        }
        CONTRACTS.validate_manifest(&manifest).unwrap();
        let mut api = fixtures["api"].clone();
        if case["resultOnly"] == true {
            let path = "/app/v1/api/get-host-cells";
            let mut operation = api["paths"][path].clone();
            if let Some(response) = case.get("response") {
                operation["post"]["responses"]["200"] = response.clone();
            }
            api["paths"] = json!({path: operation});
        }
        if !case["extensions"].is_null() {
            api["x-rentnerproxy-extensions"] = case["extensions"].clone();
        }
        let expected = if case["valid"] == true {
            Ok(!case["extensions"].is_null())
        } else {
            Err(ContractError::InvalidExtensions)
        };
        assert_eq!(
            rentnerproxy_app_contracts::check_ui_extensions(&protocol, &manifest, &api),
            expected,
            "{}",
            case["name"].as_str().unwrap()
        );
        if let Some(expected) = case.get("issue") {
            let issue = rentnerproxy_app_contracts::check_ui_extensions_detailed(
                &protocol, &manifest, &api,
            )
            .unwrap_err();
            assert_eq!(
                json!({"pointer": issue.pointer, "code": issue.code}),
                *expected
            );
        }
    }
}
