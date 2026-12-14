#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
output=${1:-build/integration/exceptions}
cargo build --locked -p win32wasmify --release
for width in 32 64; do
    for name in divide-veh delay exception cpp-exception crt-return crt-table crt-invalid-direct crt-purecall-direct crt-seh-direct; do
        destination="$output/$name$width"
        libraries=()
        if [[ $name == delay ]]; then
            libraries=(--runtime-dll "delay-target.dll=build/fixtures/delay-target$width.dll")
        fi
        target/release/win32wasmify emit-pe build/model/x86.ir \
            "build/fixtures/$name$width.exe" "$destination" standard32 "${libraries[@]}"
        zig build --build-file "$destination/build.zig"
        wasm-tools validate "$destination/zig-out/bin/program.wasm"
        node tests/direct/run-exceptions.mjs "$destination/zig-out/bin/program.wasm" \
            target/release/win32wasmify build/model/x86.ir "$destination/code-cache"
    done
done
