# Win32Wasmify

Win32Wasmify is a proposed translator from 32-bit and 64-bit Windows PE binaries
to Zig source, then to freestanding WebAssembly for WANI on Windows.

The central technique is partial evaluation: specialize an executable ISA model
for known program bytes, then let Zig and its compiler backend remove static
interpreter work.

## Status

This repository contains the initial design and a record of compiler feasibility
checks. It has no PE translator, generated x86 executor, or WANI integration yet.

- [Design proposal](docs/design.md)
- [Source audit and compiler checks](docs/feasibility.md)

## Requirements

- Derive instruction semantics from a Sail formal model. Isla can assist with
  symbolic specialization and validation.
- Emit Zig source and compile it for a freestanding Wasm target.
- Use WANI for the Windows API environment and its Wasmtime fork for native
  address execution.
- Preserve execution when automatic control-flow recovery is incomplete.
  Analysis and optional annotations improve the generated structure.
- Keep an executor derived from the same model for supported instructions that
  cannot be specialized ahead of time.
- State the supported CPU and environment profile. Report model gaps separately
  from architectural faults.

The output must preserve behavior within that profile. A formal ISA source alone
does not prove the correctness of the translator, optimizer, or API bridge.

## Initial direction

The proposed first vertical slice uses PE32+ input in x86-64 user mode and
`wasm64-freestanding` output. PE32 support follows a separate audit of 32-bit
execution and API layouts. This order is a proposal for discussion.

First establish the model export and differential validation path. Then run a
small PE through the generic executor, static specialization, and WANI. Add
region formation after the baseline execution path works.

The translator and model tools must build and run within WSL without Windows
interop. WANI integration builds and runs use a separate Windows-local checkout
and Windows executables. Transfer artifacts across the boundary by copying them.
