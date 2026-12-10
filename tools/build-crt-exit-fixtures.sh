#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then arch=i686; machine=i386; else arch=x86_64; machine=i386:x86-64; fi
    zig dlltool -m "$machine" -d tests/pe/crt-exit.def -l "build/fixtures/crt-exit$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/crt-exit-kernel32-$width.def" -l "build/fixtures/crt-exit-kernel32$width.lib"
    for mode in return exit quick immediate duplicate; do
        definitions=()
        if [[ $mode != return ]]; then definitions=(-DWITH_LOG); fi
        if [[ $mode != return && $width == 64 ]]; then definitions+=(-DWITH_BUFFER); fi
        case $mode in
            exit) definitions+=(-DFULL_EXIT);;
            quick) definitions+=(-DQUICK_EXIT);;
            immediate) definitions+=(-DIMMEDIATE_EXIT);;
            duplicate) definitions+=(-DDUPLICATE_TLS);;
        esac
        clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-builtin -fno-stack-protector \
            -mno-sse -mno-sse2 "${definitions[@]}" -c tests/pe/crt-exit.c -o "build/fixtures/crt-$mode$width.obj"
        lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase \
            "build/fixtures/crt-$mode$width.obj" "build/fixtures/crt-exit$width.lib" \
            "build/fixtures/crt-exit-kernel32$width.lib" "/out:build/fixtures/crt-$mode$width.exe"
    done
done
