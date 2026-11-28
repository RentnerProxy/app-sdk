#!/usr/bin/env bash
# Publish the verified npm tarball. npm 11.5.1 or later authenticates through trusted publishing
# (OIDC) and records provenance. NPM_TOKEN is only for the very first release of the package.
set -euo pipefail
: "${RELEASE_TAG:?Release tag is required}"
: "${SDK_DIR:?Directory with the verified packages is required}"

version="${RELEASE_TAG#v}"
name='@rentnerproxy/app-contracts'
tarball="$SDK_DIR/rentnerproxy-app-contracts-$version.tgz"

(cd "$SDK_DIR" && sha256sum --check --strict SHA256SUMS)

minimum=11.5.1
if [[ "$(printf '%s\n' "$minimum" "$(npm --version)" | sort -V | head -n 1)" != "$minimum" ]]; then
    npm install --global "npm@^$minimum"
fi
echo "Using npm $(npm --version) on Node $(node --version)."

if existing=$(npm view "$name@$version" version 2>&1); then
    echo "$name@$existing is already published; skipping."
    exit 0
fi
if ! grep -q E404 <<< "$existing"; then
    echo "Cannot determine whether $name@$version exists: $existing" >&2
    exit 1
fi

args=(publish "$tarball" --access public --provenance)
if [[ "$version" == *-* ]]; then
    args+=(--tag next)
fi
if [[ -n "${NPM_TOKEN:-}" ]]; then
    # npm expands ${NPM_TOKEN} itself, so the token never appears in the file.
    userconfig="$RUNNER_TEMP/npmrc"
    # shellcheck disable=SC2016
    printf '%s\n' '//registry.npmjs.org/:_authToken=${NPM_TOKEN}' > "$userconfig"
    args+=(--userconfig "$userconfig")
fi
npm "${args[@]}"
