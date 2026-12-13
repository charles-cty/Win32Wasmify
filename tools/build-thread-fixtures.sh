#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then architecture=x86; machine=i386; else architecture=x86_64; machine=i386:x86-64; fi
    library="build/fixtures/thread-kernel$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/kernel32-$width.def" -l "$library"
    flags=(-target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib)
    for mode in 0 1 2 3 4 5 6 7; do
        zig cc "${flags[@]}" -DTHREAD_MODE="$mode" tests/pe/thread.c "$library" \
            -Wl,-e,entry -o "build/fixtures/thread-$mode-$width.exe"
    done
    zig cc "${flags[@]}" -DTHREAD_DLL -shared tests/pe/thread.c "$library" \
        -Wl,-e,DllMain -o "build/fixtures/thread-plugin$width.dll"
done
