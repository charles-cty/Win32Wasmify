#!/usr/bin/env bash
set -euo pipefail

project_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd -- "$project_dir"
output=${1:-build/integration/compiled-loader}
cargo build --locked -p win32wasmify --release

build_and_run() {
    zig build --build-file "$output/build.zig" -Doptimize=ReleaseSmall
    wasm-tools validate "$output/zig-out/bin/program.wasm"
    node tests/direct/run-loader.mjs "$output/zig-out/bin/program.wasm" "$1" target/release/win32wasmify build/model/x86.ir "$output/code-cache"
}

for width in 64 32; do
    target/release/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/lifecycle$width.exe" "$output" standard32 \
        --dll "branch.dll=build/fixtures/branch$width.dll" \
        --dll "leaf.dll=build/fixtures/leaf$width.dll"
    build_and_run lifecycle

    target/release/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/dynamic$width.exe" "$output" standard32 \
        --runtime-dll "dynamic-plugin.dll=build/fixtures/dynamic-plugin$width.dll" \
        --runtime-dll "dynamic-leaf.dll=build/fixtures/dynamic-leaf$width.dll" \
        --runtime-dll "dynamic-fail.dll=build/fixtures/dynamic-fail$width.dll" \
        --runtime-dll "dynamic-error.dll=build/fixtures/dynamic-error$width.dll" \
        --runtime-dll "cycle-a.dll=build/fixtures/cycle-a$width.dll" \
        --runtime-dll "cycle-b.dll=build/fixtures/cycle-b$width.dll"
    build_and_run dynamic

    target/release/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/callbacks$width.exe" "$output" standard32 \
        --dll "callback-api.dll=build/fixtures/callback-api$width.dll"
    build_and_run callbacks
done
