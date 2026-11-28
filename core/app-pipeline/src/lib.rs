#[cfg(feature = "pipeline")]
pub mod dependency;
#[cfg(feature = "pipeline")]
pub mod evidence;
#[cfg(feature = "pipeline")]
pub mod package;
#[cfg(feature = "pipeline")]
pub mod publication;
#[cfg(feature = "pipeline")]
pub mod sandbox;
#[cfg(feature = "pipeline")]
pub mod sbom;
pub mod smoke;
#[cfg(feature = "pipeline")]
pub mod source;

#[cfg(feature = "pipeline")]
use rentnerproxy_app_contracts::{ManifestEnvironment, PROTOCOL_VERSION};

#[cfg(feature = "pipeline")]
fn candidate_runtime(target: &str) -> ManifestEnvironment<'_> {
    ManifestEnvironment {
        target,
        runtime_profile: "rentnerproxy-linux-v1",
        platform_api: PROTOCOL_VERSION,
        app_protocol: PROTOCOL_VERSION,
        ui_bridge: Some(PROTOCOL_VERSION),
        engine_capabilities: &["caddy.load-balancing.v1", "caddy.crowdsec.v1"],
    }
}

#[cfg(all(test, feature = "pipeline"))]
mod tests {
    use rentnerproxy_app_contracts::PROTOCOL_VERSION;

    use super::candidate_runtime;

    /// Marketplace candidates are checked against the protocol of this SDK, so an app that
    /// requires the platform API of the SDK it is built with passes candidate validation, and an
    /// app that requires 1.0.0 or newer still passes (the range checks live in the contract
    /// tests).
    #[test]
    fn the_candidate_runtime_offers_the_exposed_protocol_version() {
        let runtime = candidate_runtime("linux-amd64");
        assert_eq!(PROTOCOL_VERSION, "1.1.0");
        assert_eq!(runtime.platform_api, PROTOCOL_VERSION);
        assert_eq!(runtime.app_protocol, PROTOCOL_VERSION);
        assert_eq!(runtime.ui_bridge, Some(PROTOCOL_VERSION));
    }
}
