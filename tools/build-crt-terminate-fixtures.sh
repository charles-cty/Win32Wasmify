#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then arch=i686; machine=i386; else arch=x86_64; machine=i386:x86-64; fi
    zig dlltool -m "$machine" -d tests/pe/crt-terminate.def -l "build/fixtures/crt-terminate$width.lib"
    zig dlltool -m "$machine" -d tests/pe/crt-compare-msvcrt.def -l "build/fixtures/crt-terminate-msvcrt$width.lib"
    zig dlltool -m "$machine" -d tests/pe/crt-terminate-msvcrt.def -l "build/fixtures/crt-msvcrt-terminate$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/crt-purecall-kernel32-$width.def" -l "build/fixtures/crt-terminate-kernel32$width.lib"
    clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-builtin -fno-stack-protector -fno-omit-frame-pointer -funwind-tables \
        -mno-sse -mno-sse2 -c tests/pe/crt-terminate.c -o "build/fixtures/crt-terminate$width.obj"
    lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase \
        "build/fixtures/crt-terminate$width.obj" "build/fixtures/crt-terminate$width.lib" "build/fixtures/crt-terminate-msvcrt$width.lib" \
        "build/fixtures/crt-terminate-kernel32$width.lib" "/out:build/fixtures/crt-terminate$width.exe"
    clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-builtin -fno-stack-protector \
        -mno-sse -mno-sse2 -c tests/pe/crt-terminate-msvcrt.c -o "build/fixtures/crt-msvcrt-terminate$width.obj"
    lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase \
        "build/fixtures/crt-msvcrt-terminate$width.obj" "build/fixtures/crt-msvcrt-terminate$width.lib" \
        "build/fixtures/crt-terminate$width.lib" "build/fixtures/crt-terminate-kernel32$width.lib" "/out:build/fixtures/crt-msvcrt-terminate$width.exe"
    zig dlltool -k -m "$machine" -d "tests/pe/crt-terminate-fault-kernel32-$width.def" -l "build/fixtures/crt-terminate-fault-kernel32$width.lib"
    clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-builtin -fno-stack-protector \
        -fno-omit-frame-pointer -funwind-tables -mno-sse -mno-sse2 \
        -c tests/pe/crt-terminate-fault.c -o "build/fixtures/crt-terminate-fault$width.obj"
    lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase \
        "build/fixtures/crt-terminate-fault$width.obj" "build/fixtures/crt-terminate$width.lib" \
        "build/fixtures/crt-terminate-fault-kernel32$width.lib" "/out:build/fixtures/crt-terminate-fault$width.exe"
done
