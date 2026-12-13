#!/usr/bin/env bash
set -euo pipefail

project_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
output_dir="$project_dir/build/model"
format=${1:?Usage: build-model.sh c|ir}
case "$format" in
    c|ir)
        ;;
    *)
        printf '%s\n' 'Usage: build-model.sh c|ir' >&2
        exit 2
        ;;
esac
model_stage="$output_dir/source-$format"
rm -rf -- "$model_stage"
mkdir -p "$model_stage"
git -C "$project_dir/third_party/sail-x86-from-acl2" archive HEAD model | tar -x -C "$model_stage"
git -C "$model_stage" apply --no-index "$project_dir/model/patches/platform-access-kind.patch"
git -C "$model_stage" apply --no-index "$project_dir/model/patches/sse-aligned-move.patch"
git -C "$model_stage" apply --no-index "$project_dir/model/patches/x87-init.patch"
git -C "$model_stage" apply --no-index "$project_dir/model/patches/cpu-query-xor.patch"
git -C "$model_stage" apply --no-index "$project_dir/model/patches/packed-unpack.patch"
git -C "$model_stage" apply --no-index "$project_dir/model/patches/packed-shuffle.patch"
git -C "$model_stage" apply --no-index "$project_dir/model/patches/repeat-move.patch"
git -C "$model_stage" apply --no-index "$project_dir/model/patches/packed-add.patch"
git -C "$model_stage" apply --no-index "$project_dir/model/patches/packed-and.patch"
git -C "$model_stage" apply --no-index "$project_dir/model/patches/packed-saturate.patch"
git -C "$model_stage" apply --no-index "$project_dir/model/patches/exchange-bit.patch"

sources=(
    prelude.sail register_types.sail registers.sail register_accessors.sail
    opcode_ext.sail memory_accessors.sail init.sail config.sail logging.sail
    step.sail main.sail
)

cd -- "$model_stage/model"
case "$format" in
    c)
        sail -c -memo_z3_path "$output_dir/c.smt-cache" -o "$output_dir/x86" "${sources[@]}"
        sail_dir=$(sail -dir)
        cc -O2 -DHAVE_SETCONFIG -include "$project_dir/model/reference-memory.h" "$output_dir/x86.c" "$sail_dir"/lib/*.c \
            -I "$sail_dir/lib" $(pkg-config --cflags --libs gmp zlib) \
            -o "$output_dir/x86-reference"
        ;;
    ir)
        sail -isla -memo_z3_path "$output_dir/ir.smt-cache" -o "$output_dir/x86" "${sources[@]}"
        ;;
esac
