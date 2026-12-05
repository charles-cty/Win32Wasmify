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
