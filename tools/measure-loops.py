#!/usr/bin/env python3
"""Alternate single-step and fused integer loops at both guest widths."""
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import time

root = Path("build/integration/loops")
root.mkdir(parents=True, exist_ok=True)
compiler = os.environ.get("W32W_COMPILER", "target/release/win32wasmify")
for bits in (32, 64):
    image = bytearray(Path(f"build/fixtures/image{bits}.exe").read_bytes())
    pe = struct.unpack_from("<I", image, 60)[0]
    entry = struct.unpack_from("<I", image, pe + 40)[0]
    rva, _, raw = struct.unpack_from("<III", image, image.index(b".text\0", pe) + 12)
    start = raw + entry - rva
    # mov eax,6 / mov ecx,4096 / add eax,7 / dec ecx / jnz add / ret
    code = bytes.fromhex("b8 06 00 00 00 b9 00 10 00 00 83 c0 07 ff c9 75 f9 c3")
    image[start:start + len(code)] = code
    fixture = root / f"loop{bits}.exe"
    fixture.write_bytes(image)
    for mode in ["single", "fused"]:
        out = root / f"{bits}-{mode}"
        before = time.monotonic()
        subprocess.run([compiler, "emit-pe", "build/model/x86.ir", fixture, out, "standard32",
                        *(["--fuse-regions"] if mode == "fused" else [])], check=True)
        subprocess.run(["zig", "build", "--build-file", out / "build.zig", "-j2"], check=True)
        print(json.dumps(dict(bits=bits, mode=mode, image=hashlib.sha256(image).hexdigest(),
                              build_seconds=time.monotonic() - before)), flush=True)
subprocess.run(["node", "tools/measure-regions.mjs", "--loop"], check=True)
