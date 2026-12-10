# Optimization in the translation pipeline

Binary lifting, partial evaluation, typed Zig generation, Zig compile-time
evaluation, LLVM optimization and Wasm optimization form one translation
pipeline. Instruction bytes, CPU configuration and the instruction-set model
are static inputs. The output retains dynamic architectural effects and
removes model execution machinery where the compiler can prove equivalence.

## Compiler configuration

Applications and runtime code modules use `ReleaseFast` with LLVM, followed
by Binaryen `wasm-opt -Oz`. Binaryen 134 is a required compiler tool. Generated
builds accept `-Dwasm-opt=PATH`; the host compiler selects package-local tools
before PATH and includes the optimizer version in its cache identity.

`ReleaseFast` optimizes runtime performance. `ReleaseSmall` uses a size-oriented
cost policy. Both disable Zig language safety checks. `ReleaseSafe` retains
those checks and is useful for generator diagnostics. Applications can select
the Zig mode with `-Doptimize=MODE`. Guest memory checks, validity guards,
wrapping operations and model failures remain explicit in every mode.

Wasm optimization preserves imported memory, table growth, entry exports,
tail calls and the `dylink.0` allocation header of runtime code modules. It
uses the target's supported Wasm features. Shared memory and later code-module
registration remain part of the execution contract.

The application build removes DWARF before running optimization passes.
Binaryen 134 cannot retain all Zig DWARF line records. `-Dstrip=false` retains
function names in the optimized application.

## Residual control flow

Residual model helpers use normal Zig calls. LLVM can inline them, propagate
constant arguments and remove dead state. An outer dispatcher loop calls
returning blocks or regions, keeping cross-region execution stack usage bounded
without mandatory tail calls. `comptime` resolves static types, operation
selectors and tables; architectural register values stay dynamic.

Ordinary residual CFGs keep local values in one function. Outlining requires
more than 256 locals and more than 256 reachable basic blocks. Each outlined
group contains at most 256 original IR instruction slots. Large graphs retain
bounded compilation while common functions expose locals to scalar replacement.

The specialized semantics and Zig runtime compile in one compilation unit.
The resulting Wasm object has already passed through LLVM. The external linker
removes unreachable sections. Cross-object LLVM optimization would require
matching bitcode inputs, including the SDK.

## Scalar operations and effects

Primitive calls preserve fixed-bitvector and finite-integer argument types
when conversion to the generic model signature is total. Ordinary model
function signatures retain their typed ABI. Zig compile-time type branches
select scalar bitwise operations, wrapping add/subtract, extraction,
concatenation, signed interpretation and extension/truncation.

Mathematical add/subtract on finite inputs use sufficiently wide signed
intermediates and check the destination range. Mixed scalar/BigInt comparisons
use stack-backed comparisons. Bitvector equality checks widths before values.
Unproved representations retain mathematical integers and dynamic bitvectors.

Byte-aligned fixed memory results and store operands up to 512 bits use stack
byte arrays. The existing memory interface checks mappings and permissions
and reports partial completion. These scalar paths work inside stateful
functions without requiring whole-function finite lowering.

## Representation limits and validation

The DAG pass in `specialize.rs` requires state-independent effects. General
residual locals and helper boundaries can still carry `rt.Bits`, BigInts and
arena-backed state. Further scalar lowering requires finite shape/range facts
through state reads, state writes and ordered memory effects. Every fault exit
must retain the state and memory effects that precede it.

Application and code-module Context layouts must agree. Layout changes must
update their ABI and cache identities together. Cross-instruction propagation
must account for callbacks, translation misses, gas checks and fault state.

`tests/fixed_state.rs` compares boundary and structured pseudorandom cases
against the reference model. It covers wrapping, signed boundaries, zero-width
values, conversion errors, state before failure, little-endian memory,
cross-mapping accesses, partial writes and fault metadata. The generated
Wasm runs with a zero-capacity work allocator under both `ReleaseSafe` and
`ReleaseFast`, before and after Wasm optimization. Compiler, loader and Windows
execution checks are described in [validation.md](validation.md).
