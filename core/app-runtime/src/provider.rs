use serde_json::Value;
#[cfg(unix)]
use serde_json::json;

/// The provider API version of contract v1.
#[cfg(unix)]
const PROVIDER_VERSION: &str = "1.0.0";

/// A provider the app serves for one of its declared provider profiles, such as `monitoring`.
/// Registrations are advertised at readiness and stay fixed for the generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRegistration {
    id: String,
    profile: String,
}

impl ProviderRegistration {
    /// `id` is a record ID that is unique within the app, `profile` a provider profile the app
    /// manifest declares. The server checks both against the contract when it binds.
    pub fn new(id: impl Into<String>, profile: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            profile: profile.into(),
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    #[cfg(unix)]
    pub(crate) fn document(&self) -> Value {
        json!({ "id": self.id, "profile": self.profile, "version": PROVIDER_VERSION })
    }
}

/// Whether a schema-valid `ProviderResult` answers its `ProviderRequest`: the same profile and
/// action, the same resource, no more items than requested, and an applied load-balancer
/// revision only for the revision that was asked for.
///
/// This is the rule the platform applies before it accepts a provider result, so an app that
/// checks it first never answers with a result the platform rejects.
pub fn provider_result_answers(request: &Value, result: &Value) -> bool {
    let (asked, answer) = (&request["payload"], &result["payload"]);
    let same = |name: &str| answer[name] == asked[name];
    // JSON may write an integral limit as 2, 2.0 or 2e0, so compare it as a number. A result
    // carries no more items than requested and none above the bound of its profile.
    let within_limit = |name: &str, bound: f64| {
        answer[name]
            .as_array()
            .zip(asked["limit"].as_f64())
            .is_some_and(|(items, limit)| items.len() as f64 <= limit.min(bound))
    };
    if request["profile"] != result["profile"] {
        return false;
    }
    match request["profile"].as_str() {
        Some("monitoring") => within_limit("samples", 1_000.0),
        Some("docker-discovery") => same("connectionId") && within_limit("observations", 100.0),
        Some("load-balancer") => {
            let status = &answer["revisionStatus"];
            same("contributionId")
                && (asked["action"] != "apply"
                    || status["status"] != "applied"
                    || status["appliedRevision"] == asked["revision"])
        }
        Some("dns") => same("action") && same("challengeId"),
        Some("oidc") => same("transactionId"),
        Some("crowdsec") => same("action") && (asked["action"] != "consumeLogs" || same("batchId")),
        _ => false,
    }
}
