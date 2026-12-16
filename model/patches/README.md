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

`prefix-length.patch` raises a general protection fault when all 15 bytes of
the instruction length limit are prefixes.

`cpuid.patch` provides a fixed virtual CPU description for the application
profile. It reports vendor `Win32Wasmify`, maximum basic leaf 1, family 6,
one logical processor, and zero optional feature bits. Extended enumeration
ends at 0x80000000. Other leaves return zero. The results are independent of
the host CPU.

Other instruction semantics come from the pinned upstream Sail snapshot.

`restart.patch` corrects existing MOVS/STOS/CMPS and DIV/IDIV definitions
in the pinned model. The local corrections follow Intel SDM Vol. 2
(REP/REPE/REPNE, CMPS, DIV, IDIV) and the regression cases in
`tests/model_integration.rs`. Each repeated step commits one element.
Application-view wb passes the original scalar width (up to eight bytes)
to the platform. A store requires stable mappings until it completes.
This does not implement LOCK or cross-thread atomicity.

Apply `compare-flags.patch` after `restart.patch`. CMPS uses the ZF
computed by the current comparison for repetition and commits its arithmetic
flags only on normal completion. A later fault observes the flags from the
start of the instruction. The count and both indexes still advance for
each successful element.

`aligned-xmm.patch` extends the application-view store path to 16 bytes
and checks the alignment of aligned XMM moves. `scan.patch` adds SCAS to
the destination-only string path. SCAS reads ES:(E)DI or RDI and compares
the accumulator with memory. It shares CMPS's completion and restart rule.
The internal one-bit register `repeat_pending` is cleared on entry and set
only after a successful iteration requiring another step. It distinguishes
continued repetition from a completed jump to the same PC.
