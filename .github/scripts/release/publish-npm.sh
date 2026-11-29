#!/usr/bin/env bash
# Publish the verified npm tarballs, the contract before the UI package that depends on it. npm
# 11.5.1 or later authenticates through trusted publishing (OIDC) and records provenance; the
# packages accept no tokens.
set -euo pipefail
: "${RELEASE_TAG:?Release tag is required}"
: "${SDK_DIR:?Directory with the verified packages is required}"

version="${RELEASE_TAG#v}"

(cd "$SDK_DIR" && sha256sum --check --strict SHA256SUMS)

minimum=11.5.1
if [[ "$(printf '%s\n' "$minimum" "$(npm --version)" | sort -V | head -n 1)" != "$minimum" ]]; then
    npm install --global "npm@^$minimum"
fi
echo "Using npm $(npm --version) on Node $(node --version)."

publish() {
    local name="$1" tarball="$2" existing
    if existing=$(npm view "$name@$version" version 2>&1); then
        echo "$name@$existing is already published; skipping."
        return
    fi
    if ! grep -q E404 <<< "$existing"; then
        echo "Cannot determine whether $name@$version exists: $existing" >&2
        exit 1
    fi
    local args=(publish "$tarball" --access public --provenance)
    if [[ "$version" == *-* ]]; then
        args+=(--tag next)
    fi
    npm "${args[@]}"
}

publish '@rentnerproxy/app-contracts' "$SDK_DIR/rentnerproxy-app-contracts-$version.tgz"
publish '@rentnerproxy/app-ui' "$SDK_DIR/rentnerproxy-app-ui-$version.tgz"
