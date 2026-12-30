#!/usr/bin/env bash
# Usage: package.sh VERSION — collects the release build into dist/:
#   MKX-Hub-vVERSION.zip          MKX-Hub.exe, MKX-Hub.asi, Ultimate-ASI-Loader.bin, LICENSE, THIRD-PARTY.txt, READMEs
#   MKX-Hub-vVERSION-symbols.zip  PDBs for crash report symbolication
#   MKX-Hub-vVERSION-ModKit.zip   mod-kit/ guides and example manifests only
# Run after `cargo build --release --workspace` on Windows (Git Bash), or after
# `cargo xwin build --release --workspace --target x86_64-pc-windows-msvc` with RELEASE_DIR set.
set -euo pipefail
ver="${1:?version}"
rel="${RELEASE_DIR:-target/release}"   # cross-build: target/x86_64-pc-windows-msvc/release
name="MKX-Hub-v$ver"
./scripts/loader.sh
rm -rf dist && mkdir -p "dist/$name" dist/symbols
cp "$rel/MKX-Hub.exe" "dist/$name/MKX-Hub.exe"
cp "$rel/mkx_hub_plugin.dll" "dist/$name/MKX-Hub.asi"
cp LICENSE THIRD-PARTY.txt target/Ultimate-ASI-Loader.bin "dist/$name/"
# Keep the signed package layout fixed. Reference supplementary docs and
# the application icon at this tag so the packaged README has working links.
repo="https://github.com/scroger/mkx-hub"
raw="https://raw.githubusercontent.com/scroger/mkx-hub/v$ver"
for readme in README.md README.ru.md; do
  sed -E \
    -e "s@src=\"(app/icons/)@src=\"$raw/\\1@g" \
    -e "s@href=\"(FEATURES)@href=\"$repo/blob/v$ver/\\1@g" \
    -e "s@[(](FEATURES|CHANGELOG|CONTRIBUTING)@($repo/blob/v$ver/\\1@g" \
    -e "s@[(]keys/[)]@($repo/tree/v$ver/keys)@g" \
    "$readme" > "dist/$name/$readme"
done
cp "$rel/MKX_Hub.pdb" "$rel/mkx_hub_plugin.pdb" dist/symbols/
# beta.2, beta.3 and RC1 enforce this limit before installing the ZIP.
max=$((37 * 1024 * 1024))
size=$(( $(stat -c %s "dist/$name/MKX-Hub.exe") + $(stat -c %s "dist/$name/MKX-Hub.asi") + $(stat -c %s "dist/$name/Ultimate-ASI-Loader.bin") ))
echo "exe + asi + loader: $size bytes (budget $max)"
if [ "$size" -gt "$max" ]; then
  echo "Size budget exceeded" >&2
  exit 1
fi
(cd dist && 7z a -tzip -mm=Deflate -mx=9 "$name.zip" "$name" >/dev/null && 7z a -tzip -mm=Deflate -mx=9 "$name-symbols.zip" ./symbols/* >/dev/null)

# Package only published templates. A local author may have populated the
# example folders with private assets or binaries for testing.
kit=(mod-kit/README.md mod-kit/MOD-FORMAT.md mod-kit/MOD-FORMAT.ru.md)
for example in add replace patch plugin dependencies composite new-slot effect; do
  kit+=("mod-kit/examples/$example/mkxmod.json")
done
for file in "${kit[@]}"; do
  if [[ ! -f "$file" || -L "$file" || -L "${file%/*}" || -L mod-kit/examples ]]; then
    echo "Missing or linked Mod Kit file: $file" >&2
    exit 1
  fi
done
7z a -tzip -mm=Deflate -mx=9 "dist/$name-ModKit.zip" "${kit[@]}" >/dev/null
7z t "dist/$name-ModKit.zip" >/dev/null
ls -l dist/*.zip
