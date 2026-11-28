#!/usr/bin/env bash
# Publish the SDK crates to crates.io in dependency order and skip versions that already exist.
# CARGO_REGISTRY_TOKEN is the short-lived token from rust-lang/crates-io-auth-action (trusted
# publishing); the crates accept no other tokens.
set -euo pipefail
: "${RELEASE_TAG:?Release tag is required}"
: "${CARGO_REGISTRY_TOKEN:?A crates.io token is required}"

version="${RELEASE_TAG#v}"
# Keep this order in sync with publishedCrates in check-versions.ts.
crates=(
    rentnerproxy-artifacts
    rentnerproxy-app-contracts
    rentnerproxy-app-catalog
    rentnerproxy-app-pipeline
    rentnerproxy-app-runtime
)

for crate in "${crates[@]}"; do
    status=$(curl --silent --output /dev/null --write-out '%{http_code}' \
        --user-agent 'RentnerProxy app-sdk release (https://github.com/RentnerProxy/app-sdk)' \
        "https://crates.io/api/v1/crates/$crate/$version")
    case "$status" in
        200)
            echo "$crate $version is already published; skipping."
            continue
            ;;
        404) ;;
        *)
            echo "Unexpected crates.io status $status for $crate $version." >&2
            exit 1
            ;;
    esac
    # Cargo waits until the published crate appears in the index, so the next crate can depend on it.
    cargo publish --manifest-path core/Cargo.toml --locked --package "$crate"
done
