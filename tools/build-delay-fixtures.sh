#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then arch=x86; clang_arch=i686; machine=i386; else arch=x86_64; clang_arch=x86_64; machine=i386:x86-64; fi
    zig dlltool -m "$machine" -d tests/pe/delay-target.def -l "build/fixtures/delay-target$width.lib"
    zig dlltool -m "$machine" -d tests/pe/delay-absent.def -l "build/fixtures/delay-absent$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/delay-api-$width.def" -l "build/fixtures/delay-api$width.lib"
    clang --target="$clang_arch-pc-windows-msvc" -O1 -ffreestanding -fno-stack-protector -fno-builtin \
        -mno-sse -mno-sse2 -c tests/pe/delay.c -o "build/fixtures/delay$width.obj"
    lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase \
        /delayload:delay-target.dll /delayload:delay-absent.dll \
        "build/fixtures/delay$width.obj" "build/fixtures/delay-api$width.lib" \
        "build/fixtures/delay-target$width.lib" "build/fixtures/delay-absent$width.lib" \
        "/out:build/fixtures/delay$width.exe"
    zig cc -target "$arch-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin \
        -mno-sse -mno-sse2 -O1 -nostdlib -shared tests/pe/delay-target.c tests/pe/delay-target.def \
        -Wl,-e,dll_entry -o "build/fixtures/delay-target$width.dll"
done
