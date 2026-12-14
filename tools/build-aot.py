#!/usr/bin/env python3
"""Build a new project in isolation. Pass emit-pe args followed by -- and Zig options."""
from pathlib import Path
import json
import os
import shutil
import subprocess
import sys
import tempfile

from final_ranges import bind


def build(args):
    model, image, output, *options = args
    split = options.index("--") if "--" in options else len(options)
    emit, zig = options[:split], options[split + 1:]
    target = Path(output).absolute()
    target.parent.mkdir(parents=True, exist_ok=True)
    if target.exists():
        raise FileExistsError(f"Use a fresh output directory: {target}")
    compiler = os.environ.get("W32W_COMPILER", "target/release/win32wasmify")
    for tool in [compiler, "zig", "wasm-tools", "wasm-ld", "wasm-opt"]:
        if not shutil.which(tool):
            raise FileNotFoundError(tool)
    with tempfile.TemporaryDirectory(dir=target.parent, prefix=".aot-") as tmp:
        for attempt in range(2):
            root = Path(tmp) / str(attempt)
            options = emit + (["--aot-entries", "0"] if attempt else [])
            subprocess.run([compiler, "emit-pe", model, image, root, *options], check=True)
            wasm = root / "zig-out/bin/program.wasm"
            log = root / "build.log"
            with log.open("w") as stream:
                run = subprocess.run(["zig", "build", "--build-file", root / "build.zig", *zig],
                                     stdout=stream, stderr=subprocess.STDOUT)
            if run.returncode:
                diagnostic = log.read_text(errors="replace")
                print(diagnostic, file=sys.stderr)
                if (attempt or not json.loads((root / "translation.json").read_text())["accepted"]
                        or any(x in diagnostic.lower() for x in
                               ("not found", "filenotfound", "abi mismatch", "panic:", "outofmemory"))):
                    raise SystemExit(run.returncode)
                print("Retrying without optional AOT entries", file=sys.stderr)
                continue
            index = root / "guest-map.jsonl"
            subprocess.run([sys.executable, Path(__file__).with_name("guest-map.py"), index], check=True)
            if "-Danalysis=true" in zig:
                (root / "wasm-ranges.json").write_text(json.dumps(bind(index, wasm), sort_keys=True))
            else:
                subprocess.run(["wasm-tools", "validate", wasm], check=True)
            if attempt:
                shutil.copyfile(Path(tmp) / "0/build.log", root / "batch-failure.txt")
            root.rename(target)
            return


if __name__ == "__main__":
    build(sys.argv[1:])
