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
