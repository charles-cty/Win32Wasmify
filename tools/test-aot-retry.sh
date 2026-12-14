#!/usr/bin/env bash
set -euo pipefail
root=$(mktemp -d "$PWD/build/aot-retry.XXXXXXXX")
trap 'rm -rf -- "$root"' EXIT
args=(build/model/x86.ir build/fixtures/image32.exe)
python3 tools/build-aot.py "${args[@]}" "$root/analysis" standard32 -- -Danalysis=true -j2
python3 tools/guest-map.py "$root/analysis/guest-map.jsonl"
python3 - "$root/analysis/wasm-ranges.json" <<'PY'
import json, sys
r=json.load(open(sys.argv[1]))
assert r["sites"] and all(r["ranges"][key]["end"] > r["ranges"][key]["start"] for key in r["sites"].values())
PY
for tool in wasm-ld wasm-opt; do
    export REAL_TOOL=$(command -v "$tool")
    export MARKER="$root/$tool.failed"
    cat >"$root/$tool" <<'SH'
#!/usr/bin/env bash
if [[ ! -f $MARKER ]]; then
    touch "$MARKER"
    echo 'simulated optional AOT failure' >&2
    exit 1
fi
exec "$REAL_TOOL" "$@"
SH
    chmod +x "$root/$tool"
    dest="$root/out-$tool"
    python3 tools/build-aot.py "${args[@]}" "$dest" standard32 -- "-D$tool=$root/$tool" -j2
    grep -q 'simulated optional AOT failure' "$dest/batch-failure.txt"
    grep -q '"accepted": 0' "$dest/translation.json"
    test ! -f "$dest/unit_0.zig"
    node tests/runtime/run-pe.mjs "$dest/zig-out/bin/program.wasm" 13 0 "${W32W_COMPILER:-target/release/win32wasmify}" build/model/x86.ir "$root/cache" --require-host
done
