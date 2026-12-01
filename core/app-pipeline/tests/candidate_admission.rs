use std::fs;

use rentnerproxy_app_pipeline::{dependency, sbom, source};
use serde_json::{Value, json};

#[test]
fn source_checks_exact_tree_budget_and_committed_file_types() {
    let root = "a".repeat(40);
    let blob = "b".repeat(40);
    let input = json!({
        "expectedTree": root,
        "tree": {
            "sha": root,
            "truncated": false,
            "tree": [
                { "type": "tree", "mode": "040000", "sha": "c".repeat(40) },
                { "type": "blob", "mode": "100644", "sha": blob, "size": 1 },
                { "type": "blob", "mode": "100755", "sha": blob, "size": 1 },
            ],
        },
    });
    assert_eq!(
        source::execute("tree", input.clone()).unwrap(),
        json!([blob])
    );
    let mut oversized = input.clone();
    oversized["tree"]["tree"][1]["size"] = json!(64 * 1024 * 1024);
    assert!(
        source::execute("tree", oversized)
            .unwrap_err()
            .to_string()
            .contains("byte budget")
    );
    for mode in ["100664", "040000", "120000"] {
        let mut invalid_mode = input.clone();
        invalid_mode["tree"]["tree"][1]["mode"] = json!(mode);
        assert!(
            source::execute("tree", invalid_mode)
                .unwrap_err()
                .to_string()
                .contains("entry mode")
        );
    }
    let mut truncated = input;
    truncated["tree"]["truncated"] = json!(true);
    assert!(source::execute("tree", truncated).is_err());

    let directory =
        json!({ "entry": format!("040000 tree {root}\tapps/app\0"), "path": "apps/app" });
    assert_eq!(source::execute("directory", directory).unwrap(), root);
    let executable =
        json!({ "entry": format!("100755 blob {blob}\tpackage.json\n"), "name": "package.json" });
    assert_eq!(
        source::execute("staged-file", executable).unwrap(),
        json!({"present": true, "limit": 1_048_576})
    );
    let symlink = json!({ "entry": format!("120000 blob {blob}\tbun.lock\n"), "name": "bun.lock" });
    assert!(source::execute("staged-file", symlink).is_err());
}

#[test]
fn rejects_incomplete_tree_receipts_and_mismatched_git_paths() {
    let root = "a".repeat(40);
    let blob = "b".repeat(40);
    let missing_size = json!({"type": "blob", "mode": "100644", "sha": blob});
    let receipt = json!({"sha": root, "truncated": false, "tree": [missing_size]});
    assert!(
        source::execute("tree", json!({"expectedTree": blob, "tree": receipt}))
            .unwrap_err()
            .to_string()
            .contains("identity changed")
    );
    assert!(
        source::execute("tree", json!({"expectedTree": root, "tree": receipt}))
            .unwrap_err()
            .to_string()
            .contains("blob size")
    );
    let invalid_entry =
        json!({"type": "blob", "mode": "100644", "sha": blob.to_uppercase(), "size": 1});
    let receipt = json!({"sha": root, "truncated": false, "tree": [invalid_entry]});
    assert!(
        source::execute("tree", json!({"expectedTree": root, "tree": receipt}))
            .unwrap_err()
            .to_string()
            .contains("GitHub tree entry")
    );

    let outside = format!("040000 tree {root}\tapps/../outside\0");
    assert!(
        source::execute(
            "directory",
            json!({"entry": outside, "path": "apps/../outside"})
        )
        .is_err()
    );
    let wrong_file = format!("100644 blob {blob}\tprivate.json\n");
    assert!(
        source::execute(
            "staged-file",
            json!({"entry": wrong_file, "name": "package.json"})
        )
        .is_err()
    );
    let lock_absent =
        source::execute("staged-file", json!({"entry": "", "name": "bun.lock"})).unwrap();
    assert_eq!(
        lock_absent,
        json!({"present": false, "limit": 8 * 1024 * 1024})
    );
    assert!(source::execute("staged-file", json!({"entry": "", "name": "package.json"})).is_err());
}

#[test]
fn admits_only_sanitized_script_free_npm_dependency_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let package = br#"{"name":"example","scripts":{"build":"bun build.ts","postinstall":"ignored"},"devDependencies":{"@scope/library":"^1.0.0"},"trustedDependencies":["@scope/library"]}"#;
    let lock = br#"{
        // Frozen Bun-generated text lock
        "lockfileVersion": 3,
        "workspaces": { "": { "devDependencies": { "@scope/library": "^1.0.0", }, }, },
        "packages": {
            "@scope/library": ["@scope/library@1.2.3", "https://registry.npmjs.org/@scope/library/-/library-1.2.3.tgz", { /* no scripts */ "bin": "cli.js", "trusted": true, }, "sha512-ABC+/=",],
        },
    }"#;
    fs::write(path.join("package.json"), package).unwrap();
    fs::write(path.join("bun.lock"), lock).unwrap();
    let output = path.join("out");
    let input = json!({"directory": path, "outputDirectory": output});
    let result = dependency::execute("admit", input.clone()).unwrap();
    assert_eq!(result["hasDependencies"], true);
    assert_eq!(
        result["packageSha256"],
        rentnerproxy_artifacts::digest(package)
    );
    assert_eq!(result["lockSha256"], rentnerproxy_artifacts::digest(lock));
    let admitted: Value =
        serde_json::from_slice(&fs::read(output.join("package.json")).unwrap()).unwrap();
    assert_eq!(
        admitted,
        json!({"name": "example", "devDependencies": { "@scope/library": "^1.0.0" }})
    );
    let admitted: Value =
        serde_json::from_slice(&fs::read(output.join("bun.lock")).unwrap()).unwrap();
    assert_eq!(
        admitted["packages"]["@scope/library"][2],
        json!({"bin": "cli.js"})
    );

    let malicious = std::str::from_utf8(lock)
        .unwrap()
        .replace("registry.npmjs.org", "registry.example.invalid");
    fs::write(path.join("bun.lock"), malicious).unwrap();
    let mut rejected = input;
    let unused = path.join("rejected");
    rejected["outputDirectory"] = json!(unused);
    assert!(
        dependency::execute("admit", rejected.clone())
            .unwrap_err()
            .to_string()
            .contains("public npm registry")
    );
    assert!(!unused.exists());
    let duplicate = std::str::from_utf8(lock).unwrap().replacen(
        "\"lockfileVersion\": 3,",
        "\"lockfileVersion\": 3, \"lockfileVersion\": 3,",
        1,
    );
    fs::write(path.join("bun.lock"), duplicate).unwrap();
    assert_eq!(
        dependency::execute("admit", rejected)
            .unwrap_err()
            .to_string(),
        "Duplicate JSON member",
    );
    assert!(!unused.exists());
}

#[test]
fn staged_dependency_failures_leave_output_uncreated() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let output = root.join("out");
    let input = json!({"directory": root, "outputDirectory": output});
    let package = root.join("package.json");
    let lock = root.join("bun.lock");
    fs::write(&package, br#"{"scripts":{"build":"bun run build.ts"}}"#).unwrap();
    let no_dependencies = dependency::execute("admit", input.clone()).unwrap();
    assert_eq!(no_dependencies["hasDependencies"], false);
    assert!(no_dependencies.get("lockSha256").is_none());
    assert!(!output.exists());

    fs::write(&lock, b"").unwrap();
    let optional = dependency::execute("admit", input.clone()).unwrap();
    assert_eq!(optional["lockSha256"], rentnerproxy_artifacts::digest(&[]));
    fs::remove_file(&lock).unwrap();
    fs::write(
        &package,
        br#"{"scripts":{"build":"bun run build.ts"},"dependencies":{"library":"^1.2.0"}}"#,
    )
    .unwrap();
    assert!(
        dependency::execute("admit", input.clone())
            .unwrap_err()
            .to_string()
            .contains("frozen bun.lock")
    );
    assert!(!output.exists());

    for (invalid_lock, reason) in [
        (
            r#"{"lockfileVersion":1,"workspaces":{"":{}},"packages":{}}"#,
            "lockfile version",
        ),
        (
            r#"{"lockfileVersion":2,"workspaces":{"":{},"local":{}},"packages":{}}"#,
            "single root workspace",
        ),
        (
            r#"{"lockfileVersion":2,"configVersion":4,"workspaces":{"":{}},"packages":{}}"#,
            "lockfile configuration",
        ),
        (
            r#"{"lockfileVersion":2,"workspaces":{"":{}},"packages":{"library":["library@1.2.0","",{},"none"]}}"#,
            "lock entry",
        ),
        (
            r#"{"lockfileVersion":2,"workspaces":{"":{}},"packages":{"library":["library@1.2.0","",{}]}}"#,
            "lock entry",
        ),
        (
            r#"{"lockfileVersion":2, /* not closed"#,
            "Unterminated Bun lock comment",
        ),
    ] {
        fs::write(&lock, invalid_lock).unwrap();
        assert!(
            dependency::execute("admit", input.clone())
                .unwrap_err()
                .to_string()
                .contains(reason)
        );
        assert!(!output.exists());
    }
    let valid_lock = br#"{"lockfileVersion":2.0,"configVersion":1.0,"workspaces":{"":{}},"packages":{"library":["library@1.2.0","",{"os":["linux"],"cpu":"x64","libc":"glibc","bundled":false,"optionalPeers":["peer"],"bin":{"library":"bin.js"}},"sha256-abc"]}}"#;
    fs::write(&lock, valid_lock).unwrap();
    dependency::execute("admit", input).unwrap();
    let stored: Value =
        serde_json::from_slice(&fs::read(output.join("bun.lock")).unwrap()).unwrap();
    assert_eq!(stored["lockfileVersion"], 2);
    assert_eq!(stored["configVersion"], 1);
    assert_eq!(
        stored["packages"]["library"][2]["optionalPeers"],
        json!(["peer"])
    );
}

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

fn cargo_lock(packages: &str) -> String {
    format!(
        "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.0.0\"\n{packages}"
    )
}

fn locked_package(name: &str, source: &str, checksum: Option<&str>) -> String {
    let checksum = checksum.map_or_else(String::new, |sum| format!("checksum = \"{sum}\"\n"));
    format!(
        "\n[[package]]\nname = \"{name}\"\nversion = \"1.0.0\"\nsource = \"{source}\"\n{checksum}"
    )
}

fn rust_candidate(lock: &str) -> (tempfile::TempDir, Value) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("package.json"),
        br#"{"scripts":{"build":"bun run build.ts"}}"#,
    )
    .unwrap();
    fs::create_dir(path.join("core")).unwrap();
    fs::write(path.join("core/Cargo.lock"), lock).unwrap();
    let input = json!({"directory": path, "outputDirectory": path.join("out")});
    (directory, input)
}

#[test]
fn admits_crates_io_and_workspace_paths_in_cargo_manifests() {
    let (directory, input) = rust_candidate(&cargo_lock(""));
    let workspace = directory.path().join("core");
    for member in ["crates/app", "crates/shared", ".groups/tools"] {
        fs::create_dir_all(workspace.join(member)).unwrap();
    }
    fs::write(
        workspace.join("Cargo.toml"),
        r#"
[workspace]
members = ["crates/*", ".groups/*"]
resolver = "3"

[workspace.dependencies]
shared = { path = "crates/shared" }
serde = { registry = "crates-io", version = "1", features = ["derive"] }
"#,
    )
    .unwrap();
    fs::write(
        workspace.join("crates/app/Cargo.toml"),
        r#"
[package]
name = "app"
version = "0.0.0"
workspace = "../.."

[dependencies]
serde.workspace = true
shared = { path = "../shared" }

[target.'cfg(unix)'.dev-dependencies]
smallvec = "1"
"#,
    )
    .unwrap();
    fs::write(
        workspace.join("crates/shared/Cargo.toml"),
        "[package]\nname = \"shared\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    fs::write(
        workspace.join(".groups/tools/Cargo.toml"),
        "[package]\nname = \"tools\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();

    dependency::execute("admit", input).unwrap();
    dependency::execute("validate-cargo-manifests", json!({"directory": workspace})).unwrap();
}

#[test]
fn workspace_globs_require_unambiguous_directory_components() {
    let (directory, _) = rust_candidate(&cargo_lock(""));
    let workspace = directory.path().join("core");
    for field in ["members", "default-members", "exclude"] {
        fs::write(
            workspace.join("Cargo.toml"),
            format!("[workspace]\n{field} = [\".*\"]\n"),
        )
        .unwrap();
        let error =
            dependency::execute("validate-cargo-manifests", json!({"directory": workspace}))
                .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("unambiguous directory components")
        );
    }
}

#[test]
fn nested_manifests_require_a_workspace_root_but_lock_only_staging_is_valid() {
    let (directory, input) = rust_candidate(&cargo_lock(""));
    dependency::execute("admit", input.clone()).unwrap();

    let member = directory.path().join("core/member");
    fs::create_dir(&member).unwrap();
    fs::write(
        member.join("Cargo.toml"),
        "[package]\nname = \"member\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    let error = dependency::execute("admit", input).unwrap_err();
    assert!(error.to_string().contains("workspace requires Cargo.toml"));
}

#[test]
fn rejects_disallowed_sources_in_nested_and_root_cargo_manifests() {
    let (directory, input) = rust_candidate(&cargo_lock(""));
    let workspace = directory.path().join("core");
    let member = workspace.join("member");
    fs::create_dir(&member).unwrap();
    fs::write(
        workspace.join("Cargo.toml"),
        "[workspace]\nmembers = [\"member\"]\n",
    )
    .unwrap();

    for (table, declaration, reason) in [
        (
            "build-dependencies",
            r#"serde = { registry = "mirror", version = "1" }"#,
            "must use crates.io",
        ),
        (
            "dependencies",
            r#"serde = { registry = "Crates-io", version = "1" }"#,
            "must use crates.io",
        ),
        (
            "dependencies",
            r#"serde = { registry-index = "https://example.invalid", registry = "crates-io", version = "1" }"#,
            "must use crates.io",
        ),
        (
            "target.'cfg(unix)'.dev_dependencies",
            r#"serde = { git = "https://example.invalid/serde" }"#,
            "must use crates.io",
        ),
        (
            "dependencies",
            r#"shared = { path = "../../shared" }"#,
            "must stay inside",
        ),
        (
            "dependencies",
            r#"shared = { path = "../shared" }"#,
            "requires a Cargo.toml",
        ),
        (
            "patch.crates-io",
            r#"serde = { version = "1" }"#,
            "overrides",
        ),
        (
            "replace",
            r#""serde:1.0.0" = { version = "1" }"#,
            "overrides",
        ),
    ] {
        fs::write(
            member.join("Cargo.toml"),
            format!(
                "[package]\nname = \"member\"\nversion = \"1.0.0\"\n[{table}]\n{declaration}\n"
            ),
        )
        .unwrap();
        let error = dependency::execute("admit", input.clone())
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("member") && error.contains(reason),
            "{error}"
        );
    }

    fs::write(
        workspace.join("Cargo.toml"),
        "[workspace.dependencies]\nserde = { version = \"1\", registry = \"mirror\" }\n",
    )
    .unwrap();
    let error = dependency::execute("admit", input).unwrap_err().to_string();
    assert!(
        error.contains("\"Cargo.toml\"") && error.contains("must use crates.io"),
        "{error}"
    );
}

#[test]
fn admits_cargo_locks_from_crates_io_and_the_workspace() {
    let checksum = "d".repeat(64);
    let lock = cargo_lock(&format!(
        "dependencies = [\"serde\"]\n{}",
        locked_package("serde", CRATES_IO, Some(&checksum)),
    ));
    let (directory, input) = rust_candidate(&lock);
    let result = dependency::execute("admit", input.clone()).unwrap();
    assert_eq!(
        result["cargoLockSha256"],
        rentnerproxy_artifacts::digest(lock.as_bytes())
    );
    assert_eq!(result["hasCargoDependencies"], true);
    assert_eq!(result["hasDependencies"], false);
    assert!(!directory.path().join("out").exists());

    // Only crates.io limits names to 64 characters.
    let workspace_only = cargo_lock(&format!(
        "\n[[package]]\nname = \"{}\"\nversion = \"0.1.0\"\n",
        "a".repeat(200)
    ));
    fs::write(directory.path().join("core/Cargo.lock"), workspace_only).unwrap();
    let result = dependency::execute("admit", input.clone()).unwrap();
    assert_eq!(result["hasCargoDependencies"], false);

    fs::remove_dir_all(directory.path().join("core")).unwrap();
    let result = dependency::execute("admit", input).unwrap();
    assert!(result.get("cargoLockSha256").is_none());
    assert!(result.get("hasCargoDependencies").is_none());
}

#[test]
fn rejects_non_crates_io_sources_and_unchecked_crates_io_entries() {
    let commit = "c".repeat(40);
    let checksum = "d".repeat(64);
    let pinned = format!("git+https://github.com/RentnerProxy/app-sdk?rev={commit}#{commit}");
    let foreign = "must come from crates.io";
    let entry = "Cargo.lock entry";
    for (packages, reason) in [
        (locked_package("sdk", &pinned, None), foreign),
        (
            locked_package(
                "sdk",
                "sparse+https://index.example.invalid/",
                Some(&checksum),
            ),
            foreign,
        ),
        (locked_package("serde", CRATES_IO, None), "SHA-256 checksum"),
        (
            locked_package("serde", CRATES_IO, Some(&checksum.to_uppercase())),
            "SHA-256 checksum",
        ),
        (format!("checksum = \"{checksum}\"\n"), entry),
        (
            locked_package("../escape", CRATES_IO, Some(&checksum)),
            entry,
        ),
        (
            locked_package(&"a".repeat(65), CRATES_IO, Some(&checksum)),
            entry,
        ),
        (
            format!(
                "\n[[package]]\nname = \"{}\"\nversion = \"1.0.0\"\n",
                "a".repeat(257)
            ),
            entry,
        ),
        (
            "\n[[package]]\nname = \"crate\"\nversion = \"latest\"\n".to_owned(),
            entry,
        ),
        (
            "\n[[patch.unused]]\nname = \"crate\"\nversion = \"1.0.0\"\n".to_owned(),
            "Invalid candidate Cargo.lock",
        ),
        ("version = 4\n".to_owned(), "Invalid candidate Cargo.lock"),
    ] {
        let (directory, input) = rust_candidate(&cargo_lock(&packages));
        let error = dependency::execute("admit", input).unwrap_err().to_string();
        assert!(error.contains(reason), "{reason}: {error}");
        assert!(!directory.path().join("out").exists());
    }

    let package = "[[package]]\nname = \"app\"\nversion = \"0.0.0\"\n";
    for (lock, reason) in [
        ("version = 3\n".to_owned(), "no workspace package"),
        (format!("version = 2\n\n{package}"), "Cargo.lock version"),
        (package.to_owned(), "Invalid candidate Cargo.lock"),
        (
            format!("{}\n[metadata]\n", cargo_lock("")),
            "Invalid candidate Cargo.lock",
        ),
        (
            format!("version = 4\n{}", package.repeat(4097)),
            "too many packages",
        ),
    ] {
        let (_directory, input) = rust_candidate(&lock);
        let error = dependency::execute("admit", input).unwrap_err().to_string();
        assert!(error.contains(reason), "{reason}: {error}");
    }
}

#[test]
fn source_stages_an_optional_regular_cargo_lock() {
    let blob = "b".repeat(40);
    let limit = 4 * 1024 * 1024;
    let entry = format!("100644 blob {blob}\tcore/Cargo.lock\n");
    assert_eq!(
        source::execute(
            "staged-file",
            json!({"entry": entry, "name": "core/Cargo.lock"})
        )
        .unwrap(),
        json!({"present": true, "limit": limit})
    );
    assert_eq!(
        source::execute(
            "staged-file",
            json!({"entry": "", "name": "core/Cargo.lock"})
        )
        .unwrap(),
        json!({"present": false, "limit": limit})
    );
    for entry in [
        format!("120000 blob {blob}\tcore/Cargo.lock\n"),
        format!("100644 blob {blob}\tother/Cargo.lock\n"),
    ] {
        assert!(
            source::execute(
                "staged-file",
                json!({"entry": entry, "name": "core/Cargo.lock"})
            )
            .is_err()
        );
    }
    assert!(source::execute("staged-file", json!({"entry": "", "name": "Cargo.lock"})).is_err());
}

#[test]
fn rust_candidates_with_crates_require_a_dependency_inventory() {
    let checksum = "d".repeat(64);
    let lock = cargo_lock(&locked_package("serde", CRATES_IO, Some(&checksum)));
    let (directory, _) = rust_candidate(&lock);
    let path = directory.path().join("sbom.json");
    let empty = br#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"components":[]}"#;
    fs::write(&path, empty).unwrap();
    let input = json!({
        "path": path,
        "manifest": { "id": "publisher.app", "version": "1.2.3", "display": { "license": "MIT" } },
        "dependenciesDirectory": directory.path(),
    });
    assert!(
        sbom::execute("normalize-file", input.clone())
            .unwrap_err()
            .to_string()
            .contains("inventory is empty")
    );
    fs::write(
        directory.path().join("core/Cargo.lock"),
        cargo_lock("\n[[package]]\nname = \"app-core\"\nversion = \"0.1.0\"\n"),
    )
    .unwrap();
    sbom::execute("normalize-file", input).unwrap();
}

#[test]
fn scanner_normalization_preserves_bom_references_and_exact_member_order() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sbom.json");
    fs::write(
        directory.path().join("package.json"),
        br#"{"devDependencies":{"locked":"^1"}}"#,
    )
    .unwrap();
    let scanner = br#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"metadata":{"component":{"type":"application","name":"/tmp/app","bom-ref":"root"},"timestamp":"now"},"components":[{"type":"library","name":"locked","bom-ref":"locked"}],"dependencies":[{"ref":"root","dependsOn":["locked"]}]}"#;
    fs::write(&path, scanner).unwrap();
    let input = json!({
        "path": path,
        "manifest": { "id": "publisher.app", "version": "1.2.3", "display": { "license": "MIT" } },
        "dependenciesDirectory": directory.path(),
    });
    sbom::execute("normalize-file", input.clone()).unwrap();
    let expected = concat!(
        r#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"components":[{"type":"library","name":"locked","bom-ref":"locked"}],"dependencies":[{"ref":"root","dependsOn":["locked"]}],"metadata":{"component":{"type":"application","name":"publisher.app","bom-ref":"root","version":"1.2.3","licenses":[{"license":{"name":"MIT"}}]},"timestamp":"now"}}"#,
        "\n"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);

    let empty = br#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"components":[]}"#;
    fs::write(&path, empty).unwrap();
    assert!(
        sbom::execute("normalize-file", input)
            .unwrap_err()
            .to_string()
            .contains("inventory is empty")
    );
    assert_eq!(fs::read(path).unwrap(), empty);
}

#[test]
fn sbom_counts_nested_components_and_rejects_ambiguous_scanner_output() {
    let normalize = |input: Value| {
        sbom::execute(
            "normalize",
            json!({
                "input": input,
                "manifest": {"id": "publisher.app", "version": "1.2.3", "display": {"license": "MIT"}},
                "hasDependencies": false,
            }),
        )
    };
    let root_only = json!({"bomFormat": "CycloneDX", "specVersion": "1.6", "version": 1});
    let normalized = normalize(root_only.clone()).unwrap();
    assert_eq!(normalized["components"], json!([]));
    assert_eq!(normalized["metadata"]["component"]["type"], "application");

    let mut invalid = root_only.clone();
    invalid["services"] = json!("not an inventory");
    assert!(
        normalize(invalid)
            .unwrap_err()
            .to_string()
            .contains("SBOM list")
    );
    let mut invalid = root_only.clone();
    invalid["components"] = json!([{"type": "library", "name": ""}]);
    assert!(
        normalize(invalid)
            .unwrap_err()
            .to_string()
            .contains("SBOM component")
    );
    let mut invalid = root_only;
    let leaf = json!({"type": "library", "name": "child"});
    invalid["components"] =
        json!([{"type": "library", "name": "parent", "components": vec![leaf; 16_383]}]);
    assert!(
        normalize(invalid)
            .unwrap_err()
            .to_string()
            .contains("too many components")
    );

    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("package.json"), b"{}").unwrap();
    let path = directory.path().join("sbom.json");
    let duplicate = b"{\"bomFormat\":\"CycloneDX\",\"bomFormat\":\"CycloneDX\",\"version\":1,\"specVersion\":\"1.6\"}";
    fs::write(&path, duplicate).unwrap();
    let result = sbom::execute(
        "normalize-file",
        json!({
            "path": path,
            "manifest": {"id": "publisher.app", "version": "1.2.3", "display": {"license": "MIT"}},
            "dependenciesDirectory": directory.path(),
        }),
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("Duplicate JSON member")
    );
    assert_eq!(fs::read(&path).unwrap(), duplicate);
}

#[test]
fn scanner_preserves_javascript_member_order_for_extension_objects() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sbom.json");
    fs::write(directory.path().join("package.json"), b"{}").unwrap();
    let source = concat!(
        "\u{feff}",
        r#"{"specVersion":"1.6","extra":{"10":null,"2":false,"01":"first","+1":"second","4294967295":"third","0":-4,"4294967294":4.25,"value":"\u00fc","numbers":[1e-6,-1e-6,1e-7,1e21,1000000000000000101,-1000000000000000101,333333333.33333329,1.0000000000000007]},"version":1.0,"bomFormat":"CycloneDX"}"#,
    );
    fs::write(&path, source).unwrap();
    sbom::execute(
        "normalize-file",
        json!({
            "path": path,
            "manifest": {"id": "publisher.app", "version": "1.2.3", "display": {"license": "MIT"}},
            "dependenciesDirectory": directory.path(),
        }),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        concat!(
            r#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"extra":{"0":-4,"2":false,"10":null,"4294967294":4.25,"01":"first","+1":"second","4294967295":"third","value":"ü","numbers":[0.000001,-0.000001,1e-7,1e+21,1000000000000000100,-1000000000000000100,333333333.3333333,1.0000000000000007]},"components":[],"metadata":{"component":{"type":"application","name":"publisher.app","version":"1.2.3","licenses":[{"license":{"name":"MIT"}}]}}}"#,
            "\n",
        )
    );
}
