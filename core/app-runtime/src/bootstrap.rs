use std::{
    env,
    error::Error,
    ffi::OsStr,
    fmt,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

use rentnerproxy_app_contracts::ContractError;
use serde_json::Value;

use crate::{contracts, secret::Secret, wire};

/// The environment variable that names the inherited descriptor of the bootstrap. The platform
/// sets it to `0` and writes the descriptor to standard input.
pub const BOOTSTRAP_FD_VARIABLE: &str = "RENTNERPROXY_APP_BOOTSTRAP_FD";
/// The descriptor is a small JSON document; anything larger is rejected unread.
const MAX_BOOTSTRAP_BYTES: u64 = 4096;
/// The isolated package check starts `bin/app serve` and passes the bootstrap on inherited fd 3.
/// Opening it by path keeps descriptor ownership out of unsafe code.
const INHERITED_BOOTSTRAP: &str = "/dev/fd/3";

/// Whether the app declares the UI bridge, and so expects its negotiated version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiBridge {
    /// The app has a UI and negotiates the UI bridge.
    Declared,
    /// The app is backend-only.
    Undeclared,
}

/// What the app expects of its bootstrap: its own ID, runtime profile and UI bridge use, as its
/// manifest declares them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppIdentity {
    app_id: String,
    runtime_profile: String,
    ui_bridge: UiBridge,
}

impl AppIdentity {
    pub fn new(
        app_id: impl Into<String>,
        runtime_profile: impl Into<String>,
        ui_bridge: UiBridge,
    ) -> Self {
        Self {
            app_id: app_id.into(),
            runtime_profile: runtime_profile.into(),
            ui_bridge,
        }
    }
}

/// The negotiated protocol versions of an installation generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versions {
    app_protocol: String,
    platform_api: String,
    ui_bridge: Option<String>,
}

impl Versions {
    fn from_document(document: &Value) -> Option<Self> {
        Some(Self {
            app_protocol: document["appProtocol"].as_str()?.to_owned(),
            platform_api: document["platformApi"].as_str()?.to_owned(),
            ui_bridge: match document.get("uiBridge") {
                None => None,
                Some(version) => Some(version.as_str()?.to_owned()),
            },
        })
    }

    pub fn app_protocol(&self) -> &str {
        &self.app_protocol
    }

    pub fn platform_api(&self) -> &str {
        &self.platform_api
    }

    pub fn ui_bridge(&self) -> Option<&str> {
        self.ui_bridge.as_deref()
    }

    /// Whether the platform negotiated versions this runtime can serve. Any version of major 1 is
    /// served, because protocol releases within it are additive: a platform that offers 1.0.0
    /// runs an app built for 1.1.0, which then keeps to the 1.0.0 features its manifest requires.
    /// The UI bridge version is present exactly when the app declares a UI.
    fn supported(&self, ui_bridge: UiBridge) -> bool {
        is_v1(&self.app_protocol)
            && is_v1(&self.platform_api)
            && match ui_bridge {
                UiBridge::Declared => self.ui_bridge.as_deref().is_some_and(is_v1),
                UiBridge::Undeclared => self.ui_bridge.is_none(),
            }
    }

    /// The app protocol version to report at readiness: the one the platform negotiated, capped
    /// at the one this runtime implements. A platform that checks the reported version against
    /// what it advertised accepts it, and a newer platform accepts the older app version.
    #[cfg(unix)]
    pub(crate) fn reported_protocol(&self) -> &str {
        use rentnerproxy_app_contracts::PROTOCOL_VERSION;
        if protocol_order(&self.app_protocol) <= protocol_order(PROTOCOL_VERSION) {
            &self.app_protocol
        } else {
            PROTOCOL_VERSION
        }
    }

    /// Whether a decoded `versions` object names exactly these versions.
    #[cfg(unix)]
    pub(crate) fn matches(&self, document: &Value) -> bool {
        let Some(fields) = document.as_object() else {
            return false;
        };
        fields.len() == 2 + usize::from(self.ui_bridge.is_some())
            && Self::from_document(document).as_ref() == Some(self)
    }
}

/// Whether `version` is a protocol version of major 1, such as `1.1.0`.
fn is_v1(version: &str) -> bool {
    let mut parts = version.split('.');
    parts.next() == Some("1")
        && parts.clone().count() == 2
        && parts.all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

/// The minor and patch number of a version of major 1, for ordering. Bootstrap validation has
/// already admitted only canonical numbers of at most six digits.
#[cfg(unix)]
fn protocol_order(version: &str) -> (u32, u32) {
    let mut parts = version
        .split('.')
        .skip(1)
        .map(|part| part.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// The descriptor the platform hands to one app process: its installation generation, the
/// private socket paths and one credential per socket direction.
///
/// `Debug` output redacts both credentials. Keep the descriptor out of logs and command lines.
#[derive(Debug, Clone)]
pub struct Bootstrap {
    app_id: String,
    installation_id: String,
    generation: u64,
    runtime_profile: String,
    versions: Versions,
    app_socket: PathBuf,
    core_socket: PathBuf,
    // Only the socket client and server read the credentials.
    #[cfg_attr(not(unix), expect(dead_code))]
    app_credential: Secret,
    #[cfg_attr(not(unix), expect(dead_code))]
    core_credential: Secret,
}

impl Bootstrap {
    /// Read and check the bootstrap of this process: from standard input when
    /// `RENTNERPROXY_APP_BOOTSTRAP_FD` is `0`, or from inherited fd 3 when the process runs as
    /// `app serve` without that variable, as the isolated package check starts it.
    ///
    /// Call it once at startup, before serving. It reads blocking until the platform closes the
    /// descriptor.
    ///
    /// # Errors
    ///
    /// Returns [`BootstrapError::Missing`] without a bootstrap source, and the errors of
    /// [`Bootstrap::parse`] for an unreadable, oversized or foreign descriptor.
    pub fn read(identity: &AppIdentity) -> Result<Self, BootstrapError> {
        let mut arguments = env::args_os().skip(1);
        let source: Box<dyn Read> = match env::var_os(BOOTSTRAP_FD_VARIABLE) {
            Some(descriptor) if descriptor == "0" => Box::new(io::stdin().lock()),
            None if arguments.next().as_deref() == Some(OsStr::new("serve"))
                && arguments.next().is_none() =>
            {
                Box::new(File::open(INHERITED_BOOTSTRAP).map_err(BootstrapError::Read)?)
            }
            _ => return Err(BootstrapError::Missing),
        };
        let mut bytes = Vec::new();
        source
            .take(MAX_BOOTSTRAP_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(BootstrapError::Read)?;
        Self::parse(&bytes, identity)
    }

    /// Check a descriptor: at most 4 KiB of JSON without duplicate members, a valid
    /// `BootstrapDescriptor`, and the app ID, runtime profile and versions this app expects.
    ///
    /// # Errors
    ///
    /// Returns [`BootstrapError::TooLarge`], [`BootstrapError::Invalid`] for a descriptor the
    /// contract rejects, [`BootstrapError::Mismatch`] for another app, runtime profile or
    /// version, and [`BootstrapError::Contracts`] when the bundled contract cannot be compiled.
    pub fn parse(bytes: &[u8], identity: &AppIdentity) -> Result<Self, BootstrapError> {
        if bytes.len() as u64 > MAX_BOOTSTRAP_BYTES {
            return Err(BootstrapError::TooLarge);
        }
        let document = wire::parse(bytes).ok_or(BootstrapError::Invalid)?;
        // The contract checks the shape, the socket paths and distinct credentials.
        contracts()
            .map_err(BootstrapError::Contracts)?
            .validate("BootstrapDescriptor", &document)
            .map_err(|_| BootstrapError::Invalid)?;
        let bootstrap = Self::from_document(&document).ok_or(BootstrapError::Invalid)?;
        if bootstrap.app_id != identity.app_id
            || bootstrap.runtime_profile != identity.runtime_profile
            || !bootstrap.versions.supported(identity.ui_bridge)
        {
            return Err(BootstrapError::Mismatch);
        }
        Ok(bootstrap)
    }

    fn from_document(document: &Value) -> Option<Self> {
        let text = |name: &str| document[name].as_str().map(str::to_owned);
        Some(Self {
            app_id: text("appId")?,
            installation_id: text("installationId")?,
            generation: document["generation"].as_u64()?,
            runtime_profile: text("runtimeProfile")?,
            versions: Versions::from_document(&document["versions"])?,
            app_socket: text("appSocket")?.into(),
            core_socket: text("coreSocket")?.into(),
            app_credential: Secret::new(text("appCredential")?),
            core_credential: Secret::new(text("coreCredential")?),
        })
    }

    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    pub fn installation_id(&self) -> &str {
        &self.installation_id
    }

    /// The positive installation generation this process serves.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn runtime_profile(&self) -> &str {
        &self.runtime_profile
    }

    pub fn versions(&self) -> &Versions {
        &self.versions
    }

    /// Where the app serves its operations, providers and readiness.
    pub fn app_socket(&self) -> &Path {
        &self.app_socket
    }

    /// Where the app calls the platform API.
    pub fn core_socket(&self) -> &Path {
        &self.core_socket
    }

    #[cfg(unix)]
    pub(crate) fn app_credential(&self) -> &str {
        self.app_credential.expose()
    }

    #[cfg(unix)]
    pub(crate) fn core_credential(&self) -> &str {
        self.core_credential.expose()
    }
}

/// Why the bootstrap cannot be used. The messages never contain the descriptor.
#[derive(Debug)]
#[non_exhaustive]
pub enum BootstrapError {
    /// The process has no bootstrap source.
    Missing,
    /// The bootstrap source cannot be read.
    Read(io::Error),
    /// The descriptor exceeds 4 KiB.
    TooLarge,
    /// The descriptor is not JSON the contract accepts.
    Invalid,
    /// The descriptor belongs to another app, runtime profile or protocol version.
    Mismatch,
    /// The bundled contract cannot be compiled.
    Contracts(ContractError),
}

impl fmt::Display for BootstrapError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Missing => "Missing bootstrap",
            Self::Read(_) => "The bootstrap cannot be read",
            Self::TooLarge => "The bootstrap exceeds its size limit",
            Self::Invalid => "Invalid bootstrap",
            Self::Mismatch => "The bootstrap belongs to another app, runtime or protocol version",
            Self::Contracts(_) => "The app contract cannot be compiled",
        })
    }
}

impl Error for BootstrapError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Read(error) => Some(error),
            Self::Contracts(error) => Some(error),
            _ => None,
        }
    }
}
