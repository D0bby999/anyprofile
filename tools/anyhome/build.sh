#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$ROOT/../.." && pwd)"
SDK="${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}"
BT="$(ls -d "$SDK"/build-tools/* 2>/dev/null | sort -V | tail -n 1)"
PLAT="$SDK/platforms/android-31/android.jar"
OUT="${1:-$REPO/crates/mobile-engine/embed/anyhome.apk}"

[[ -n "$BT" && -x "$BT/aapt2" && -f "$PLAT" ]] || {
  echo "Android SDK (platforms;android-31 + build-tools) required in $SDK" >&2
  exit 1
}

KEYSTORE="$HOME/.android/debug.keystore"
if [[ ! -f "$KEYSTORE" ]]; then
  mkdir -p "$HOME/.android"
  keytool -genkeypair -v -keystore "$KEYSTORE" -storepass android -alias androiddebugkey \
    -keypass android -keyalg RSA -keysize 2048 -validity 10000 \
    -dname "CN=AnyProfile,O=AnyProfile,C=US" >/dev/null 2>&1
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

"$BT/aapt2" compile --dir "$ROOT/res" -o "$WORK/res.zip"
"$BT/aapt2" link -o "$WORK/unaligned.apk" \
  -I "$PLAT" \
  --manifest "$ROOT/AndroidManifest.xml" \
  --java "$WORK/gen" \
  "$WORK/res.zip"

mkdir -p "$WORK/classes"
javac --release 11 -cp "$PLAT" -d "$WORK/classes" \
  "$ROOT/src/com/anyprofile/home/MainActivity.java" \
  $(find "$WORK/gen" -name "*.java")

"$BT/d8" --min-api 31 --lib "$PLAT" --output "$WORK" $(find "$WORK/classes" -name "*.class")
(cd "$WORK" && zip -q -j unaligned.apk classes.dex)
"$BT/zipalign" -f -p 4 "$WORK/unaligned.apk" "$WORK/aligned.apk"
mkdir -p "$(dirname "$OUT")"
"$BT/apksigner" sign --v4-signing-enabled false --ks "$KEYSTORE" --ks-pass pass:android --key-pass pass:android \
  --out "$OUT" "$WORK/aligned.apk"
"$BT/apksigner" verify --print-certs "$OUT" | head -n 3
ls -lh "$OUT"
