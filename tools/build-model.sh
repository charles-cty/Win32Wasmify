#!/usr/bin/env bash
set -euo pipefail

project_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
model_dir="$project_dir/third_party/sail-x86-from-acl2/model"
output_dir="$project_dir/build/model"
mkdir -p "$output_dir"

sources=(
    prelude.sail register_types.sail registers.sail register_accessors.sail
    opcode_ext.sail memory_accessors.sail init.sail config.sail logging.sail
    step.sail main.sail
)

cd -- "$model_dir"
case "${1:?Usage: build-model.sh c|ir}" in
    c)
        sail -c -memo_z3_path "$output_dir/c.smt-cache" -o "$output_dir/x86" "${sources[@]}"
        sail_dir=$(sail -dir)
        cc -O2 -DHAVE_SETCONFIG "$output_dir/x86.c" "$sail_dir"/lib/*.c \
            -I "$sail_dir/lib" $(pkg-config --cflags --libs gmp zlib) \
            -o "$output_dir/x86-reference"
        ;;
    ir)
        sail -isla -memo_z3_path "$output_dir/ir.smt-cache" -o "$output_dir/x86" "${sources[@]}"
        ;;
    *)
        printf '%s\n' 'Usage: build-model.sh c|ir' >&2
        exit 2
        ;;
esac
