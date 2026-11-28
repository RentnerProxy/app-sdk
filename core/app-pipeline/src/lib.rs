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
