#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then arch=i686; machine=i386; else arch=x86_64; machine=i386:x86-64; fi
    zig dlltool -m "$machine" -d tests/pe/crt-seh.def -l "build/fixtures/crt-seh$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/crt-seh-kernel32-$width.def" -l "build/fixtures/crt-seh-kernel32$width.lib"
    for variant in '' -direct; do
        flags=()
        if [[ $variant == -direct ]]; then flags=(-DDIRECT_ONLY); fi
        clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-builtin -fno-stack-protector \
            -mno-sse -mno-sse2 "${flags[@]}" -c tests/pe/crt-seh.c -o "build/fixtures/crt-seh$variant$width.obj"
        lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase \
            "build/fixtures/crt-seh$variant$width.obj" "build/fixtures/crt-seh$width.lib" \
            "build/fixtures/crt-seh-kernel32$width.lib" "/out:build/fixtures/crt-seh$variant$width.exe"
    done
    clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-builtin -fno-stack-protector \
        -mno-sse -mno-sse2 -c tests/pe/crt-signal-control.c -o "build/fixtures/crt-signal-control$width.obj"
    lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase \
        "build/fixtures/crt-signal-control$width.obj" "build/fixtures/crt-seh$width.lib" \
        "build/fixtures/crt-seh-kernel32$width.lib" "/out:build/fixtures/crt-signal-control$width.exe"
done
