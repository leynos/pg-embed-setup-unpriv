#!/usr/bin/env bash
# Attach the published crate to a tag's draft GitHub release and make it public.
#
# The workflow's `create-release` job makes the draft and `build-assets` fills
# it with the binary archives, so this script never creates a release. Running
# it again completes a draft or leaves a public release alone, so a failed run
# can be repeated.

set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "usage: github-release.sh <tag> <candidate-directory>" >&2
    exit 2
fi
tag=$1
candidate=$2

if ! state=$(gh release view "$tag" --json isDraft --jq .isDraft 2>/dev/null); then
    echo "github release: $tag has no draft release to publish" >&2
    exit 1
fi
if [[ $state == false ]]; then
    echo "github release: $tag is already public"
    exit 0
fi

# One sidecar beside each crate archive, in the format and under the name the
# binary archives use, so one `sha256sum --check` verifies any asset.
(
    cd "$candidate"
    for archive in *.crate; do
        sha256sum -- "$archive" >"$archive.sha256"
    done
)
gh release upload "$tag" --clobber "$candidate"/*.crate "$candidate"/*.crate.sha256

# SemVer marks a pre-release with a hyphen after the version core. Both flags
# are passed explicitly, so a pre-release never becomes "Latest" and a stable
# release always does.
if [[ $tag == *-* ]]; then
    gh release edit "$tag" --draft=false --prerelease
else
    gh release edit "$tag" --draft=false --prerelease=false --latest
fi
echo "github release: $tag is public"
