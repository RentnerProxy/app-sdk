#!/usr/bin/env bash
# Attach the verified packages and the changelog to the release, then replace the building
# status with the final release notes. Rerunning refreshes the files and the notes.
set -euo pipefail
: "${RELEASE_TAG:?Release tag is required}"
: "${SDK_DIR:?Directory with the verified packages is required}"
: "${GH_TOKEN:?A GitHub token is required}"
: "${GH_REPO:?The repository is required}"

(cd "$SDK_DIR" && sha256sum --check --strict SHA256SUMS)

notes="$RUNNER_TEMP/release-notes.md"
changelog="$RUNNER_TEMP/app-sdk-$RELEASE_TAG-CHANGELOG.md"
bun --no-env-file .github/scripts/release/publish-release.ts notes "$notes"
cp -- "$notes" "$changelog"
gh release upload "$RELEASE_TAG" "$SDK_DIR"/* "$changelog" --clobber
bun --no-env-file .github/scripts/release/publish-release.ts finish "$notes"
