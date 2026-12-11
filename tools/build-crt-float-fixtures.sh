#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then arch=i686; machine=i386; else arch=x86_64; machine=i386:x86-64; fi
    zig dlltool -m "$machine" -d tests/pe/crt-float.def -l "build/fixtures/crt-float$width.lib"
    zig dlltool -m "$machine" -d tests/pe/exception-msvcrt.def -l "build/fixtures/crt-float-msvcrt$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/kernel32-$width.def" -l "build/fixtures/crt-float-kernel32$width.lib"
    clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-builtin -fno-stack-protector \
        -fno-omit-frame-pointer -funwind-tables -mno-sse -mno-sse2 \
        -c tests/pe/crt-float.c -o "build/fixtures/crt-float$width.obj"
    lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase \
        "build/fixtures/crt-float$width.obj" "build/fixtures/crt-float$width.lib" \
        "build/fixtures/crt-float-msvcrt$width.lib" "build/fixtures/crt-float-kernel32$width.lib" "/out:build/fixtures/crt-float$width.exe"
done
