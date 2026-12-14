#!/usr/bin/env bash
# Run from the repository root after building the model.
set -euo pipefail
wani=${WANI_ROOT:-"$HOME/WANI"}
for repo in . third_party/{isla,sail,sail-x86-from-acl2} "$wani" "$wani/third_party/wasmtime"; do
    printf '%s ' "$repo"
    git -C "$repo" rev-parse HEAD
    git -C "$repo" status --short --untracked-files=no
done
rustc --version
zig version
wasm-ld --version
wasm-opt --version
node --version
sha256sum Cargo.lock model/patches/* build/model/x86.ir "$@"
if [[ -n ${WANI_SDK:-} ]]; then
    sha256sum "$WANI_SDK/pe-exports.json" "$WANI_SDK/lib/wani-win32.a"
fi
