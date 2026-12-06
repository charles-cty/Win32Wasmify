# Implementation

The implementation follows [design.md](design.md). Commit `eb7b085` preserves
an earlier execution prototype. That prototype used a runtime Sail IR interpreter
and is not the production backend.

## Compiled model

`src/direct.rs` maps the normalized Sail/Isla types to Zig types. Fixed bitvectors
use Zig unsigned integers. Mathematical integers use arbitrary precision.
Records, tagged unions, enumerations, vectors and references have concrete types.
Each model function becomes a Zig function. Calls are direct calls. Explicit
model branches become labelled switches over basic blocks. The structured
printer in `src/zig.rs` emits source tokens.

Large model functions use typed local storage and bounded groups of basic
blocks. One loop selects the next group. Each group contains compiled control
flow. The build compiles bounded sets of general functions into object files,
then links those objects and the specialized code into one Wasm module.
Finite pure functions remain in the specialization compilation unit so LLVM
can inline them. Object files and Zig source are build inputs.

`runtime/support.zig` supplies model-independent operations. Primitive selectors
are compile-time parameters. It contains no Sail instruction stream, symbol
lookup, IR program counter or interpreter frame stack. The execution context
holds typed architectural state, memory and temporary allocation storage.

Initialization values are evaluated by the host reference and emitted as typed
Zig expressions. The generated program does not read a model archive.

## Partial evaluation

Known PE bytes and guarded CPU configuration are build-time inputs. A bounded
host evaluation can stop at a dynamic read. The compiler must turn the remaining
control flow into Zig code. Saved host evaluation state is a compiler input;
it must not become runtime restoration data.

Finite vector construction and updates can execute in the host partial
evaluator. A dynamic lookup becomes a typed constant table when the evaluator
proves the index range. An unproved index retains general model execution.
The real 256-entry prefix table is checked for all possible byte inputs.

Incomplete discovery must use the compiled model decoder. Unproven targets
remain valid dispatch inputs. This applies to overlapping instruction streams,
changed code and DLLs supplied after translation.

## Runtime services

The PE parser, relocations, module ownership, TLS layout, API catalog and WANI
bridge use typed state. Guest x86 addresses remain independent of the Wasm
pointer width. The standard32 memory implementation
uses software mappings. WANI native64 uses native addresses and volatile accesses.

## Validation status

Typed model functions and compiled continuations pass native Zig and Wasm
integration tests. The full decoder accepts overlapping streams and changed
code. PE32 and PE32+ run with regions and block tail calls in standard Wasm.
Both guest widths also run on Windows WANI native64, including file I/O,
LastError and timers through the SDK. Static DLL lifecycle, dynamic loading
and nested guest callbacks pass at both guest widths in standard Wasm.
See [validation.md](validation.md) for evidence and resolved intermediate
issues, and [execution-profile.md](execution-profile.md) for the current limits.
