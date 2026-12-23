#!/bin/bash
set -euo pipefail
umask 077
cd "$(dirname "$0")/../../../.."
fixtures=${1:?absolute directory containing signed fixtures from probe 04}
out=${2:?new directory for this run}
mkdir -m 700 "$out"
out=$(cd "$out" && pwd -P)
(
  cd "$fixtures"
  shasum -a 256 -c - <<'HASHES'
6be1189908dea8a43d3eb649927ffb860375aee9187a817e44d2e4f09fd41be8  a.apk
ffce2ca91960acb350d136bb04cfc06998c1841ce95db8f1a8d653a742f4795b  b.apk
da69f42ab7ebc911b4794caddd4bb8f24be71d2eee0569c8a02281c17e7a5328  c.apk
HASHES
)
python3 - "$out" <<'PY'
import json, pathlib, sys
out=pathlib.Path(sys.argv[1]); src=pathlib.Path('internal/mobile/adb/adb.go').resolve(); text=src.read_text()
assert text.count('const ServerPort = 5137')==1
copy=out/'adb.go'
copy.write_text(text.replace('const ServerPort = 5137','const ServerPort = 15237'))
(out/'overlay.json').write_text(json.dumps({'Replace':{str(src):str(copy)}}))
PY
pkg=$(go list -f '{{.ImportPath}}' ./internal/mobile/avo)
a=$(base64 < "$fixtures/a.apk" | tr -d '\n')
b=$(base64 < "$fixtures/b.apk" | tr -d '\n')
c=$(base64 < "$fixtures/c.apk" | tr -d '\n')
flags="-X $pkg.sharedLabA=$a -X $pkg.sharedLabB=$b -X $pkg.sharedLabC=$c"
if [[ -n ${LITE_QA_SHA256:-} ]]; then
  [[ $LITE_QA_SHA256 =~ ^[0-9a-f]{64}$ ]] || exit 2
  flags+=" -X $pkg.liteLabDigest=$LITE_QA_SHA256"
fi
go test -c -overlay "$out/overlay.json" -ldflags "$flags" -o "$out/probe" ./internal/mobile/avo
codesign --verify --strict "$out/probe"
"$out/probe" -test.run '^Test(SharedLab(Preflight|ScanoutHeader|MaxUsers|Samples)|LiteStockDiagnostics)$' -test.count=1 -test.timeout=30s
hash=$(shasum -a 256 "$out/probe" | cut -d ' ' -f1)
python3 - "$out" "$hash" <<'PY'
import pathlib,sys
p=pathlib.Path('plans/261212-1629-anyandroid-lite/reports/checks/run-stock.command').read_text()
assert p.count('@PROBE_SHA256@')==1
(pathlib.Path(sys.argv[1])/'Check-Stock.command').write_text(p.replace('@PROBE_SHA256@',sys.argv[2]))
PY
chmod 700 "$out/Check-Stock.command"
echo "$hash"
