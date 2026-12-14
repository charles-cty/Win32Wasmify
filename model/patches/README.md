# Model platform patches

Apply these patches to a staged copy of the pinned model before both exports.
Keep the Git submodule unchanged. `tools/build-model.sh` uses separate source
directories for the C and IR exports.

`platform-access-kind.patch` preserves the model's instruction-fetch indication.
The upper memory interface already passes `:X` for instruction bytes. Upstream
`rb` discards that distinction when it calls `memi`, which always selects
`Read_plain`. The patch adds a typed `memi_kind` helper and sends `Read_ifetch`
for `:X`. Direct physical-memory reads continue to use `Read_plain`.

The platform must enforce execute permission for `Read_ifetch` and read
permission for `Read_plain`. Instruction decoding, address translation, byte
order, access order, and architectural state remain model operations. The C
reference uses the same patched model; its default memory runtime does not
enforce virtual mapping permissions.

`sse-aligned-move.patch` supplies legacy MOVDQA load and store dispatch through
the model's 128-bit move operations. Memory operands require 16-byte linear
alignment, including the selected segment base. Register moves retain the
upper vector bits. The user execution profiles enable CR4.OSFXSR and
CR4.OSXMMEXCPT for SSE state management.

`x87-init.patch` adds the x87 control and status words. It enables ModR/M
fetch for opcodes D9 and DB in both guest modes. DB E3 selects FNINIT; DB E2 selects
FNCLEX, which clears exception flags, stack fault, error summary and busy while
preserving the control word, TOP and condition codes. Neither instruction waits
for pending exceptions. The model checks LOCK, CR0.EM, CR0.TS and instruction
length before updating state and advancing the instruction pointer. The Windows application profile
starts with control word 0x027f. FNINIT resets it to 0x037f. The
execution profile represents an empty x87 stack and zero x87 pointers.
FWAIT (9B) checks pending unmasked exceptions, and CR0.MP/TS. FNSTCW
(D9 /7 memory) stores the control word without waiting. FLDCW (D9 /5 memory)
checks old pending exceptions before loading a 16-bit control word. These
instructions preserve integer flags, use ordinary checked memory operands,
and do not add an x87 data stack. Pending exceptions raise synchronous MF
in the application profile; legacy external FPU interrupt delivery is outside
this profile. LOCK is invalid. Regenerate both exports and rebuild the application and host translator
together when the model register layout changes.

`cpu-query-xor.patch` adds legacy XORPS/XORPD and a fixed application CPUID.
Packed XOR changes only the low 128 vector bits, checks 16-byte linear memory
alignment, and uses the existing decoder, operand access, and SSE exceptions.
CPUID reports vendor `Win32Wasmify`, maximum basic leaf 1, family 6, one logical
processor, and no optional feature bits. Extended enumeration ends at
0x80000000. Other leaves return zero; ECX subleaf input is ignored. All four
results zero-extend to 64 bits. This fixed description is independent of the
host CPU.

`packed-unpack.patch` dispatches legacy PUNPCKLQDQ through the model's existing
low 64-bit lane unpack operation. It combines the destination and source
low 64-bit lanes, preserves vector state above bit 127, and checks 16-byte
linear alignment for memory sources. LOCK and REP prefixes remain invalid.

`packed-shuffle.patch` adds PSHUFD in the legacy 66 0F 70 encoding. All four
selectors read the original 128-bit source. The model fetches the immediate
with execute permission and includes it in RIP-relative addressing and the
instruction-length check. Upper vector bits and integer flags are preserved.

`repeat-move.patch` fixes MOVS repetition: zero initial count does not access
memory, each completed element decrements the selected address-size counter,
and zero count advances RIP independently of ZF. Element faults retain the
progress from preceding completed elements. Ordinary MOVS remains a single move.

`packed-add.patch` adds legacy PADDD with independent wrapping 32-bit lanes,
unchanged upper vector state and flags, and aligned 128-bit memory operands.

`packed-and.patch` adds legacy ANDPS/ANDPD using the existing vector bitwise
operations and checked operand access. It preserves upper vector state and
flags, checks aligned memory operands, and leaves floating-point status alone.

`packed-saturate.patch` adds legacy PACKUSWB with signed 16-bit inputs and
unsigned byte saturation. The destination's eight bytes precede the source's
eight bytes, including in-place operation. Upper vector state and integer
flags are preserved; memory inputs require 16-byte alignment.

`exchange-bit.patch` adds XADD and immediate BTR. XADD delegates naturally
aligned locked memory addition to `platform_fetch_add`; decode, operand width,
register exchange and ADD flags remain model operations. The native backend
uses sequentially consistent Wasm atomics. Software memory and the single-CPU
C reference evaluate the same operation on their private memory. BTR includes
the immediate in RIP-relative addressing and uses the existing write path
before committing CF. It preserves ZF; other undefined flags retain values.
