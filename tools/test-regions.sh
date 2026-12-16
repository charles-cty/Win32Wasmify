#!/usr/bin/env bash
set -euo pipefail
root=build/integration/regions
mkdir -p "$root"
cargo build -q --locked --release
for width in 32 64; do
    python3 - "$width" "$root" <<'PY'
from pathlib import Path
import struct, sys
image = bytearray(Path("build/fixtures/image" + sys.argv[1] + ".exe").read_bytes())
pe = struct.unpack_from("<I", image, 60)[0]
entry = struct.unpack_from("<I", image, pe + 40)[0]
text = image.index(b".text\0", pe)
rva, _, raw = struct.unpack_from("<III", image, text + 12)
start = raw + entry - rva
code = bytes.fromhex("b8 06 00 00 00 83 c0 07 83 f8 0d 72 01 c3 c3")
image[start:start+len(code)] = code
Path(sys.argv[2], "region.exe").write_bytes(image)
# Two equal bytes on the stack, scanned by REPE SCASB. The second
# iteration retires the instruction. The stack is restored before RET.
scan = bytes.fromhex("68 0d 0d 00 00" + (" 48" if sys.argv[1]=="64" else "") +
                     " 89 e7 b9 02 00 00 00 b8 0d 00 00 00 f3 ae 5a c3")
image[start:start+len(scan)] = scan
Path(sys.argv[2], "scan.exe").write_bytes(image)
PY
    for mode in single fused scan; do
        dir="$root/$width-$mode"
        opts=()
        if [[ $mode == fused ]]; then opts=(--fuse-regions); fi
        fixture=region
        if [[ $mode == scan ]]; then fixture=scan; fi
        target/release/win32wasmify emit-pe build/model/x86.ir "$root/$fixture.exe" "$dir" standard32 "${opts[@]}"
        zig build --build-file "$dir/build.zig" -j3
        wasm-tools validate "$dir/zig-out/bin/program.wasm"
        W32W_EXECUTION="$dir/execution.json" node tests/runtime/run-pe.mjs "$dir/zig-out/bin/program.wasm" 13 0 target/release/win32wasmify build/model/x86.ir "$root/cache"
    done
    python3 - "$root/$width" <<'PY'
import json, sys
a,b = [json.load(open(sys.argv[1] + "-" + mode + "/execution.json")) for mode in ("single","fused")]
assert a["lastModelSteps"] == b["lastModelSteps"] == "5", (a,b)
assert a["lastRetired"] == b["lastRetired"] == "5"
scan = json.load(open(sys.argv[1] + "-scan/execution.json"))
assert (scan["lastModelSteps"],scan["lastRetired"]) == ("8","7"), scan
assert scan["requests"] == 0, scan
assert a["lastFusedSteps"] == "0" and b["lastFusedSteps"] == "3", (a,b)
assert a["requests"] == b["requests"] == 0
PY
done
zig test "$root/32-fused/memory.zig"
