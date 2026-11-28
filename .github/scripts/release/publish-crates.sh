#!/usr/bin/env bash
# Publish the SDK crates to crates.io in dependency order and skip versions that already exist.
# CARGO_REGISTRY_TOKEN is the short-lived token from rust-lang/crates-io-auth-action (trusted
# publishing); the crates accept no other tokens.
set -euo pipefail
: "${RELEASE_TAG:?Release tag is required}"
: "${CARGO_REGISTRY_TOKEN:?A crates.io token is required}"

version="${RELEASE_TAG#v}"
commit="$(git rev-parse HEAD)"
user_agent='RentnerProxy app-sdk release (https://github.com/RentnerProxy/app-sdk)'
downloads="$(mktemp -d)"
trap 'rm -rf "$downloads"' EXIT

# Keep this order in sync with publishedCrates in check-versions.ts.
crates=(
    rentnerproxy-artifacts
    rentnerproxy-app-contracts
    rentnerproxy-app-catalog
    rentnerproxy-app-pipeline
    rentnerproxy-app-runtime
)

# crates.io keeps a version forever, so a version this release skips must come from the tagged
# commit: a rerun after a partial release, or the first version of a new crate, which the
# maintainer publishes by hand from the tag. Cargo records the commit and crate path of a clean
# checkout in .cargo_vcs_info.json.
verify_published() {
    local crate=$1
    local archive="$downloads/$crate.crate"
    curl --silent --show-error --fail --location --proto '=https' --max-time 120 \
        --user-agent "$user_agent" --output "$archive" \
        "https://static.crates.io/crates/$crate/$crate-$version.crate"
    local provenance
    if ! provenance=$(tar --extract --gzip --to-stdout --file "$archive" \
        "$crate-$version/.cargo_vcs_info.json" 2>/dev/null); then
        echo "$crate $version on crates.io records no source commit." >&2
        return 1
    fi
    local published
    published=$(jq --raw-output \
        'if .git.dirty then "a dirty checkout" else "\(.git.sha1 // "")@\(.path_in_vcs // "")" end' \
        <<<"$provenance")
    if [[ "$published" != "$commit@core/${crate#rentnerproxy-}" ]]; then
        echo "$crate $version on crates.io comes from $published, not from $commit." >&2
        return 1
    fi
}

for crate in "${crates[@]}"; do
    status=$(curl --silent --output /dev/null --write-out '%{http_code}' \
        --user-agent "$user_agent" \
        "https://crates.io/api/v1/crates/$crate/$version")
    case "$status" in
        200)
            verify_published "$crate"
            echo "$crate $version is already published from this commit; skipping."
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
