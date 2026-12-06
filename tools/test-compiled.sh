#!/usr/bin/env bash
set -euo pipefail

project_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd -- "$project_dir"
output=${1:-build/integration/compiled}
mkdir -p -- "$output"
cargo build --locked -p win32wasmify

build_module() {
    zig build --build-file "$output/build.zig" -Doptimize=ReleaseSmall "$@"
    wasm-tools validate "$output/zig-out/bin/program.wasm"
}

# Reuse the model objects for all fixtures and both flow representations.
for width in 64 32; do
    target/debug/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/image$width.exe" "$output" standard32
    for regions in true false; do
        build_module "-Dregions=$regions"
        node tests/runtime/run-pe.mjs "$output/zig-out/bin/program.wasm" 13
    done
    target/debug/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/tls$width.exe" "$output" standard32
    build_module
    node tests/runtime/run-pe.mjs "$output/zig-out/bin/program.wasm" 13 4
    target/debug/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/lookup$width.exe" "$output" standard32 \
        --dll "exports.dll=build/fixtures/exports$width.dll"
    build_module
    node tests/runtime/run-pe.mjs "$output/zig-out/bin/program.wasm" 13
done

# The same compiled decoder must accept undiscovered and overlapping entries.
cp -- tests/direct/x86.zig "$output/main.zig"
build_module
node tests/direct/run.mjs "$output/zig-out/bin/program.wasm"
