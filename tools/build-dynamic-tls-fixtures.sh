#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then architecture=x86; machine=i386; else architecture=x86_64; machine=i386:x86-64; fi
    zig dlltool -k -m "$machine" -d "tests/pe/dynamic-tls-$width.def" -l "build/fixtures/dynamic-tls$width.lib"
    zig dlltool -m "$machine" -d tests/pe/matherr.def -l "build/fixtures/matherr$width.lib"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib tests/pe/dynamic-tls.c \
        "build/fixtures/dynamic-tls$width.lib" "build/fixtures/matherr$width.lib" \
        -Wl,-e,entry -o "build/fixtures/dynamic-tls$width.exe"
done
