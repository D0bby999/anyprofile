#!/bin/bash
set -euo pipefail
umask 077
src=$(cd "$(dirname "$0")" && pwd -P)
tools=${ANDROID_BUILD_TOOLS:?absolute path to Android build-tools 35}
jar=${ANDROID_JAR:?absolute path to android-35/android.jar}
out=${1:?output directory}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
mkdir classes
javac --release 11 -classpath "$jar" -d classes "$src/Main.java"
"$tools/d8" --min-api 30 --lib "$jar" --output . classes/dev/anyprofile/sharedlab/*.class
openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj '/CN=AnyAPK offline fixture/' -keyout local.pem -out cert.pem 2>keygen.log
openssl pkcs8 -topk8 -nocrypt -in local.pem -outform DER -out local.der
for label in a b c; do
  "$tools/aapt2" link -o "$label.zip" -I "$jar" --manifest "$src/AndroidManifest.xml" --rename-manifest-package "dev.anyprofile.sharedlab.$label"
  zip -q "$label.zip" classes.dex
  "$tools/zipalign" -f 4 "$label.zip" "$label-aligned.apk"
  "$tools/apksigner" sign --key local.der --cert cert.pem --out "$out/$label.apk" "$label-aligned.apk"
  "$tools/apksigner" verify "$out/$label.apk"
done
