#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then
        arch=i686; machine=i386; flags=(-mno-sse -mno-sse2)
    else
        arch=x86_64; machine=i386:x86-64; flags=()
    fi
    zig dlltool -k -m "$machine" -d "tests/pe/kernel32-$width.def" -l "build/fixtures/crt-format-kernel32$width.lib"
    clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-builtin -fno-stack-protector \
        -funwind-tables "${flags[@]}" -c tests/pe/crt-format.c -o "build/fixtures/crt-format$width.obj"
    lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase \
        "build/fixtures/crt-format$width.obj" "build/fixtures/crt-format-kernel32$width.lib" "/out:build/fixtures/crt-format$width.exe"
done
