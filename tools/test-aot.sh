#!/usr/bin/env bash
set -euo pipefail

project_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd -- "$project_dir"
output=${1:-build/integration/aot}
mkdir -p -- "$output"
cargo build --locked --release -p win32wasmify
clang --target=i686-pc-windows-msvc -c tests/pe/aot-boundary.s -o "$output/boundary.obj"
lld-link /entry:entry /subsystem:console /safeseh:no /nodefaultlib \
    "$output/boundary.obj" "/out:$output/boundary.exe"
test "$(wc -c < "$output/boundary.exe")" -eq 65536

compiler=target/release/win32wasmify
model=build/model/x86.ir
"$compiler" emit-pe "$model" "$output/boundary.exe" "$output" standard32
node tests/runtime/check-aot.mjs "$output/translation.json"
zig build --build-file "$output/build.zig" --summary all
wasm-tools validate "$output/zig-out/bin/program.wasm"
node tests/runtime/run-pe.mjs "$output/zig-out/bin/program.wasm" 13 0 \
    "$compiler" "$model" "$output/code-cache" --require-host 1

clang --target=i686-pc-windows-msvc -c tests/pe/aot-operands.s -o "$output/operands.obj"
lld-link /entry:entry /subsystem:console /safeseh:no /nodefaultlib \
    "$output/operands.obj" "/out:$output/operands.exe"
for entries in 1 8; do
    project="$output/operands-$entries"
    "$compiler" emit-pe "$model" "$output/operands.exe" "$project" standard32 --unit-entries "$entries"
    zig build --build-file "$project/build.zig" --summary all
    wasm-tools validate "$project/zig-out/bin/program.wasm"
    node tests/runtime/run-pe.mjs "$project/zig-out/bin/program.wasm" 13 0 \
        "$compiler" "$model" "$project/code-cache" --aot-only
done
