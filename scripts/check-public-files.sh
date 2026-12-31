#!/usr/bin/env bash
# Check the index so links, private working files and local build tools stay out of releases.
set -euo pipefail

allowed() {
  case "$1" in
    .gitattributes|.gitignore|Cargo.toml|Cargo.lock|rust-toolchain.toml|rustfmt.toml|clippy.toml|deny.toml) ;;
    LICENSE|THIRD-PARTY.txt|README.md|README.ru.md|FEATURES.md|FEATURES.ru.md) ;;
    mod-kit/README.md|mod-kit/MOD-FORMAT.md|mod-kit/MOD-FORMAT.ru.md) ;;
    mod-kit/examples/*) [[ "$1" =~ ^mod-kit/examples/(add|replace|patch|plugin|dependencies|composite|new-slot|effect)/mkxmod\.json$ ]] ;;
    CONTRIBUTING.md|CONTRIBUTING.ru.md|CHANGELOG.md|CHANGELOG.ru.md) ;;
    .github/dependabot.yml|.github/workflows/ci.yml|.github/workflows/release.yml) ;;
    .github/ISSUE_TEMPLATE/bug_report.yml|.github/ISSUE_TEMPLATE/config.yml|.github/ISSUE_TEMPLATE/feature_request.yml) ;;
    keys/minisign.pub|keys/minisign-backup.pub) ;;
    scripts/check-public-files.sh|scripts/release-candidate.py|scripts/check-version.sh|scripts/version.sh|scripts/changelog-section.sh|scripts/loader.sh|scripts/package.sh|scripts/setup.sh|scripts/setup.nsi) ;;
    app/Cargo.toml|app/build.rs|app/launcher.ico|crates/archive/build.rs|crates/game/build.rs|crates/ui/theme_build.rs) ;;
    crates/ui/fonts/IBMPlexSans-Regular.ttf|crates/ui/fonts/IBMPlexSans-Bold.ttf|crates/ui/fonts/IBMPlexSans-SemiBold.ttf) ;;
    crates/record/testdata/native-mirror.bin|crates/record/testdata/native-preview.bin|crates/record/testdata/native-unsupported.bin) ;;
    crates/record/testdata/v1.0-basic.mkxr|crates/record/testdata/v1.0-result.mkxr) ;;
    crates/mod-manager/src/stock.tsv.xz) ;;
    *)
      [[ "$1" =~ ^(app|crates/[a-z]+|crates/mod-manager)/((src|tests)/[a-zA-Z0-9_/]+\.rs|Cargo\.toml)$ ||
         "$1" =~ ^(app/icons|app/ui|crates/ui)/[a-zA-Z0-9_-]+\.(svg|slint)$ ]]
      ;;
  esac
}

git ls-files --stage -z | while IFS=$'\t' read -r -d '' metadata path; do
  case "${metadata%% *}" in
    100644|100755) if allowed "$path"; then continue; fi ;;
  esac
  printf 'Unexpected public file or link: %q\n' "$path" >&2
  exit 1
done
echo "public files: ok"
