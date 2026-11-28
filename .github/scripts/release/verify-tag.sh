#!/usr/bin/env bash
# Verify that the pushed tag is a well-formed release tag on a commit that main contains.
set -euo pipefail
: "${RELEASE_TAG:?Release tag is required}"
: "${GITHUB_REF_TYPE:?Ref type is required}"
: "${GITHUB_SHA:?Commit is required}"

[[ "$GITHUB_REF_TYPE" == tag ]]
[[ "$RELEASE_TAG" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$ ]]
[[ "$(git rev-parse HEAD)" == "$GITHUB_SHA" ]]
git fetch --no-tags origin '+refs/heads/main:refs/remotes/origin/main'
if ! git merge-base --is-ancestor "$GITHUB_SHA" refs/remotes/origin/main; then
    echo "Tag $RELEASE_TAG points at a commit that is not on main." >&2
    exit 1
fi
