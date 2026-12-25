#!/usr/bin/env bash
# Prints the workspace version from Cargo.toml.
set -euo pipefail
sed -n '/^\[workspace.package\]/,/^\[/{s/^version = "\(.*\)"/\1/p}' Cargo.toml
