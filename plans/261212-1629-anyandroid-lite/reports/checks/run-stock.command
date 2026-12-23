#!/bin/bash
set -euo pipefail
umask 077
export PATH=/usr/bin:/bin
cd "$(dirname "$0")"
expected='@PROBE_SHA256@'
qa=anymobileqa
home=/Users/anymobileqa
[[ $(id -u "$qa") == 502 && $(id -u) != 0 && ! -L "$home" && $(stat -f %u "$home") == 502 ]]
[[ -f probe && ! -L probe && $(shasum -a 256 probe | cut -d ' ' -f1) == "$expected" ]]
[[ ! -e status && ! -e summary ]]
if (( $(df -k "$home" | awk 'END {print $4}') < 16*1024*1024+65536 )); then
  echo 'BLOCKED: cần 16 GiB trống và 64 MiB cho probe.'
  exit 3
fi
cases='Primary Displays Scanouts'
if [[ $(basename "$0") == Check-Extended.command ]]; then
  cases=Extended
  echo 'Thử chuyển phản chiếu sang màn hình mở rộng trên Android QA tạm, sau đó khôi phục.'
fi
echo "AnyAndroid Lite: 3 lượt, ca $cases, ngoại tuyến, mỗi lần một VM. Không dùng tài khoản cá nhân."
echo 'Nếu thấy Password: hãy xác thực macOS trực tiếp tại đây, không gửi mật khẩu qua chat.'
echo started >status
exec 3< ./probe
rc=0
sudo -u "$qa" /usr/bin/env -i HOME="$home" PATH=/usr/bin:/bin ANYAPK_LAB=offline-probe /bin/bash -c '
  set -euo pipefail
  cd "$HOME"
  umask 077
  dir=$(mktemp -d "$HOME/.anyapk-check.XXXXXXXX")
  trap '\''rm -f "$dir/probe"; rmdir "$dir"'\'' EXIT
  dd of="$dir/probe" bs=65536 2>/dev/null
  [[ $(shasum -a 256 "$dir/probe" | cut -d " " -f1) == "$1" ]]
  chmod 700 "$dir/probe"
  failed=0
  for round in 1 2 3; do
    for name in $2; do
      echo "CASE $round $name $(date -u +%FT%TZ)"
      code=0
      "$dir/probe" -test.run "^TestSharedLabCapabilities\$/^${name}\$" -test.count=1 -test.timeout=7m -test.v || code=$?
      echo "RESULT $round $name $code $(date -u +%FT%TZ)"
      if (( code > 1 )); then exit "$code"; fi
      if (( code == 1 )); then failed=1; fi
    done
  done
  exit "$failed"
' run-qa "$expected" "$cases" <&3 | awk '{print; fflush(); if ($0 ~ /^(CASE |RESULT | *--- (PASS|FAIL|SKIP): TestSharedLabCapabilities)|(_darwin_test.go:[0-9]+: (lab |fixture |display probe|refusing input|expected |unexpected |secondary |overlay cleanup|missing signed|getprop |getconf |getenforce:|pm |cmd |missing or unexpected|private ADB|invalid lab|dedicated QA|need |QA ADB|inherited |wrong QA|scanout ))/) {print > "summary"; fflush("summary")}}' || rc=$?
echo "exit $rc" >status
exit "$rc"
