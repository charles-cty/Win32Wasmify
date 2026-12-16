#!/usr/bin/env bash
# Run after the host_translation integration test has built application.wasm.
set -euo pipefail
dir=$(mktemp -d "$PWD/build/batch-retry.XXXXXXXX")
trap 'rm -rf -- "$dir"' EXIT
export REAL_OPT=$(command -v wasm-opt)
cat >"$dir/wasm-opt" <<'SH'
#!/usr/bin/env bash
set -eu
for arg in "$@"; do
    if [[ $arg == */code.wasm ]]; then
        root=$(dirname "$arg")
        if ! grep -Fq 'pub const entry_addresses = &@as([1]u64' "$root/semantics.zig"; then
            touch "$root/rejected-batch"
            echo "simulated multi-entry optimizer failure" >&2
            exit 1
        fi
    fi
done
exec "$REAL_OPT" "$@"
SH
chmod +x "$dir/wasm-opt"
W32W_EXECUTION="$dir/execution.json" PATH="$dir:$PATH" node --input-type=module - "$dir/cache" <<'JS'
import { instantiate } from "./tools/run-standard.mjs";
import assert from "node:assert/strict";
const host = instantiate("build/host-translation/application.wasm", {
    compiler:process.env.W32W_COMPILER ?? "target/release/win32wasmify",model:"build/model/x86.ir",cache:process.argv[2],
});
try {
    assert.equal(host.instance.exports.run(5n,7,0),12n);
    assert.equal(host.instance.exports.run(6n,7,0),13n);
    assert.equal(host.stats.requests,1);
    assert.equal(host.stats.probes,1);
} finally { host.close(); }
JS
grep -q 'simulated multi-entry optimizer failure' "$dir"/cache/*/batch-failure.txt
test -z "$(find "$dir/cache" -name rejected-batch -o -name 'pending-*')"
for index in "$dir"/cache/*/guest-map.jsonl; do
    python3 tools/final_ranges.py "$index" "${index%/*}/code.wasm" > "${index%/*}/wasm-ranges.json"
done
python3 tools/guest-map.py --session "$dir/execution.json" "$dir"/cache/*/guest-map.jsonl
python3 - "$dir/execution.json" <<'PYTHON'
import hashlib,json,sys
from pathlib import Path
session=json.loads(Path(sys.argv[1]).read_text())
assert hashlib.sha256(Path(session["application"]).read_bytes()).hexdigest()==session["applicationSha256"]
record,=session["publications"]
assert record["requested"] in record["entries"]
assert hashlib.sha256(Path(record["module"]).read_bytes()).hexdigest()==record["sha256"]
PYTHON
python3 - "$dir/execution.json" <<'PYTHON'
from pathlib import Path
import json,sys
p=Path(sys.argv[1])
session=json.loads(p.read_text())
session["publications"][0]["requested"]="0x0"
p.write_text(json.dumps(session))
PYTHON
if python3 tools/guest-map.py --session "$dir/execution.json" "$dir"/cache/*/guest-map.jsonl 2>"$dir/error"; then
    echo "Invalid registration was accepted" >&2
    exit 1
fi
grep -q 'Registration mismatch' "$dir/error"
