#!/usr/bin/env bash
# Usage: changelog-section.sh FILE VERSION — prints the body of "## [VERSION]" (fails if missing or empty).
set -euo pipefail
file="${1:?file}"; ver="${2:?version}"
body=$(awk -v v="$ver" '
  /^## \[/ { if (on) exit; on = index($0, "## [" v "]") == 1; next }
  on' "$file" | sed -e '/./,$!d')
if [ -z "$(echo "$body" | tr -d '[:space:]')" ]; then
  echo "No section for $ver in $file" >&2
  exit 1
fi
printf '%s\n' "$body"
