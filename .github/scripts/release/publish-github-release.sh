#!/usr/bin/env bash
# Create the GitHub release with generated notes and attach the verified packages.
# Rerunning refreshes the attached files of an existing release.
set -euo pipefail
: "${RELEASE_TAG:?Release tag is required}"
: "${SDK_DIR:?Directory with the verified packages is required}"
: "${GH_TOKEN:?A GitHub token is required}"
: "${GH_REPO:?The repository is required}"

(cd "$SDK_DIR" && sha256sum --check --strict SHA256SUMS)
files=("$SDK_DIR"/*)

if gh release view "$RELEASE_TAG" > /dev/null 2>&1; then
    gh release upload "$RELEASE_TAG" "${files[@]}" --clobber
    exit 0
fi

args=(--verify-tag --title "$RELEASE_TAG" --generate-notes)
if [[ "$RELEASE_TAG" == *-* ]]; then
    args+=(--prerelease)
fi
gh release create "$RELEASE_TAG" "${files[@]}" "${args[@]}"
