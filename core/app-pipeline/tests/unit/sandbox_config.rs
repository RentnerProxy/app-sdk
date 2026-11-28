use super::*;

fn sandbox(image: &str, memory_mi_b: u32) -> Sandbox {
    Sandbox {
        target: "linux-arm64".to_owned(),
        image: image.to_owned(),
        network: None,
        user: None,
        memory_mi_b,
        process_limit: 256,
        mounts: vec![
            "--tmpfs".to_owned(),
            "/work:rw,exec,nosuid,nodev,size=2048m".to_owned(),
        ],
        command: vec!["/usr/bin/true".to_owned()],
    }
}

#[test]
fn accepts_the_platform_digest_and_local_content_addressed_images() {
    let hash = "0123456789abcdef".repeat(4);
    for image in [
        format!("ghcr.io/rentnerproxy/platform@sha256:{hash}"),
        format!("sha256:{hash}"),
    ] {
        let config = sandbox(&image, MAX_MEMORY_MIB);
        assert_eq!(
            checked_config(&config).unwrap(),
            ("linux/arm64", "21001:21004", "none")
        );
    }
}

#[test]
fn rejects_unpinned_images_and_unbounded_resources() {
    let hash = "0123456789abcdef".repeat(4);
    for (image, memory) in [
        ("rust:1-slim-trixie".to_owned(), 1024),
        (format!("docker.io/library/rust@sha256:{hash}"), 1024),
        (format!("sha256:{}", &hash[..12]), 1024),
        (format!("sha256:{}", hash.to_uppercase()), 1024),
        (format!("sha256:{hash}"), MAX_MEMORY_MIB + 1),
        (format!("sha256:{hash}"), 0),
    ] {
        assert_eq!(
            checked_config(&sandbox(&image, memory))
                .unwrap_err()
                .to_string(),
            "Invalid candidate sandbox configuration"
        );
    }
}

#[test]
fn bounds_sandbox_process_timeouts() {
    for timeout in [0, MAX_TIMEOUT + 1] {
        assert_eq!(
            run(&args(&["version"]), timeout, "", None)
                .err()
                .unwrap()
                .to_string(),
            "Invalid sandbox process bounds"
        );
    }
}
