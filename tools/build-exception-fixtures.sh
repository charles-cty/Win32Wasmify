#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then arch=i686; machine=i386; else arch=x86_64; machine=i386:x86-64; fi
    libraries=()
    for name in kernel32 ntdll; do
        zig dlltool -k -m "$machine" -d "tests/pe/exception-$name-$width.def" -l "build/fixtures/exception-$name$width.lib"
        libraries+=("build/fixtures/exception-$name$width.lib")
    done
    clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-stack-protector -fno-builtin \
        -mno-sse -mno-sse2 -c tests/pe/fninit.c -o "build/fixtures/fninit$width.obj"
    lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase "build/fixtures/fninit$width.obj" \
        "build/fixtures/exception-kernel32$width.lib" "/out:build/fixtures/fninit$width.exe"
    zig dlltool -m "$machine" -d tests/pe/exception-msvcrt.def -l "build/fixtures/exception-msvcrt$width.lib"
    clang --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-stack-protector -fno-builtin \
        -fms-extensions -fno-omit-frame-pointer -mno-sse -mno-sse2 -fno-vectorize -fno-slp-vectorize \
        -c tests/pe/exception.c -o "build/fixtures/exception$width.obj"
    extra=()
    if [[ $width == 64 ]]; then
        clang --target=x86_64-pc-windows-msvc -O1 -ffreestanding -fno-stack-protector -fno-builtin \
            -mno-sse -mno-sse2 -c tests/pe/unwind.c -o build/fixtures/unwind64.obj
        extra=(build/fixtures/unwind64.obj)
    fi
    lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase "${extra[@]}" \
        "build/fixtures/exception$width.obj" "${libraries[@]}" "build/fixtures/exception-msvcrt$width.lib" \
        "/out:build/fixtures/exception$width.exe"
done
