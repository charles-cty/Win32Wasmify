#!/usr/bin/env bash
set -euo pipefail

project_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd -- "$project_dir"
mkdir -p build/fixtures

for architecture in x86 x86_64; do
    if [[ $architecture == x86 ]]; then width=32; else width=64; fi
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -O2 -nostdlib tests/pe/image.c -Wl,-e,entry \
        -Wl,--subsystem,console -o "build/fixtures/image$width.exe"
    if [[ $architecture == x86 ]]; then machine=i386; else machine=i386:x86-64; fi
    zig dlltool -m "$machine" -d tests/pe/services.def -l "build/fixtures/services$width.lib"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -O2 -nostdlib tests/pe/imports.c "build/fixtures/services$width.lib" \
        -Wl,-e,entry -Wl,--subsystem,console -o "build/fixtures/imports$width.exe"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -O2 -nostdlib -shared tests/pe/exports.c tests/pe/exports.def \
        -Wl,-e,dll_entry -Wl,--subsystem,console -o "build/fixtures/exports$width.dll"
    zig dlltool -m "$machine" -d tests/pe/lookup-exports.def -l "build/fixtures/lookup-exports$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/kernel32-$width.def" -l "build/fixtures/kernel32-$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/callback-api-$width.def" -l "build/fixtures/callback-api$width.lib"
    if [[ $width == 32 ]]; then
        callback_exports=tests/pe/callback-exports-32.def
    else
        callback_exports=tests/pe/callback-api-64.def
    fi
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
        -shared tests/pe/callback-api.c "$callback_exports" -Wl,-e,dll_entry -o "build/fixtures/callback-api$width.dll"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
        tests/pe/callbacks.c "build/fixtures/callback-api$width.lib" -Wl,-e,entry -o "build/fixtures/callbacks$width.exe"
    for variant in lookup lookup-sdk; do
        definitions=()
        if [[ $variant == lookup-sdk ]]; then definitions=(-DWITH_SDK); fi
        zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -O1 -nostdlib \
            "${definitions[@]}" tests/pe/lookup.c "build/fixtures/lookup-exports$width.lib" "build/fixtures/kernel32-$width.lib" \
            -Wl,-e,entry -o "build/fixtures/$variant$width.exe"
    done
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -O2 -nostdlib tests/pe/win32-api.c "build/fixtures/kernel32-$width.lib" \
        -Wl,-e,entry -Wl,--subsystem,console -o "build/fixtures/win32-api$width.exe"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -O1 -nostdlib tests/pe/tls.c \
        -Wl,-e,entry -Wl,--subsystem,console -o "build/fixtures/tls$width.exe"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -O1 -nostdlib -DWITH_API tests/pe/tls.c "build/fixtures/kernel32-$width.lib" \
        -Wl,-e,entry -Wl,--subsystem,console -o "build/fixtures/tls-api$width.exe"
    zig dlltool -m "$machine" -d tests/pe/lifecycle-leaf.def -l "build/fixtures/leaf$width.lib"
    zig dlltool -m "$machine" -d tests/pe/lifecycle-branch.def -l "build/fixtures/branch$width.lib"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -O1 -nostdlib \
        -shared tests/pe/lifecycle-leaf.c tests/pe/lifecycle-leaf.def -Wl,-e,dll_entry \
        -o "build/fixtures/leaf$width.dll"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -O1 -nostdlib \
        -shared -DWITH_LOG tests/pe/lifecycle-leaf.c tests/pe/lifecycle-leaf.def "build/fixtures/kernel32-$width.lib" \
        -Wl,-e,dll_entry -o "build/fixtures/leaf-log$width.dll"
    for variant in branch branch-fail; do
        definitions=()
        if [[ $variant == branch-fail ]]; then definitions=(-DFAIL_ATTACH); fi
        zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -O1 -nostdlib \
            -shared "${definitions[@]}" tests/pe/lifecycle-branch.c tests/pe/lifecycle-branch.def "build/fixtures/leaf$width.lib" \
            -Wl,-e,dll_entry -o "build/fixtures/$variant$width.dll"
    done
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -O1 -nostdlib \
        tests/pe/lifecycle-main.c "build/fixtures/branch$width.lib" "build/fixtures/leaf$width.lib" \
        -Wl,-e,entry -o "build/fixtures/lifecycle$width.exe"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -O1 -nostdlib -DWITH_EXIT \
        tests/pe/lifecycle-main.c "build/fixtures/branch$width.lib" "build/fixtures/leaf$width.lib" "build/fixtures/kernel32-$width.lib" \
        -Wl,-e,entry -o "build/fixtures/lifecycle-api$width.exe"
done
