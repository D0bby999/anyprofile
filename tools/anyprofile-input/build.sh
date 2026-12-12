#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:?Set ANDROID_HOME or ANDROID_SDK_ROOT}}
android="$sdk/platforms/android-35/android.jar"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
javac --release 8 -g:none -cp "$android" -d "$work" "$root/tools/anyprofile-input/src/com/anyprofile/input/FieldInput.java"
java -cp "$sdk/build-tools/35.0.0/lib/d8.jar" com.android.tools.r8.D8 --release --min-api 26 --lib "$android" --output "$work" "$work/com/anyprofile/input/FieldInput.class"
cp "$work/classes.dex" "$root/internal/mobile/control/field_input.dex"
