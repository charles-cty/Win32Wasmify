"""Resolve shared entry body ranges in the final optimized Wasm file."""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def ranges(module):
    exports, bodies = {}, {}
    # wasm-tools handles memory64, import numbering and the final linker layout.
    subprocess.run(["wasm-tools", "validate", module], check=True)
    with subprocess.Popen(["wasm-tools", "dump", module], stdout=subprocess.PIPE,
                          text=True, encoding="utf-8") as proc:
        for line in proc.stdout:
            if 'export Export {' in line:
                match = re.search(r'name: "(w32w_unit_\d+|w32w_code_enter)", kind: Func, index: (\d+)', line)
                if match:
                    exports[match[1]] = int(match[2])
            if line.startswith("===") and " func " in line:
                index = int(line.split()[2])
            if " | size of function" in line:
                offset = int(line.split()[0], 16)
                bodies[index] = offset
        if proc.wait():
            raise ValueError("wasm-tools dump failed")
    data = module.read_bytes()
    result = {}
    for name, index in exports.items():
        start = bodies[index]
        length = 0
        for shift in range(0, 35, 7):
            byte = data[start]
            start += 1
            length |= (byte & 127) << shift
            if byte < 128:
                break
        if not length or start + length > len(data) or data[start + length - 1] != 11:
            raise ValueError(f"Invalid body for {name}")
        result[name] = dict(function=index, start=start, end=start + length)
    return result


def bind(path, module):
    result = ranges(module)
    with path.open() as source:
        origin = json.loads(next(source))["origin"]
        if origin.get("wasm_sha256", digest(module)) != digest(module):
            raise ValueError("Dynamic module identity mismatch")
        sites = {}
        for record in map(json.loads, source):
            if record["kind"] != "site":
                continue
            impl = record["implementation"]
            key = impl.get("export") or f'w32w_unit_{impl["unit"]}'
            if key not in result:
                raise ValueError(f"Missing {key}, build with -Danalysis=true")
            sites[record["pc"]] = key
    output = dict(schema=1, wasm_sha256=digest(module), index_sha256=digest(path),
                  scope="shared-entry-body", ranges=result, sites=sites)
    return output


if __name__ == "__main__":
    print(json.dumps(bind(*map(Path, sys.argv[1:])), sort_keys=True))
