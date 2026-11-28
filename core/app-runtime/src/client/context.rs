use std::{error::Error, fmt, time::Duration};

use rentnerproxy_app_contracts::HttpOperation;
use serde_json::Value;
use tokio::time::timeout;

use super::{CallOptions, PlatformClient, PlatformError};
use crate::Bootstrap;

/// The platform still starts its side while the app prepares for readiness; the client repeats
/// the read within this time.
const CONTEXT_TIMEOUT: Duration = Duration::from_secs(3);

/// A capability the app manifest requests, such as `proxy.hosts.read.v1` with the scope
/// `proxyHosts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capability {
    id: String,
    scope: String,
}

impl Capability {
    pub fn new(id: impl Into<String>, scope: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            scope: scope.into(),
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn scope(&self) -> &str {
        &self.scope
    }

    fn matches(&self, grant: &Value) -> bool {
        grant["id"] == self.id.as_str() && grant["scope"] == self.scope.as_str()
    }
}

/// Why the platform context does not confirm this process.
#[derive(Debug)]
#[non_exhaustive]
pub enum ContextError {
    /// The context could not be read in time.
    Platform(PlatformError),
    /// The context names another installation, generation, profile or versions, or grants a
    /// capability the app did not request.
    Mismatch,
}

impl fmt::Display for ContextError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Platform(error) => {
                write!(formatter, "The platform context is unavailable: {error}")
            }
            Self::Mismatch => formatter.write_str("Invalid platform context"),
        }
    }
}

impl Error for ContextError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Platform(error) => Some(error),
            Self::Mismatch => None,
        }
    }
}

impl PlatformClient {
    /// Verify that `core.sock` serves this installation generation before the app reports
    /// readiness: read `GET /platform/v1/context` within 3 seconds and compare it with the
    /// bootstrap. Every granted capability must be one the app requested.
    ///
    /// # Errors
    ///
    /// Returns [`ContextError::Platform`] when the context cannot be read in time and
    /// [`ContextError::Mismatch`] when it does not confirm this process.
    pub async fn verify_context(
        &self,
        bootstrap: &Bootstrap,
        requested: &[Capability],
    ) -> Result<Value, ContextError> {
        let read = self.call(HttpOperation::GetPlatformContext, CallOptions::new());
        let context = timeout(CONTEXT_TIMEOUT, read)
            .await
            .map_err(|_| ContextError::Platform(PlatformError::Deadline))?
            .map_err(ContextError::Platform)?
            .ok_or(ContextError::Mismatch)?;
        let granted = context["capabilities"].as_array();
        if context["appId"] != bootstrap.app_id()
            || context["installationId"] != bootstrap.installation_id()
            || context["generation"] != bootstrap.generation()
            || context["runtimeProfile"] != bootstrap.runtime_profile()
            || !bootstrap.versions().matches(&context["versions"])
            || !granted.is_some_and(|granted| {
                granted
                    .iter()
                    .all(|grant| requested.iter().any(|capability| capability.matches(grant)))
            })
        {
            return Err(ContextError::Mismatch);
        }
        Ok(context)
    }
}
