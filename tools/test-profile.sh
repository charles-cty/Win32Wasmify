#!/usr/bin/env bash
# Use the loop fixtures emitted by tools/measure-loops.py.
set -euo pipefail
compiler=${W32W_COMPILER:-target/release/win32wasmify}
root=$(mktemp -d "$PWD/build/profile.XXXXXXXX")
trap 'rm -rf -- "$root"' EXIT
for width in 32 64; do
    image="build/integration/loops/loop$width.exe"
    project="$root/$width"
    guided="$project-guided"
    "$compiler" emit-pe build/model/x86.ir "$image" "$project" standard32
    zig build --build-file "$project/build.zig" -Dprofile-dispatch=true -j2
    node tools/profile-regions.mjs "$project" 100 "$project-hot.json"
    "$compiler" emit-pe build/model/x86.ir "$image" "$guided" standard32 --fuse-regions --hints "$project-hot.json"
    zig build --build-file "$guided/build.zig" -j2
    W32W_EXECUTION="$guided/execution.json" node tests/runtime/run-pe.mjs "$guided/zig-out/bin/program.wasm" 28678 0 "$compiler" build/model/x86.ir "$root/cache"
    python3 - "$project" <<'PY'
import json, sys
from pathlib import Path
p = sys.argv[1]
profile = json.loads(Path(p, "dispatch-profile.json").read_text())
hints = json.loads(Path(p+"-hot.json").read_text())
guided = json.loads(Path(p+"-guided", "execution.json").read_text())
assert hints == {"regions": [[0x100a, 0x100d, 0x100f]]}, hints
assert profile["result"] == 28678
assert profile["retired"] == guided["lastRetired"] == "12291"
assert profile["modelSteps"] == guided["lastModelSteps"] == "12291"
assert guided["lastFusedSteps"] == "8192", guided
assert profile["host"]["requests"] == guided["requests"] == 0
PY
done
