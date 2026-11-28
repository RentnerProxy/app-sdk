use rentnerproxy_app_runtime::{AppIdentity, Bootstrap, BootstrapError, UiBridge};
use serde_json::{Value, json};

fn descriptor() -> Value {
    json!({
        "formatVersion": 1,
        "appId": "rentnerproxy.greeting",
        "installationId": "greeting-install",
        "generation": 7,
        "runtimeProfile": "rentnerproxy-linux-v1",
        "versions": { "appProtocol": "1.0.0", "platformApi": "1.0.0", "uiBridge": "1.0.0" },
        "appSocket": "/run/rentnerproxy/greeting/app.sock",
        "coreSocket": "/run/rentnerproxy/greeting/core.sock",
        "appCredential": "a".repeat(64),
        "coreCredential": "b".repeat(64),
    })
}

fn identity() -> AppIdentity {
    AppIdentity::new(
        "rentnerproxy.greeting",
        "rentnerproxy-linux-v1",
        UiBridge::Declared,
    )
}

fn parse(document: &Value, identity: &AppIdentity) -> Result<Bootstrap, BootstrapError> {
    Bootstrap::parse(document.to_string().as_bytes(), identity)
}

#[test]
fn a_descriptor_for_this_app_is_read_with_its_sockets_and_generation() {
    let bootstrap = parse(&descriptor(), &identity()).unwrap();
    assert_eq!(bootstrap.app_id(), "rentnerproxy.greeting");
    assert_eq!(bootstrap.installation_id(), "greeting-install");
    assert_eq!(bootstrap.generation(), 7);
    assert_eq!(bootstrap.runtime_profile(), "rentnerproxy-linux-v1");
    assert_eq!(bootstrap.versions().ui_bridge(), Some("1.0.0"));
    assert_eq!(
        bootstrap.app_socket().to_str(),
        Some("/run/rentnerproxy/greeting/app.sock")
    );
    assert_eq!(
        bootstrap.core_socket().to_str(),
        Some("/run/rentnerproxy/greeting/core.sock")
    );
}

#[test]
fn a_descriptor_of_any_protocol_version_of_major_one_is_served() {
    for version in ["1.0.0", "1.1.0", "1.7.3"] {
        let mut document = descriptor();
        document["versions"] = json!({
            "appProtocol": version, "platformApi": version, "uiBridge": version,
        });
        let bootstrap = parse(&document, &identity()).unwrap();
        assert_eq!(bootstrap.versions().app_protocol(), version);
        assert_eq!(bootstrap.versions().platform_api(), version);
    }
    let mut mixed = descriptor();
    mixed["versions"] = json!({
        "appProtocol": "1.0.0", "platformApi": "1.1.0", "uiBridge": "1.0.0",
    });
    parse(&mixed, &identity()).unwrap();
    // Another major is not this protocol.
    let mut future = descriptor();
    future["versions"]["platformApi"] = json!("2.0.0");
    assert!(matches!(
        parse(&future, &identity()),
        Err(BootstrapError::Invalid)
    ));
}

#[test]
fn debug_output_redacts_both_credentials() {
    let debug = format!("{:?}", parse(&descriptor(), &identity()).unwrap());
    assert!(debug.contains("[redacted]"));
    assert!(!debug.contains(&"a".repeat(64)));
    assert!(!debug.contains(&"b".repeat(64)));
}

#[test]
fn shared_bootstrap_fixtures_agree_with_the_typescript_contract() {
    let fixtures: Value =
        serde_json::from_str(include_str!("../../../contracts/v1/protocol-fixtures.json")).unwrap();
    let cases = fixtures["cases"].as_array().unwrap();
    let bootstraps = cases
        .iter()
        .filter(|case| case["schema"] == "BootstrapDescriptor");
    let mut count = 0;
    for case in bootstraps {
        count += 1;
        let document = &case["document"];
        let identity = AppIdentity::new(
            document["appId"].as_str().unwrap(),
            document["runtimeProfile"].as_str().unwrap(),
            match document["versions"].get("uiBridge") {
                Some(_) => UiBridge::Declared,
                None => UiBridge::Undeclared,
            },
        );
        assert_eq!(
            parse(document, &identity).is_ok(),
            case["valid"].as_bool().unwrap(),
            "{}",
            case["title"]
        );
    }
    assert!(count > 0);
}

#[test]
fn a_descriptor_for_another_app_runtime_or_bridge_is_rejected() {
    for identity in [
        AppIdentity::new(
            "rentnerproxy.other",
            "rentnerproxy-linux-v1",
            UiBridge::Declared,
        ),
        AppIdentity::new(
            "rentnerproxy.greeting",
            "rentnerproxy-other-v1",
            UiBridge::Declared,
        ),
        AppIdentity::new(
            "rentnerproxy.greeting",
            "rentnerproxy-linux-v1",
            UiBridge::Undeclared,
        ),
    ] {
        assert!(matches!(
            parse(&descriptor(), &identity),
            Err(BootstrapError::Mismatch)
        ));
    }
    let mut backend = descriptor();
    backend["versions"]
        .as_object_mut()
        .unwrap()
        .remove("uiBridge");
    assert!(matches!(
        parse(&backend, &identity()),
        Err(BootstrapError::Mismatch)
    ));
}

#[test]
fn ambiguous_oversized_or_invalid_descriptors_are_rejected() {
    let text = descriptor().to_string();
    let duplicate = text.replacen('{', r#"{"generation":8,"#, 1);
    assert!(matches!(
        Bootstrap::parse(duplicate.as_bytes(), &identity()),
        Err(BootstrapError::Invalid)
    ));
    let padded = format!("{text}{}", " ".repeat(4096));
    assert!(matches!(
        Bootstrap::parse(padded.as_bytes(), &identity()),
        Err(BootstrapError::TooLarge)
    ));
    for invalid in [&b""[..], b"[]", b"{", b"\xef\xbb\xbf{}"] {
        assert!(matches!(
            Bootstrap::parse(invalid, &identity()),
            Err(BootstrapError::Invalid)
        ));
    }
    let mut reused = descriptor();
    reused["coreCredential"] = reused["appCredential"].clone();
    assert!(matches!(
        parse(&reused, &identity()),
        Err(BootstrapError::Invalid)
    ));
}
