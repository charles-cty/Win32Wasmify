#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then arch=i686; machine=i386; else arch=x86_64; machine=i386:x86-64; fi
    zig dlltool -m "$machine" -d tests/pe/crt-purecall.def -l "build/fixtures/crt-purecall$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/crt-purecall-kernel32-$width.def" -l "build/fixtures/crt-purecall-kernel32$width.lib"
    for variant in '' -direct; do
        flags=()
        if [[ $variant == -direct ]]; then flags=(-DDIRECT_ONLY); fi
        clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-builtin -fno-stack-protector \
            -mno-sse -mno-sse2 "${flags[@]}" -c tests/pe/crt-purecall.c -o "build/fixtures/crt-purecall$variant$width.obj"
        lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase \
            "build/fixtures/crt-purecall$variant$width.obj" "build/fixtures/crt-purecall$width.lib" \
            "build/fixtures/crt-purecall-kernel32$width.lib" "/out:build/fixtures/crt-purecall$variant$width.exe"
    done
done
