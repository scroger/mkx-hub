#!/usr/bin/env bash
# Build-time only. Pin the release archive and the extracted file separately.
set -euo pipefail
out="${1:-target/Ultimate-ASI-Loader.bin}"
archive=Ultimate-ASI-Loader-NoPDB_x64.zip
zip_hash=b0ba9ddb919ea41f206c3acfbb016264bfecbb4a1683a8c3529ce02eec330c9f
dll_hash=f85af01776718fada6c3fb555b47d85239c3e81e0221f4af479983e5afa85776
verify() { [[ "$(sha256sum "$1" | cut -d' ' -f1)" == "$2" ]]; }
if [[ -f "$out" ]] && verify "$out" "$dll_hash"; then exit 0; fi
mkdir -p "$(dirname "$out")"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
if [[ -n "${LOADER_ZIP:-}" ]]; then
    cp "$LOADER_ZIP" "$work/$archive"
else
    curl -fsSL --proto '=https' --proto-redir '=https' --max-time 90 --retry 2 \
        "https://github.com/ThirteenAG/Ultimate-ASI-Loader/releases/download/v10.1.2/$archive" -o "$work/$archive"
fi
verify "$work/$archive" "$zip_hash" || { echo 'Unexpected loader ZIP' >&2; exit 1; }
(cd "$work" && 7z e -so "$archive" dinput8.dll > loader.bin)
verify "$work/loader.bin" "$dll_hash" || { echo 'Unexpected loader DLL' >&2; exit 1; }
cp "$work/loader.bin" "$out"
