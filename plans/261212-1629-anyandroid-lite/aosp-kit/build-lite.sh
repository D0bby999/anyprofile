#!/usr/bin/env bash
set -euo pipefail

# AnyAndroid Lite Phase 02 builder (Linux x86-64, >=64 GiB RAM, >=400 GiB free SSD).
# Builds isolated Cuttlefish ARM64 variants from pinned android-17.0.0_r1:
#   B0 = unmodified stock control (aosp_cf_arm64_only_phone)
#   D  = B0 + config_localDisplaysMirrorContent=false
#   U  = B0 + config_multiuserVisibleBackgroundUsers=true (default display stays false)
#   DU = B0 + D + U
# Zero Pro source, zero GMS, zero production keys.

AOSP_TAG="${AOSP_TAG:-android-17.0.0_r1}"
MANIFEST_URL="${MANIFEST_URL:-https://android.googlesource.com/platform/manifest}"
WORK_DIR="${WORK_DIR:-$PWD/aosp-lite-work}"
OUT_ARCHIVE_DIR="${OUT_ARCHIVE_DIR:-$WORK_DIR/artifacts}"
VARIANTS="${VARIANTS:-B0 D U DU}"
JOBS="${JOBS:-$(nproc 2>/dev/null || echo 16)}"
SYNC_JOBS="${SYNC_JOBS:-4}"
SHARED_OUT_DIR="${SHARED_OUT_DIR:-1}"
BUILD_GOAL="${BUILD_GOAL:-}"

die() { echo "ERROR: $*" >&2; exit 1; }

preflight() {
  [[ "$(uname -s)" == "Linux" && "$(uname -m)" == "x86_64" ]] || die "AOSP build requires Linux x86_64 (got $(uname -s)/$(uname -m))"
  local ram_gib free_gib
  ram_gib=$(awk '/MemTotal:/ {printf "%d", $2/1024/1024}' /proc/meminfo)
  (( ram_gib >= 60 )) || die "Need >=64 GiB RAM (detected ${ram_gib} GiB; do not substitute swap)"
  mkdir -p "$WORK_DIR" "$OUT_ARCHIVE_DIR"
  WORK_DIR=$(cd "$WORK_DIR" && pwd -P)
  OUT_ARCHIVE_DIR=$(cd "$OUT_ARCHIVE_DIR" && pwd -P)
  [[ "$AOSP_TAG" =~ ^[[:alnum:]_.-]+$ ]] || die "Invalid AOSP tag"
  free_gib=$(df -BG --output=avail "$WORK_DIR" | tail -1 | tr -dc '0-9')
  (( free_gib >= 400 )) || die "Need >=400 GiB free disk at $WORK_DIR (detected ${free_gib} GiB)"
  for bin in git python3 repo sha256sum tar; do
    command -v "$bin" >/dev/null 2>&1 || die "Missing required tool: $bin"
  done
  echo "[preflight] OK: Linux x86_64, ${ram_gib} GiB RAM, ${free_gib} GiB free at $WORK_DIR"
}

sync_aosp() {
  mkdir -p "$WORK_DIR/src"
  cd "$WORK_DIR/src"
  repo init --partial-clone --no-use-superproject -b "refs/tags/$AOSP_TAG" -u "$MANIFEST_URL"
  local attempt=1 max_attempts=6 sync_ok=0 extra_flag=""
  while (( attempt <= max_attempts )); do
    if repo sync -c --no-tags --no-clone-bundle $extra_flag -j"$(jobs_net)"; then
      sync_ok=1
      break
    fi
    echo "[sync] repo sync failed (attempt ${attempt}/${max_attempts}); backing off before retry..." >&2
    extra_flag="--force-sync"
    sleep $(( attempt * 30 ))
    attempt=$(( attempt + 1 ))
  done
  (( sync_ok == 1 )) || die "repo sync failed after ${max_attempts} attempts"
  local manifest="$OUT_ARCHIVE_DIR/manifest.pinned.xml" candidate
  candidate=$(mktemp "$OUT_ARCHIVE_DIR/.manifest.XXXXXX")
  repo manifest -r -o - > "$candidate"
  [[ -s "$candidate" ]] || die "Empty manifest"
  if [[ -e "$manifest" ]] && ! cmp -s "$candidate" "$manifest"; then
    rm -f "$candidate"
    die "Source revisions differ from the pinned manifest; choose a new artifact directory"
  fi
  mv "$candidate" "$manifest"
  (cd "$OUT_ARCHIVE_DIR" && sha256sum manifest.pinned.xml > manifest.pinned.xml.sha256)
  # Repair any project left with an empty or partially checked-out working tree after an interrupted partial-clone sync.
  local dirty_paths p
  dirty_paths=$(python3 - "$manifest" <<'PY'
import os, subprocess, sys, xml.etree.ElementTree as ET
from concurrent.futures import ThreadPoolExecutor

paths = [proj.attrib.get("path", proj.attrib["name"]) for proj in ET.parse(sys.argv[1]).findall("project")]
def check(path):
    if not os.path.isdir(path):
        return path
    r1 = subprocess.run(["git", "-C", path, "diff-index", "--cached", "--quiet", "HEAD"],
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if r1.returncode != 0:
        return path
    r2 = subprocess.run(["git", "-C", path, "ls-files", "--deleted"],
                        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    return path if r2.stdout.strip() else None

with ThreadPoolExecutor(max_workers=16) as ex:
    for bad in ex.map(check, paths):
        if bad:
            print(bad)
PY
)
  for p in $dirty_paths; do
    echo "[sync] Repairing incomplete checkout: $p"
    local r=1
    while (( r <= 4 )); do
      if [[ -d "$p/.git" || -f "$p/.git" ]] && git -C "$p" reset --hard HEAD; then
        break
      fi
      sleep $(( r * 20 ))
      r=$(( r + 1 ))
    done
  done
  echo "[sync] Pinned manifest written to $OUT_ARCHIVE_DIR/manifest.pinned.xml"
}

jobs_net() {
  local n=$(( JOBS < SYNC_JOBS ? JOBS : SYNC_JOBS ))
  echo "$n"
}

write_overlay_pkg() {
  local name="$1" pkg="$2" xml_body="$3"
  local dir="$WORK_DIR/src/device/anyprofile/anyandroid_lite/overlays/$name"
  mkdir -p "$dir/res/values"
  cat > "$dir/Android.bp" <<EOF
runtime_resource_overlay {
    name: "$name",
    product_specific: true,
    sdk_version: "current",
}
EOF
  cat > "$dir/AndroidManifest.xml" <<EOF
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="$pkg">
    <overlay
        android:targetPackage="android"
        android:isStatic="true"
        android:priority="100" />
</manifest>
EOF
  cat > "$dir/res/values/config.xml" <<EOF
<?xml version="1.0" encoding="utf-8"?>
<resources>
$xml_body
</resources>
EOF
}

install_variant_overlays() {
  local base="$WORK_DIR/src/device/anyprofile/anyandroid_lite"
  [[ ! -e "$base" || -f "$base/.generated" ]] || die "Refusing to overwrite unmanaged $base"
  mkdir -p "$base"
  touch "$base/.generated"

  write_overlay_pkg \
    "anyandroid_lite_overlay_d" \
    "com.anyprofile.lite.overlay.display" \
    '    <bool name="config_localDisplaysMirrorContent">false</bool>'

  write_overlay_pkg \
    "anyandroid_lite_overlay_u" \
    "com.anyprofile.lite.overlay.users" \
    '    <bool name="config_multiuserVisibleBackgroundUsers">true</bool>
    <bool name="config_multiuserVisibleBackgroundUsersOnDefaultDisplay">false</bool>'

  write_overlay_pkg \
    "anyandroid_lite_overlay_du" \
    "com.anyprofile.lite.overlay.display_users" \
    '    <bool name="config_localDisplaysMirrorContent">false</bool>
    <bool name="config_multiuserVisibleBackgroundUsers">true</bool>
    <bool name="config_multiuserVisibleBackgroundUsersOnDefaultDisplay">false</bool>'

  # Verify target base makefile exists before generating variant products.
  local base_mk="$WORK_DIR/src/device/google/cuttlefish/vsoc_arm64_only/phone/aosp_cf.mk"
  [[ -f "$base_mk" ]] || die "Expected Cuttlefish product makefile missing: $base_mk"

  cat > "$base/AndroidProducts.mk" <<'EOF'
PRODUCT_MAKEFILES := \
    $(LOCAL_DIR)/aosp_cf_arm64_lite_d.mk \
    $(LOCAL_DIR)/aosp_cf_arm64_lite_u.mk \
    $(LOCAL_DIR)/aosp_cf_arm64_lite_du.mk
EOF

  for pair in "d:anyandroid_lite_overlay_d" "u:anyandroid_lite_overlay_u" "du:anyandroid_lite_overlay_du"; do
    local suffix="${pair%%:*}"
    local overlay="${pair##*:}"
    cat > "$base/aosp_cf_arm64_lite_${suffix}.mk" <<EOF
\$(call inherit-product, device/google/cuttlefish/vsoc_arm64_only/phone/aosp_cf.mk)

PRODUCT_NAME := aosp_cf_arm64_lite_${suffix}
PRODUCT_PACKAGES += ${overlay}
EOF
  done
  echo "[overlays] Installed product RROs and variant makefiles under $base"
}

detect_release_config() {
  # Verify release config from the checked-out AOSP tree rather than guessing.
  local cfg_dir="$WORK_DIR/src/build/release/release_configs"
  [[ -d "$cfg_dir" ]] || die "Missing $cfg_dir"
  if [[ -n "${RELEASE_CONFIG:-}" ]]; then
    if [[ -f "$cfg_dir/${RELEASE_CONFIG}.textproto" || -f "$cfg_dir/${RELEASE_CONFIG}.scl" ]]; then
      echo "$RELEASE_CONFIG"
      return 0
    fi
    die "Requested RELEASE_CONFIG=${RELEASE_CONFIG} not found in $cfg_dir"
  fi
  for candidate in cp2a cp1a bp4a bp3a bp2a bp1a ap4a trunk_staging; do
    local tp="$cfg_dir/${candidate}.textproto"
    if [[ -f "$tp" ]]; then
      if grep -q 'disallow_lunch_use:[[:space:]]*true' "$tp"; then
        continue
      fi
      echo "$candidate"
      return 0
    fi
    if [[ -f "$cfg_dir/${candidate}.scl" ]]; then
      echo "$candidate"
      return 0
    fi
  done
  die "Could not detect release config in $cfg_dir; set RELEASE_CONFIG explicitly"
}

product_for_variant() {
  case "$1" in
    B0) echo "aosp_cf_arm64_only_phone" ;;
    D)  echo "aosp_cf_arm64_lite_d" ;;
    U)  echo "aosp_cf_arm64_lite_u" ;;
    DU) echo "aosp_cf_arm64_lite_du" ;;
    *)  die "Unknown variant: $1 (expected B0, D, U, DU)" ;;
  esac
}

build_variant() (
  local variant="$1" rel_cfg="$2"
  local product
  product="$(product_for_variant "$variant")"
  local lunch_target="${product}-${rel_cfg}-userdebug"
  [[ "$rel_cfg" =~ ^[[:alnum:]_.-]+$ ]] || die "Invalid release config"
  local out_dir="$WORK_DIR/src/out-${variant}"
  local out_rel="out-${variant}"
  if [[ "$SHARED_OUT_DIR" == "1" ]]; then
    out_dir="$WORK_DIR/src/out"
    out_rel="out"
  fi
  local final="$OUT_ARCHIVE_DIR/${variant}"
  [[ ! -e "$final" && ! -L "$final" ]] || die "Already exported $final; use a fresh artifact directory"
  if [[ "$SHARED_OUT_DIR" != "1" ]]; then
    [[ ! -e "$out_dir" ]] || die "Use a clean build directory; $out_dir already exists"
  fi
  dest=$(mktemp -d "$OUT_ARCHIVE_DIR/.${variant}.XXXXXX")
  trap 'rm -rf -- "$dest"' EXIT

  echo "[build:${variant}] lunch ${lunch_target} (OUT_DIR=${out_rel}, JOBS=${JOBS}, SHARED_OUT_DIR=${SHARED_OUT_DIR})"
  cd "$WORK_DIR/src"
  set +u
  # shellcheck disable=SC1091
  source build/envsetup.sh
  # Relative OUT_DIR inside $TOP is required by Android 17 Siso (@config//main.star).
  export OUT_DIR="$out_rel"
  lunch "$lunch_target"
  local t0 t1
  t0=$(date +%s)
  if [[ "$SHARED_OUT_DIR" == "1" && -e "$out_dir/target/product/vsoc_arm64_only/super.img" ]]; then
    # Clean staged partition images so overlays from prior variants cannot leak while reusing compiled intermediates.
    m -j"$JOBS" installclean
  fi
  if [[ -n "$BUILD_GOAL" ]]; then
    m -j"$JOBS" "$BUILD_GOAL"
  else
    m -j"$JOBS"
  fi
  set -u
  t1=$(date +%s)

  local img_dir="$out_dir/target/product/vsoc_arm64_only"
  [[ -d "$img_dir" ]] || die "Product output dir not found under $out_dir/target/product"

  # Copy only the images avo-vmm boots, plus build provenance and notices.
  local required=(boot.img init_boot.img vendor_boot.img super.img vbmeta.img userdata.img)
  local optional=(vbmeta_system.img vbmeta_vendor_dlkm.img vbmeta_system_dlkm.img vbmeta_system_ext.img system/build.prop vendor/build.prop)
  for f in "${required[@]}"; do
    [[ -s "$img_dir/$f" ]] || die "Missing required artifact for ${variant}: $img_dir/$f"
    cp -f "$img_dir/$f" "$dest/"
  done
  for f in "${optional[@]}"; do
    if [[ -s "$img_dir/$f" ]]; then
      mkdir -p "$dest/$(dirname "$f")"
      cp "$img_dir/$f" "$dest/$f"
    fi
  done

  (
    cd "$dest"
    cp "$OUT_ARCHIVE_DIR/manifest.pinned.xml" .
    sha256sum ./*.img manifest.pinned.xml > SHA256SUMS
    for prop in system/build.prop vendor/build.prop; do
      if [[ -f "$prop" ]]; then sha256sum "$prop" >> SHA256SUMS; fi
    done
  )
  cat > "$dest/provenance.json" <<EOF
{
  "variant": "$variant",
  "product": "$product",
  "lunch_target": "$lunch_target",
  "aosp_tag": "$AOSP_TAG",
  "build_seconds": $((t1 - t0)),
  "built_at_utc": "$(date -u +%FT%TZ)",
  "manifest_sha256": "$(cut -d ' ' -f1 "$OUT_ARCHIVE_DIR/manifest.pinned.xml.sha256")"
}
EOF
  (cd "$dest" && sha256sum provenance.json >> SHA256SUMS && sha256sum -c SHA256SUMS)
  python3 -c 'import os, sys; os.rename(sys.argv[1], sys.argv[2])' "$dest" "$final"
  trap - EXIT
  echo "[build:${variant}] Done in $((t1 - t0))s -> $final"
)

main() {
  preflight
  sync_aosp
  install_variant_overlays
  local rel_cfg
  rel_cfg="$(detect_release_config)"
  echo "[config] Using verified release config: $rel_cfg"
  for v in $VARIANTS; do
    build_variant "$v" "$rel_cfg"
  done
  echo "[all] Finished variants: $VARIANTS"
  echo "[all] Artifacts ready under: $OUT_ARCHIVE_DIR"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then main "$@"; fi
