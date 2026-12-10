#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
mkdir -p build/fixtures
for width in 32 64; do
    if [[ $width == 32 ]]; then arch=i686; machine=i386; else arch=x86_64; machine=i386:x86-64; fi
    zig dlltool -k -m "$machine" -d "tests/pe/cpp-msvcrt-$width.def" -l "build/fixtures/cpp-msvcrt$width.lib"
    clang++ --target="$arch-pc-windows-msvc" -O1 -ffreestanding -fno-stack-protector -fno-builtin -fno-omit-frame-pointer -fms-extensions -fexceptions -fcxx-exceptions -Xclang -fexternc-nounwind -mno-sse -mno-sse2 -c tests/pe/cpp-exception.cpp -o "build/fixtures/cpp-exception$width.obj"
    lld-link /nodefaultlib /entry:entry /subsystem:console /dynamicbase "build/fixtures/cpp-exception$width.obj" "build/fixtures/exception-kernel32$width.lib" "build/fixtures/cpp-msvcrt$width.lib" "/out:build/fixtures/cpp-exception$width.exe"
done
