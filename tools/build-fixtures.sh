#!/usr/bin/env bash
set -euo pipefail

project_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd -- "$project_dir"
mkdir -p build/fixtures

for architecture in x86 x86_64; do
    if [[ $architecture == x86 ]]; then width=32; else width=64; fi
    zig cc -target "$architecture-windows-gnu" -O2 tests/pe/crt-main.c -o "build/fixtures/crt-main$width.exe"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -O2 -nostdlib tests/pe/image.c -Wl,-e,entry \
        -Wl,--subsystem,console -o "build/fixtures/image$width.exe"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -O2 -nostdlib tests/pe/unhandled.c -Wl,-e,entry \
        -Wl,--subsystem,console -o "build/fixtures/unhandled$width.exe"
    if [[ $architecture == x86 ]]; then machine=i386; else machine=i386:x86-64; fi
    zig dlltool -m "$machine" -d tests/pe/crt-alias.def -l "build/fixtures/crt-alias$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/crt-alias-kernel32-$width.def" -l "build/fixtures/crt-alias-kernel32$width.lib"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib tests/pe/crt-alias.c \
        "build/fixtures/crt-alias$width.lib" "build/fixtures/crt-alias-kernel32$width.lib" \
        -Wl,-e,entry -o "build/fixtures/crt-alias$width.exe"
    for library in kernel32 msvcrt ntdll; do
        zig dlltool -k -m "$machine" -d "tests/pe/auto-$library.def" -l "build/fixtures/auto-$library$width.lib"
    done
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib -shared tests/pe/auto-crt.c tests/pe/auto-msvcrt.def \
        -Wl,-e,dll_entry -Wl,--image-base,0x60000000 -o "build/fixtures/auto-crt$width.dll"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib tests/pe/auto-api.c \
        "build/fixtures/auto-kernel32$width.lib" "build/fixtures/auto-msvcrt$width.lib" "build/fixtures/auto-ntdll$width.lib" \
        -Wl,-e,entry -o "build/fixtures/auto-api$width.exe"
    zig dlltool -m "$machine" -d tests/pe/services.def -l "build/fixtures/services$width.lib"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -O2 -nostdlib tests/pe/imports.c "build/fixtures/services$width.lib" \
        -Wl,-e,entry -Wl,--subsystem,console -o "build/fixtures/imports$width.exe"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector \
        -fno-builtin -O2 -nostdlib -shared tests/pe/exports.c tests/pe/exports.def \
        -Wl,-e,dll_entry -Wl,--subsystem,console -o "build/fixtures/exports$width.dll"
    zig dlltool -m "$machine" -d tests/pe/lookup-exports.def -l "build/fixtures/lookup-exports$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/kernel32-$width.def" -l "build/fixtures/kernel32-$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/sdk-$width.def" -l "build/fixtures/sdk-$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/control-$width.def" -l "build/fixtures/control$width.lib"
    zig dlltool -k -m "$machine" -d "tests/pe/process-child-$width.def" -l "build/fixtures/process-child$width.lib"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
        tests/pe/process-child.c "build/fixtures/process-child$width.lib" -Wl,-e,entry -o "build/fixtures/process-child$width.exe"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
        tests/pe/control.c "build/fixtures/control$width.lib" -Wl,-e,entry -o "build/fixtures/control$width.exe"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
        tests/pe/sdk-execution.c "build/fixtures/sdk-$width.lib" -Wl,-e,entry -o "build/fixtures/sdk-execution$width.exe"
    for side in a b; do
        zig dlltool -m "$machine" -d "tests/pe/dynamic-cycle-$side.def" -l "build/fixtures/cycle-$side$width.lib"
    done
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -O1 -nostdlib \
        -shared -DCYCLE_A tests/pe/dynamic-cycle.c tests/pe/dynamic-cycle-a.def "build/fixtures/cycle-b$width.lib" \
        -Wl,-e,dll_entry -o "build/fixtures/cycle-a$width.dll"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -O1 -nostdlib \
        -shared tests/pe/dynamic-cycle.c tests/pe/dynamic-cycle-b.def "build/fixtures/cycle-a$width.lib" \
        -Wl,-e,dll_entry -o "build/fixtures/cycle-b$width.dll"
    zig dlltool -m "$machine" -d tests/pe/dynamic-leaf.def -l "build/fixtures/dynamic-leaf$width.lib"
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
        -shared tests/pe/dynamic-leaf.c tests/pe/dynamic-leaf.def "build/fixtures/kernel32-$width.lib" \
        -Wl,-e,dll_entry -o "build/fixtures/dynamic-leaf$width.dll"
    for variant in plugin fail error; do
        definitions=()
        if [[ $variant == fail ]]; then definitions=(-DFAIL_ATTACH); fi
        if [[ $variant == error ]]; then definitions=(-DALTER_ERROR); fi
        zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
            -shared "${definitions[@]}" tests/pe/dynamic-plugin.c tests/pe/dynamic-plugin.def "build/fixtures/dynamic-leaf$width.lib" "build/fixtures/kernel32-$width.lib" \
            -Wl,-e,dll_entry -o "build/fixtures/dynamic-$variant$width.dll"
    done
    zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
        -shared -DNESTED_LOAD tests/pe/dynamic-plugin.c tests/pe/dynamic-nested.def "build/fixtures/dynamic-leaf$width.lib" "build/fixtures/kernel32-$width.lib" -Wl,-e,dll_entry -o "build/fixtures/dynamic-nested$width.dll"
    for variant in dynamic dynamic-log dynamic-reentrant dynamic-reentrant-log; do
        definitions=()
        if [[ $variant == dynamic-log ]]; then definitions=(-DWITH_LOG); fi
        if [[ $variant == dynamic-reentrant ]]; then definitions=(-DWITH_NESTED); fi
        if [[ $variant == dynamic-reentrant-log ]]; then definitions=(-DWITH_NESTED -DWITH_LOG); fi
        zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
            "${definitions[@]}" tests/pe/dynamic-main.c "build/fixtures/kernel32-$width.lib" -Wl,-e,entry -o "build/fixtures/$variant$width.exe"
    done
    zig dlltool -m "$machine" -d tests/pe/shutdown-leaf.def -l "build/fixtures/shutdown-leaf$width.lib"
    for variant in leaf plugin; do
        definitions=()
        libraries=()
        if [[ $variant == plugin ]]; then
            definitions=(-DWITH_LEAF)
            libraries=("build/fixtures/shutdown-leaf$width.lib")
        fi
        zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
            -shared "${definitions[@]}" tests/pe/shutdown-module.c "tests/pe/shutdown-$variant.def" "${libraries[@]}" \
            "build/fixtures/kernel32-$width.lib" -Wl,-e,dll_entry -o "build/fixtures/shutdown-$variant$width.dll"
    done
    for variant in return exit return-log exit-log return-file exit-file; do
        definitions=()
        if [[ $variant == exit* ]]; then definitions+=(-DWITH_EXIT); fi
        if [[ $variant == *log ]]; then definitions+=(-DWITH_LOG); fi
        if [[ $variant == *file ]]; then definitions+=(-DWITH_FILE); fi
        zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
            "${definitions[@]}" tests/pe/shutdown-main.c "build/fixtures/kernel32-$width.lib" \
            -Wl,-e,entry -o "build/fixtures/shutdown-$variant$width.exe"
    done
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
        zig cc -target "$architecture-windows-gnu" -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib \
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

bash tools/build-delay-fixtures.sh
bash tools/build-exception-fixtures.sh
bash tools/build-cpp-fixtures.sh
bash tools/build-crt-exit-fixtures.sh
bash tools/build-crt-table-fixtures.sh
bash tools/build-crt-invalid-fixtures.sh
bash tools/build-crt-purecall-fixtures.sh
bash tools/build-crt-seh-fixtures.sh
bash tools/build-crt-mode-fixtures.sh
bash tools/build-crt-domain-fixtures.sh
bash tools/build-crt-terminate-fixtures.sh
bash tools/build-crt-compare-fixtures.sh
bash tools/build-crt-float-fixtures.sh
bash tools/build-crt-format-fixtures.sh
bash tools/build-crt-scan-fixtures.sh
bash tools/build-dynamic-tls-fixtures.sh
bash tools/build-thread-fixtures.sh
