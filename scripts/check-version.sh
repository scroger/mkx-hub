#!/usr/bin/env bash
# Usage: check-version.sh vX.Y.Z — the tag must match the workspace version in Cargo.toml.
set -euo pipefail
tag="${1:?tag}"
ver=$("$(dirname "$0")/version.sh")
if [ "v$ver" != "$tag" ]; then
  echo "Tag $tag does not match Cargo.toml version $ver" >&2
  exit 1
fi
echo "$ver"
