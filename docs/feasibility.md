# Source audit and compiler checks

Date: 2026-12-06. These results support the design proposal. They do not establish
end-to-end translation or a formal correctness result.

## Reviewed sources

| Source | Revision or version | Findings |
| --- | --- | --- |
| Local WANI checkout | `2f4041b0edb2f6e217bf56941dbe196de471c4b4` | wasm64 native addresses; `wani_v4`; Win32 guest SDK; no general PE loader or guest SEH |
| Theseus | `33ca29dc44cb914f7443aa5df90e8081820d1f67` | DOS/Win32 to Rust translator with a separate x86 runtime; native and web targets |
| Sail x86 from ACL2 | `0c6c023dccc7c20d8d9dbfc481f01d9bb49d62bf` | Model snapshot, C reference build, and an `x86.ir` Isla export target |
| Isla documentation | `master`, read on the date above | Symbolic execution and concrete-opcode summaries; a matched Sail plugin is required |
| Local Zig | `0.17.0-dev.261+3d1fb4fac` | Both freestanding Wasm widths compile the control-flow probe |

Upstream references:

- [Theseus README](https://github.com/evmar/theseus/blob/33ca29dc44cb914f7443aa5df90e8081820d1f67/README.md)
- [Theseus translator](https://github.com/evmar/theseus/blob/33ca29dc44cb914f7443aa5df90e8081820d1f67/tc/README.md)
- [Sail x86 project](https://github.com/rems-project/sail-x86-from-acl2/tree/0c6c023dccc7c20d8d9dbfc481f01d9bb49d62bf)
- [Model build and Isla export](https://github.com/rems-project/sail-x86-from-acl2/blob/0c6c023dccc7c20d8d9dbfc481f01d9bb49d62bf/model/Makefile)
- [Model prelude](https://github.com/rems-project/sail-x86-from-acl2/blob/0c6c023dccc7c20d8d9dbfc481f01d9bb49d62bf/model/prelude.sail)
- [Model decoder](https://github.com/rems-project/sail-x86-from-acl2/blob/0c6c023dccc7c20d8d9dbfc481f01d9bb49d62bf/model/step.sail)
- [Model validation instructions](https://github.com/rems-project/sail-x86-from-acl2/blob/0c6c023dccc7c20d8d9dbfc481f01d9bb49d62bf/translator/validation/Readme.md)
- [Isla](https://github.com/rems-project/isla)
- [Isla Sail plugin](https://github.com/rems-project/isla/tree/master/isla-sail)

The local WANI evidence is in `README.md`, `docs/execution-modes.md`,
`docs/wasm-semantics.md`, `docs/native-address-memory.md`, `docs/win32-sdk.md`,
`src/common/guest_abi.h`, and `engine/config.rs` at the revision above.

## Model feasibility limits

The Sail snapshot contains both 32-bit and 64-bit mode logic. This does not imply
complete instruction coverage in either mode. `model/step.sail` has explicit
`x86_model_error("Opcode Unimplemented in x86isa!")` paths.

The prelude represents model errors and architectural faults as differently
prefixed `Emsg` strings. This is insufficient evidence for precise Windows
exception delivery. Its feature predicates return one, and its undefined-value
comments describe concrete zero results. These choices need an explicit CPU and
undefined-value policy in the execution profile. They must not be copied into
Zig `undefined` or used to advertise unsupported CPU features.

The model uses 48-bit RIP-related values in the reviewed sources. Address and
mode assumptions need an audit before claiming general x86-64 coverage.

The model Makefile already has an Isla export route. That route applies Sail
patches from `test-generation-patches`; their suitability for runtime execution
has not been established. Isla's plugin documentation also states that Sail has
no stable external API. Pin and validate the model, Sail compiler, and exporter
together instead of assuming their latest revisions work together.

The old validation guide records a particular Sail revision and incomplete
co-simulation coverage. It provides a starting point, not current build evidence.
Sail was absent from the active WSL PATH and active opam switch during this task.
The model and Isla exporter were not built or executed.

## Zig compiler experiment

A temporary probe used identical C calling conventions for block transfers,
direct and indirect `@call(.always_tail, ...)`, and a labelled switch. It contained
no x86 instruction implementation. The source was:

```zig
const Context = extern struct {
    remaining: u32,
    value: u32,
    next: Block,
};

const Block = *const fn (*Context) callconv(.c) u32;

extern "probe" fn observe(value: u32) u32;
extern "probe" fn direct_target(context: *Context) u32;

export fn direct(context: *Context) u32 {
    return @call(.always_tail, direct_target, .{context});
}

export fn block_a(context: *Context) u32 {
    if (context.remaining == 0) return context.value;
    context.remaining -= 1;
    context.value = observe(context.value);
    return @call(.always_tail, block_b, .{context});
}

export fn block_b(context: *Context) u32 {
    if (context.remaining == 0) return context.value;
    context.remaining -= 1;
    context.value = observe(context.value);
    return @call(.always_tail, block_a, .{context});
}

export fn indirect(context: *Context) u32 {
    return @call(.always_tail, context.next, .{context});
}

export fn region(start: u32, input: u32) u32 {
    var value = input;
    flow: switch (start) {
        0 => {
            value +%= 7;
            continue :flow 1;
        },
        1 => {
            if (value & 1 == 0) {
                value /= 2;
                continue :flow 2;
            }
            return value;
        },
        2 => return value +% 5,
        else => return 0xffffffff,
    }
}
```

The following commands succeeded in WSL with the local Zig version. They also
show the original command lines used for the failed signature experiment
described below; the correction was in the source.

```sh
zig build-exe control_flow.zig -target wasm32-freestanding -O ReleaseFast -mcpu=baseline+tail_call -fno-entry -fllvm -rdynamic -femit-bin=control32.wasm -femit-asm=control32.s -femit-llvm-ir=control32.ll
zig build-exe control_flow.zig -target wasm64-freestanding -O ReleaseFast -mcpu=baseline+tail_call -fno-entry -fllvm -rdynamic -femit-bin=control64.wasm -femit-asm=control64.s -femit-llvm-ir=control64.ll
```

| Check | Observed result |
| --- | --- |
| Labelled switch | Compiled at both widths; assembly contains `br_table` |
| Direct forced tail transfer | LLVM `musttail`; Wasm assembly `return_call` |
| Indirect forced tail transfer | LLVM `musttail`; Wasm assembly `return_call_indirect` |
| Mutually recursive blocks | Optimized into loop control flow in this probe |
| wasm64 output | Compiled with the `memory64` target feature |

The initial indirect dispatcher took two parameters, while its target took one.
Zig rejected the forced tail call because the function types did not match.
Moving the dynamic target into the context made the signatures identical and
both builds passed. Use the common signature as an implementation constraint
for this toolchain.

The WANI Wasmtime fork documents tail calls as enabled by default except with
Winch. Actual WANI execution, long tail-call chains, imported SDK linkage,
comptime specialization of the Sail model, and runtime performance remain
untested. Inspecting compiler output is not a substitute for those tests.

The temporary probe and downloaded research files were removed after recording
the results. No experimental source files, generated binaries, or new dependency was
added to the project.

## WANI toolchain boundary

A second temporary experiment compiled a Zig module that calls a C adapter.
The adapter declares `wani_v4.close`; the module also exports volatile,
unaligned 32-bit access primitives and a wrapping address calculation.
The experiment used `build.zig`, Zig `0.17.0-dev.261+3d1fb4fac`, its Clang
22.1.4 frontend, and a separately available LLD 21.0.0.

The Zig access primitive used `*align(1) allowzero volatile` after integer
address calculation. Its LLVM IR retained volatile loads and stores, alignment
one, and `null_pointer_is_valid`. Dynamic displacement remained an integer add
followed by a load. This verifies those specific lowering forms, not the whole
WANI memory contract or arbitrary source code.

Separate Zig and C object compilation succeeded. A `build.zig` link step that
invoked `zig cc` also produced a memory64 module. Artifact inspection found a
stack pointer of 65,536 and an initial memory size of one Wasm page. This default
stack placement enters WANI's inaccessible low-address range and is unsuitable
for normal native64 stack use.

Using a `build.zig` step that calls the separate `wasm-ld` produced:

- A shared memory64 import named `wani_v4.memory`.
- A function import named `wani_v4.close`.
- Exports for `memory`, `wani_main`, and the access primitives.
- An initial memory size of two Wasm pages and a stack pointer of 131,072.
- No WASI imports.

The link used `--global-base=65536`, a 65,536-byte stack, and the separate LLD's
default data-before-stack layout. No Windows execution or complete WANI SDK
link was performed. The production linker remains a design choice to make
together with the WANI module ABI.

The experiment also exposed these tool-specific limits:

- The Zig driver rejected `--import-memory=wani_v4,memory`, including when
  supplied with `-Xlinker`.
- The Zig driver and the separately installed LLD 21 rejected
  `--no-stack-first`. The latter's default layout was checked in the output.
- A combined Zig/C relocatable-object build did not retain the expected Zig
  export symbols in this experiment. Separate object compilation resolved it;
  the underlying cause was not investigated.
- `zig objdump -t` rejected `-t`; LLVM output and direct module-section inspection
  supplied the required evidence.

Thus `build.zig` can own the build without requiring the translator to be
implemented in Zig. A claim that the current Zig executable alone implements
all WANI link options is not supported by this experiment.

WANI can change its module ABI. Toolchain-friendly memory naming and runtime
stack initialization are candidates to remove the current linker-specific
requirements. Neither change was implemented in this experiment. Startup must
be addressed before any automatically invoked Wasm start function can use the
stack. The checked WANI revision sets secondary stack pointers after instance
creation, which is insufficient evidence for arbitrary module start code.

During the audit, the live WANI worktree briefly contained merge-conflict
markers. Follow-up startup checks used the recorded WANI commit instead.
No WANI files were changed. The temporary compiler experiment was removed.

## Environment preparation

The development environment was prepared on 2026-12-06. Source dependencies are
Git submodules at these commits:

| Source | Commit |
| --- | --- |
| Sail x86 model | `0c6c023dccc7c20d8d9dbfc481f01d9bb49d62bf` |
| Sail compiler | `aa9caae7572aae1c6b2961e70415335bff894d24` |
| Isla and its Sail plugin | `e9b5d945394277656593a0d429466d7fa0a2b4b3` |

Sail and its plugin are installed in the pre-existing global `default` opam
switch, using OCaml 5.3.0. A native-executable symlink exposes `sail` through
`~/.local/bin`. The pre-existing active `5.2.0+ox` switch remains selected.
The mistakenly created `win32wasmify` switch was removed. No project-specific
OCaml switch remains.

The install upgraded Dune to 3.23.1 and rebuilt its dependents in `default`.
The matched Sail source has a development dependency on `bisect_ppx`, which
selected `ppxlib` 0.35.0 and matching versions of dependent PPX packages.
`opam list --switch=default --installed --short --check` passed afterwards.
Existing Frama-C 31.0 and Why3 1.8.1 commands also loaded and reported their
versions after the rebuild.

### Observed checks

| Check | Result |
| --- | --- |
| `zig build check-toolchain` | Zig and separately compiled C objects linked for both freestanding Wasm widths; wasm-tools validated both modules |
| wasm32 runtime check | 72 assertions passed in Node.js, including overflow inputs and more than one million block transfers |
| wasm64 inspection | `return_call_indirect` remained in the module; the memory uses a 64-bit address type |
| Isla SMT tests | 8 selected upstream tests passed against the system Z3 shared library, including the extract/add simplification regression |
| `zig build model-ir` | Exported about 10 MB of IR from the unmodified x86 snapshot |
| `zig build model-c` | Generated about 15 MB of C and compiled the native reference executable |
| Unsigned addition boundary | The C decoder executed bytes `48 83 c0 01` with RAX = `0xffffffffffffffff`; result = 0, RFLAGS = `0x57`, RIP advanced by 4 |
| Signed addition boundary | The same instruction with RAX = `0x7fffffffffffffff` produced `0x8000000000000000`, RFLAGS = `0x896` |
| Export consumer | Isla executed the model's `gpr_add_spec_8` on both input pairs and returned the same results and flag values |

Neither model export applies the upstream `test-generation-patches`. The two
boundary cases validate basic model execution and export consumption. They do
not establish ISA coverage, model correctness, or a Zig semantic backend.
The temporary instruction bytes and Isla configuration were removed after the
checks. Generated model artifacts and build logs remain under ignored `build/`.

The current build also applies the reviewed
[platform access-kind patch](../model/patches/README.md) in staging. The initial
unmodified-export observations above remain the environment baseline. Current
host checks include read and execute permissions; see the
[implementation status](implementation.md).

Isla reported missing primitives while loading the full unmodified IR:

- `platform_write_mem_ea`.
- A generated coercion from a `(string, variable-width bitvector)` tuple to a
  `(string, 128-bit bitvector)` tuple.

The tested arithmetic functions did not use those primitives. Broader symbolic
execution needs explicit implementations or a validated export normalization
for them. The compiler and exporter also report upstream warnings for old set
syntax, duplicate `pow2` declarations, unused variables, and incomplete pattern
matches in the plugin. Successful export is insufficient to dismiss those gaps.

No Windows WANI runtime was built or executed in this preparation. wasm64
validation checks the binary format, while native-address behavior still needs
the WANI runtime acceptance tests in the design.

### Setup issues and corrections

- The user requested global installation. A new `win32wasmify` opam switch was
  created in error, then removed. All subsequent OCaml installation used the
  existing `default` switch.
- The initial command below selected `/usr/bin/opam` before the newer opam and
  failed because that executable could not write the existing opam root:

  ```sh
  PATH=/usr/bin:/bin:/usr/local/bin:$PATH opam switch create win32wasmify ocaml-system.4.14.1 --yes --jobs=8 --no-switch
  ```

  Using the newer opam resolved the version conflict. opam 2.5.2 is now installed
  in `~/.local/bin`. The temporary system-compiler switch also inherited the
  active OxCaml compiler through PATH; removing that switch removed this path.
- During cleanup, `kill -INT 654658` reported that the process no longer existed.
  The build had already finished. `opam switch remove win32wasmify --yes` then
  removed the switch successfully.
- Sail commit `e9e7eb3180b84176272905fc5afa00f7efdd901d` compiled, but its renamed
  interpreter value module caused the Isla plugin build to fail with
  `Unbound module Value2`. Selecting the matched compiler commit above resolved
  that build failure.
- This command failed with `option '--root' cannot be repeated`:

  ```sh
  opam exec --switch=default -- dune build --root=third_party/isla/isla-sail --release
  ```

  Running `opam exec --switch=default -- dune build --release` from the plugin
  directory succeeded. The development guide uses that command form.
- Cargo reported a yanked `crossbeam-channel` version in Isla's upstream lockfile
  and Rust lint warnings. The pinned build and selected SMT tests passed with
  that lockfile. Dependency updates remain a separate reviewable change.

## Windows native-address execution

The 2026-12-06 validation used WANI commit
`fe57262` and Wasmtime-WANI commit
`a2af2eb44f623a8eee04b2b398e433475a4e18fe`. WANI uses the `wani_v5`
namespace. Sources were copied as committed snapshots into a separate
Windows-local workspace. The runtime-only Release build used MSVC 2022 and the
existing Rust 1.97.1 toolchain. The WSL source checkouts stayed unchanged.

| Check | Observation |
| --- | --- |
| Own memory32 and memory64 modules | Both returned 13 on two Windows runs |
| Zig wasm64 allocator | Allocation and access succeeded |
| WANI native allocation at 5 GiB | Volatile store/load and release succeeded |
| Full model initialization | Binary archive initialized within the quota |
| Import-free PE32 | Relocated to 1 GiB; returned 13 on two runs |
| Import-free PE32+ | Preferred 5 GiB base; returned 13 on two runs |
| Model calls and branches | Original host and residual Zig results agreed |

The first generic PE64 implementation exceeded a 120-second session deadline.
Borrowed archive views and aggregate coercions reduced copying. Model constant
execution then removed repeated Sail prefix-table construction, allowing both
PE widths to finish under the tested 60-second per-run deadline. A recorded
PE64 pair spent 339/395 ms in AOT compilation and 56.0/56.2 seconds in workers.
Changing readonly machine, model and frame access to borrowed pointers reduced
the measured worker time to about 23 seconds per run. These measurements
establish baseline execution, with performance work still
open. They cover synthetic import-free entry state, not Windows process startup
or API adaptation.

Node 22 rejected Zig's table64 encoding even with memory64 enabled. A separate
standard memory64 check used upstream Wasmtime and completed one decoder step.
The Windows acceptance checks used WANI's fork, because standard memory64 has a
different address-space contract.
