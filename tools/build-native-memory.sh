#!/usr/bin/env bash
set -euo pipefail
project_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
output=${1:?Usage: build-native-memory.sh OUTPUT_DIRECTORY SDK_DIRECTORY}
sdk=${2:?Usage: build-native-memory.sh OUTPUT_DIRECTORY SDK_DIRECTORY}
mkdir -p -- "$output"
cp -- "$project_dir"/runtime/{support,number,allocation}.zig "$output/"
cp -- "$project_dir/runtime/native_memory.zig" "$output/memory.zig"
cp -- "$project_dir/tests/direct/native-scalars.zig" "$output/main.zig"
cp -- "$project_dir/tests/direct/memory-semantics.zig" "$output/semantics.zig"
cp -- "$project_dir/tests/direct/memory-profile.zig" "$output/profile.zig"
zig build-obj "$output/main.zig" -OReleaseFast -target wasm64-freestanding \
    -mcpu baseline+atomics+bulk_memory+tail_call -fllvm -fsingle-threaded -fcompiler-rt \
    "-femit-bin=$output/application.o"
wasm-ld -m wasm64 --no-entry --export=wani_main --export-memory \
    --shared-memory --import-memory=wani_v6,memory --export-table --table-base=2 \
    --max-memory=268500992 --export=wani_thread_start --export=__stack_pointer \
    --export=__wasm_init_tls --export=__tls_size --export=__tls_align \
    --global-base=65536 -z stack-size=65536 "$output/application.o" \
    "$sdk/lib/wani-win32.a" -o "$output/program.wasm"
wasm-tools validate "$output/program.wasm"
