use rentnerproxy_app_pipeline::smoke::bootstrap;
use serde_json::{Value, json};

fn input(range: &str, ui: bool) -> Value {
    let fixtures: Value =
        serde_json::from_str(include_str!("../../../contracts/v1/fixtures.json")).unwrap();
    let mut manifest = fixtures["manifest"].clone();
    for member in ["platformApi", "appProtocol", "uiBridge"] {
        manifest["requires"][member] = json!(range);
    }
    if !ui {
        manifest.as_object_mut().unwrap().remove("ui");
        manifest["requires"]
            .as_object_mut()
            .unwrap()
            .remove("uiBridge");
    }
    json!({ "manifest": manifest })
}

/// The smoke bootstraps an app with the versions its manifest negotiates, so an app built for 1.0.0
/// or 1.1.0 keeps getting that version although the SDK implements 1.3.0.
#[test]
fn a_candidate_is_bootstrapped_with_its_negotiated_versions() {
    for (range, expected) in [
        (">=1.0.0 <2.0.0", "1.0.0"),
        (">=1.1.0 <2.0.0", "1.1.0"),
        (">=1.2.0 <2.0.0", "1.2.0"),
        (">=1.3.0 <2.0.0", "1.3.0"),
        (">=1.0.0 <1.1.0", "1.0.0"),
    ] {
        let descriptor = bootstrap(&input(range, true)).unwrap();
        assert_eq!(
            descriptor["versions"],
            json!({ "appProtocol": expected, "platformApi": expected, "uiBridge": expected }),
            "{range}"
        );
    }
}

/// An app that reads the user's permission keys from the UI context requires UI bridge 1.2.0 and
/// keeps the lower bounds of its other ranges.
#[test]
fn a_candidate_that_requires_ui_bridge_1_2_0_gets_it() {
    let mut input = input(">=1.0.0 <2.0.0", true);
    input["manifest"]["requires"]["uiBridge"] = json!(">=1.2.0 <2.0.0");
    let descriptor = bootstrap(&input).unwrap();
    assert_eq!(
        descriptor["versions"],
        json!({ "appProtocol": "1.0.0", "platformApi": "1.0.0", "uiBridge": "1.2.0" })
    );
}

#[test]
fn an_app_without_a_ui_gets_no_ui_bridge_version() {
    let descriptor = bootstrap(&input(">=1.0.0 <2.0.0", false)).unwrap();
    assert_eq!(
        descriptor["versions"],
        json!({ "appProtocol": "1.0.0", "platformApi": "1.0.0" })
    );
}

#[test]
fn a_candidate_that_needs_a_newer_protocol_is_incompatible() {
    assert!(bootstrap(&input(">=1.4.0 <2.0.0", true)).is_err());
}

/// The caller of 1.4.0 passed the protocol version it expected. It is ignored, whatever it says.
#[test]
fn the_deprecated_input_version_is_ignored() {
    for version in [
        Some(json!("1.0.0")),
        Some(json!("1.1.0")),
        Some(json!(7)),
        None,
    ] {
        let mut input = input(">=1.0.0 <2.0.0", true);
        if let Some(version) = version {
            input["version"] = version;
        }
        let descriptor = bootstrap(&input).unwrap();
        assert_eq!(descriptor["versions"]["appProtocol"], "1.0.0");
    }
}
