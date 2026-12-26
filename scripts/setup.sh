#!/usr/bin/env bash
# On Linux after the Windows build. Use the actual ZIP rather than a second
# build of the binaries. A clean staging directory keeps stale files out.
set -euo pipefail
version="$(./scripts/check-version.sh "v${1:?version}")"
name="MKX-Hub-v$version"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/"{scripts,app,dist}
cp scripts/setup.nsi "$work/scripts/"
cp app/launcher.ico "$work/app/"
for file in MKX-Hub.exe MKX-Hub.asi Ultimate-ASI-Loader.bin README.md README.ru.md LICENSE THIRD-PARTY.txt; do
    unzip -q "dist/$name.zip" "$name/$file" -d "$work/dist"
    test -f "$work/dist/$name/$file" && test ! -L "$work/dist/$name/$file" || exit 1
done
makensis -INPUTCHARSET UTF8 -V2 "-DVERSION=$version" "$work/scripts/setup.nsi"
cp "$work/dist/$name-Setup.exe" dist/
# beta.2 requires the exact two-ZIP manifest for its last automatic hop.
# Subsequent clients verify both the setup program and the staged pair.
(
    cd dist
    if [[ "$version" == 1.0.0-beta.3 ]]; then
        sha256sum "$name-symbols.zip" "$name.zip"
    else
        sha256sum "$name-Setup.exe"
        (cd "$work/dist/$name" && sha256sum MKX-Hub.exe MKX-Hub.asi)
    fi
) > dist/SHA256SUMS
cat dist/SHA256SUMS
