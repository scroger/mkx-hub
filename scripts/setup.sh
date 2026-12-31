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
# RC.3 keeps the beta.2 format. Later clients verify the installer and
# the pair it stages against the signed hashes of the tested build.
python3 scripts/release-candidate.py sums "$version" > dist/SHA256SUMS
cat dist/SHA256SUMS
