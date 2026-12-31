#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail
release=${1:?expected Cargo Windows release directory}
version=$(node -p "require('./apps/desktop/src-tauri/tauri.conf.json').version")
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.-]+)?$ ]] || exit 1
installer="$release/bundle/nsis/AnyProfile_${version}_x64-setup.exe"
[[ -s $installer ]] || { echo "Missing NSIS installer for $version" >&2; exit 1; }
mkdir -p build/bin
cp "$installer" build/bin/AnyProfile-amd64-installer.exe
