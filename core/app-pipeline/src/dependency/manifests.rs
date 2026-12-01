use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use rentnerproxy_artifacts::read_file;
use toml::{Table, Value};

use super::invalid;

const MANIFEST: &str = "Cargo.toml";
const MANIFEST_LIMIT: u64 = 1024 * 1024;
const WORKSPACE_MANIFEST_BYTES_LIMIT: usize = 64 * 1024 * 1024;
const WORKSPACE_ENTRIES_LIMIT: usize = 10_000;
const DEPENDENCIES: [&str; 5] = [
    "dependencies",
    "dev-dependencies",
    "dev_dependencies",
    "build-dependencies",
    "build_dependencies",
];

pub(super) fn validate_if_present(root: &Path) -> io::Result<()> {
    match root.symlink_metadata() {
        Ok(metadata) => require_directory(&metadata)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    }
    validate_manifests(root, false)
}

fn require_directory(metadata: &fs::Metadata) -> io::Result<()> {
    if !metadata.file_type().is_dir() {
        return Err(invalid("Candidate Cargo workspace must be a directory"));
    }
    Ok(())
}

pub(super) fn validate(root: &Path) -> io::Result<()> {
    require_directory(&root.symlink_metadata()?)?;
    validate_manifests(root, true)
}

fn validate_manifests(root: &Path, required: bool) -> io::Result<()> {
    let manifests = find_manifests(root)?;
    if !required && manifests.is_empty() {
        return Ok(());
    }
    if !manifests.contains(Path::new(MANIFEST)) {
        return Err(invalid("Candidate Cargo workspace requires Cargo.toml"));
    }
    let mut total_bytes = 0;
    for path in &manifests {
        let error = |reason| {
            invalid(&format!(
                "Invalid candidate Cargo manifest {path:?}: {reason}"
            ))
        };
        let bytes = read_file(&root.join(path), MANIFEST_LIMIT)
            .map_err(|_| error("could not read a regular manifest within its byte limit"))?;
        total_bytes += bytes.len();
        if total_bytes > WORKSPACE_MANIFEST_BYTES_LIMIT {
            return Err(invalid(
                "Candidate Cargo manifests exceed their total byte limit",
            ));
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| error("expected UTF-8"))?;
        let manifest = text.parse::<Table>().map_err(|_| error("expected TOML"))?;
        let directory = path.parent().expect("manifest path has a parent");
        validate_manifest(&manifest, directory, &manifests).map_err(error)?;
    }
    Ok(())
}

fn find_manifests(root: &Path) -> io::Result<BTreeSet<PathBuf>> {
    let mut manifests = BTreeSet::new();
    let mut directories = vec![PathBuf::new()];
    let mut entries = 0;
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(root.join(&directory))? {
            let entry = entry?;
            entries += 1;
            if entries > WORKSPACE_ENTRIES_LIMIT {
                return Err(invalid("Candidate Cargo workspace has too many entries"));
            }
            let kind = entry.file_type()?;
            if !kind.is_file() && !kind.is_dir() {
                return Err(invalid(
                    "Candidate Cargo workspace requires regular files and directories",
                ));
            }
            let name = entry.file_name();
            if name == MANIFEST {
                if !kind.is_file() {
                    return Err(invalid("Candidate Cargo manifest must be a regular file"));
                }
                manifests.insert(directory.join(name));
            } else if kind.is_dir() {
                directories.push(directory.join(name));
            }
        }
    }
    Ok(manifests)
}

type PolicyResult = Result<(), &'static str>;

fn table<'a>(input: &'a Table, key: &str) -> Result<Option<&'a Table>, &'static str> {
    input
        .get(key)
        .map(|value| value.as_table().ok_or("expected a Cargo table"))
        .transpose()
}

fn validate_manifest(
    manifest: &Table,
    directory: &Path,
    manifests: &BTreeSet<PathBuf>,
) -> PolicyResult {
    if manifest.contains_key("patch") || manifest.contains_key("replace") {
        return Err("dependency overrides are not supported");
    }
    for name in DEPENDENCIES {
        dependencies(manifest, name, directory, manifests)?;
    }
    if let Some(targets) = table(manifest, "target")? {
        for target in targets.values() {
            let target = target.as_table().ok_or("expected a Cargo target table")?;
            for name in DEPENDENCIES {
                dependencies(target, name, directory, manifests)?;
            }
        }
    }
    if let Some(workspace) = table(manifest, "workspace")? {
        dependencies(workspace, "dependencies", directory, manifests)?;
        for name in ["members", "default-members", "exclude"] {
            if let Some(patterns) = workspace.get(name) {
                for pattern in patterns
                    .as_array()
                    .ok_or("expected a Cargo workspace path list")?
                {
                    if pattern.as_str().is_some_and(|pattern| {
                        pattern.contains(['*', '?', '['])
                            && pattern.split('/').any(|part| {
                                part == ".."
                                    // A literal dot prefix can include special directories.
                                    || part.split_once(['*', '?', '[']).is_some_and(
                                        |(prefix, _)| matches!(prefix, "." | "..")
                                    )
                            })
                    }) {
                        return Err("workspace globs require unambiguous directory components");
                    }
                    workspace_path(directory, pattern)?;
                }
            }
        }
    }
    for name in ["package", "project"] {
        if let Some(workspace) = table(manifest, name)?.and_then(|package| package.get("workspace"))
        {
            require_manifest(directory, workspace, manifests)?;
        }
    }
    Ok(())
}

fn dependencies(
    table_owner: &Table,
    group: &str,
    directory: &Path,
    manifests: &BTreeSet<PathBuf>,
) -> PolicyResult {
    for entry in table(table_owner, group)?
        .into_iter()
        .flat_map(Table::values)
    {
        if entry.is_str() {
            continue;
        }
        let fields = entry
            .as_table()
            .ok_or("expected a Cargo dependency specification")?;
        if fields.iter().any(|(key, value)| {
            if key == "registry" {
                return value.as_str() != Some("crates-io");
            }
            !matches!(
                key.as_str(),
                "version"
                    | "path"
                    | "workspace"
                    | "package"
                    | "features"
                    | "optional"
                    | "default-features"
                    | "default_features"
                    | "public"
                    | "artifact"
                    | "lib"
                    | "target"
            )
        }) {
            return Err("dependencies must use crates.io or an in-workspace path");
        }
        if let Some(path) = fields.get("path") {
            require_manifest(directory, path, manifests)?;
        }
    }
    Ok(())
}

fn require_manifest(
    directory: &Path,
    value: &Value,
    manifests: &BTreeSet<PathBuf>,
) -> PolicyResult {
    if !manifests.contains(&workspace_path(directory, value)?.join(MANIFEST)) {
        return Err("local path requires a Cargo.toml inside the workspace");
    }
    Ok(())
}

fn workspace_path(directory: &Path, value: &Value) -> Result<PathBuf, &'static str> {
    let invalid_path = "Cargo paths must stay inside the workspace";
    let value = value
        .as_str()
        .filter(|value| {
            !value.is_empty() && !value.starts_with('/') && !value.contains(['\\', ':', '\0'])
        })
        .ok_or(invalid_path)?;
    let mut result = directory.to_owned();
    for component in value.split('/') {
        match component {
            "" | "." => {}
            ".." if result.pop() => {}
            ".." => return Err(invalid_path),
            component => result.push(component),
        }
    }
    Ok(result)
}
