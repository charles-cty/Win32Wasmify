#!/usr/bin/env bash
set -euo pipefail

project_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd -- "$project_dir"
output=${1:-build/integration/compiled}
mkdir -p -- "$output"
cargo build --locked -p win32wasmify --release

build_module() {
    zig build --build-file "$output/build.zig" "$@"
    wasm-tools validate "$output/zig-out/bin/program.wasm"
}

# Compile both guest widths and both control-flow representations.
for width in 64 32; do
    target/release/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/image$width.exe" "$output" standard32 --hints tests/pe/image-hints.json
    for regions in true false; do
        build_module "-Dregions=$regions"
        node tests/runtime/run-pe.mjs "$output/zig-out/bin/program.wasm" 13 0 target/release/win32wasmify build/model/x86.ir "$output/code-cache"
    done
    target/release/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/unhandled$width.exe" "$output" standard32
    build_module
    node tests/runtime/run-pe.mjs "$output/zig-out/bin/program.wasm" 0xc0000005 0 target/release/win32wasmify build/model/x86.ir "$output/code-cache" 0xc0000005
    target/release/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/dynamic-tls$width.exe" "$output" standard32
    build_module
    node tests/runtime/run-pe.mjs "$output/zig-out/bin/program.wasm" 13 0 target/release/win32wasmify build/model/x86.ir "$output/code-cache"
    target/release/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/tls$width.exe" "$output" standard32
    build_module
    node tests/runtime/run-pe.mjs "$output/zig-out/bin/program.wasm" 13 4 target/release/win32wasmify build/model/x86.ir "$output/code-cache"
    target/release/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/lookup$width.exe" "$output" standard32 \
        --dll "exports.dll=build/fixtures/exports$width.dll"
    build_module
    node tests/runtime/run-pe.mjs "$output/zig-out/bin/program.wasm" 13 0 target/release/win32wasmify build/model/x86.ir "$output/code-cache"
done

# Check cold misses and reuse in a host-only and a mixed application.
for width in 32 64; do
    entries=0
    if [[ $width == 64 ]]; then entries=1; fi
    target/release/win32wasmify emit-pe build/model/x86.ir \
        "build/fixtures/image$width.exe" "$output" standard32 --aot-entries "$entries"
    build_module
    node tests/runtime/run-pe.mjs "$output/zig-out/bin/program.wasm" 13 0 \
        target/release/win32wasmify build/model/x86.ir "$output/code-cache" --require-host
done

cargo test --locked -p win32wasmify --test host_translation
