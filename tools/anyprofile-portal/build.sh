#!/usr/bin/env bash
# Builds tools/anyprofile-portal into build/anyprofile-portal.apk using standard Android SDK build-tools.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
SRC="$ROOT/tools/anyprofile-portal"
SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"

ANDROID_JAR="$(find "$SDK/platforms" -maxdepth 2 -name android.jar 2>/dev/null | sort -V | tail -n 1 || true)"
BUILD_TOOLS="$(find "$SDK/build-tools" -maxdepth 1 -mindepth 1 -type d 2>/dev/null | sort -V | tail -n 1 || true)"

if [[ -z "$ANDROID_JAR" || -z "$BUILD_TOOLS" ]]; then
  echo "Android SDK build-tools and android.jar not found under $SDK" >&2
  echo "Install with: brew install --cask android-commandlinetools && sdkmanager 'platforms;android-34' 'build-tools;34.0.0'" >&2
  exit 1
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

mkdir -p "$WORK/classes" "$WORK/dex" "$WORK/gen" "$ROOT/build"
"$BUILD_TOOLS/aapt2" compile --dir "$SRC/res" -o "$WORK/res.zip"
"$BUILD_TOOLS/aapt2" link -I "$ANDROID_JAR" --manifest "$SRC/AndroidManifest.xml" \
  -o "$WORK/unsigned.apk" --java "$WORK/gen" "$WORK/res.zip"

javac --release 11 -cp "$ANDROID_JAR" -d "$WORK/classes" \
  "$SRC/src/com/anyprofile/portal/PortalAccessibilityService.java"

"$BUILD_TOOLS/d8" --lib "$ANDROID_JAR" --output "$WORK/dex" \
  $(find "$WORK/classes" -name '*.class')

(cd "$WORK/dex" && zip -q -u "$WORK/unsigned.apk" classes.dex)
"$BUILD_TOOLS/zipalign" -f 4 "$WORK/unsigned.apk" "$WORK/aligned.apk"

KEYSTORE="$WORK/debug.keystore"
keytool -genkeypair -v -keystore "$KEYSTORE" -storepass android -alias portal -keypass android \
  -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=AnyProfile Portal" >/dev/null 2>&1

"$BUILD_TOOLS/apksigner" sign --ks "$KEYSTORE" --ks-pass pass:android \
  --out "$ROOT/build/anyprofile-portal.apk" "$WORK/aligned.apk"

echo "Built $ROOT/build/anyprofile-portal.apk"
