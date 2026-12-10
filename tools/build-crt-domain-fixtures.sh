#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then arch=i686; machine=i386; else arch=x86_64; machine=i386:x86-64; fi
    zig dlltool -m "$machine" -d tests/pe/crt-domain.def -l "build/fixtures/crt-domain$width.lib"
    zig dlltool -m "$machine" -d tests/pe/crt-compare-msvcrt.def -l "build/fixtures/crt-domain-msvcrt$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/crt-mode-kernel32-$width.def" -l "build/fixtures/crt-domain-kernel32$width.lib"
    clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-builtin -fno-stack-protector -fno-omit-frame-pointer -funwind-tables \
        -mno-sse -mno-sse2 -c tests/pe/crt-domain.c -o "build/fixtures/crt-domain$width.obj"
    lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase \
        "build/fixtures/crt-domain$width.obj" "build/fixtures/crt-domain$width.lib" \
        "build/fixtures/crt-domain-msvcrt$width.lib" "build/fixtures/crt-domain-kernel32$width.lib" "/out:build/fixtures/crt-domain$width.exe"
done
