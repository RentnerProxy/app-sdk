//! Admission of a Rust backend's `core/Cargo.lock` before the networked crate fetch.

use std::{io, path::Path, sync::LazyLock};

use regex::Regex;
use rentnerproxy_artifacts::{digest, read_file};
use serde::Deserialize;

use super::invalid;

/// Location of the lock in the submitted tree and in the staged dependency inputs.
pub(crate) const LOCK_PATH: &str = "core/Cargo.lock";
pub(crate) const LOCK_LIMIT: u64 = 4 * 1024 * 1024;
const PACKAGE_LIMIT: usize = 4096;
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

// crates.io caps names at 64 characters; Cargo itself allows longer workspace and Git packages.
const CRATES_IO_NAME_LIMIT: usize = 64;
const NAME_LIMIT: usize = 256;
static CRATE_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_-]*$").unwrap());
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$")
        .unwrap()
});
// Cargo records a `rev` pin as `?rev=<rev>#<resolved commit>`; both must be the full commit.
static PINNED_GIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^git\+https://github\.com/RentnerProxy/[A-Za-z0-9_-][A-Za-z0-9_.-]{0,99}\?rev=([0-9a-f]{40})#([0-9a-f]{40})$")
        .unwrap()
});
static CHECKSUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{64}$").unwrap());

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    version: u8,
    #[serde(default)]
    package: Vec<Package>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}

/// An admitted lock and whether Cargo has to fetch any crate for it.
pub(crate) struct CargoLock {
    pub(crate) sha256: String,
    pub(crate) has_dependencies: bool,
}

fn pinned_git(source: &str) -> bool {
    PINNED_GIT
        .captures(source)
        .is_some_and(|pin| pin[1] == pin[2])
}

fn admit(bytes: &[u8]) -> io::Result<bool> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid("Invalid candidate Cargo.lock"))?;
    let lock: Lock = toml::from_str(text).map_err(|_| invalid("Invalid candidate Cargo.lock"))?;
    if !matches!(lock.version, 3 | 4) {
        return Err(invalid("Unsupported candidate Cargo.lock version"));
    }
    if lock.package.len() > PACKAGE_LIMIT {
        return Err(invalid("Candidate Cargo.lock has too many packages"));
    }
    let mut workspace = false;
    let mut external = false;
    for package in &lock.package {
        let name_limit = if package.source.as_deref() == Some(CRATES_IO) {
            CRATES_IO_NAME_LIMIT
        } else {
            NAME_LIMIT
        };
        if package.name.len() > name_limit
            || !CRATE_NAME.is_match(&package.name)
            || !VERSION.is_match(&package.version)
            || package.dependencies.len() > PACKAGE_LIMIT
            || package
                .dependencies
                .iter()
                .any(|dependency| dependency.is_empty() || dependency.len() > 512)
        {
            return Err(invalid("Invalid candidate Cargo.lock entry"));
        }
        let checksum = package.checksum.as_deref();
        match package.source.as_deref() {
            // Workspace and path packages live in the submitted tree.
            None if checksum.is_none() => workspace = true,
            Some(CRATES_IO) if checksum.is_some_and(|checksum| CHECKSUM.is_match(checksum)) => {
                external = true;
            }
            Some(CRATES_IO) => {
                return Err(invalid(
                    "Candidate crates.io packages require a SHA-256 checksum",
                ));
            }
            Some(source) if pinned_git(source) && checksum.is_none() => external = true,
            None => return Err(invalid("Invalid candidate Cargo.lock entry")),
            Some(source) if pinned_git(source) => {
                return Err(invalid("Invalid candidate Cargo.lock entry"));
            }
            Some(_) => {
                return Err(invalid(
                    "Candidate crates must come from crates.io or a pinned RentnerProxy Git commit",
                ));
            }
        }
    }
    if !workspace {
        return Err(invalid("Candidate Cargo.lock has no workspace package"));
    }
    Ok(external)
}

/// Admit `core/Cargo.lock` below `directory`, or return `None` when the candidate has none.
pub(crate) fn read(directory: &Path) -> io::Result<Option<CargoLock>> {
    let bytes = match read_file(&directory.join(LOCK_PATH), LOCK_LIMIT) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(Some(CargoLock {
        has_dependencies: admit(&bytes)?,
        sha256: digest(&bytes),
    }))
}
