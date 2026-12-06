//! Entry ABI for host-compiled instruction modules.
const model = @import("semantics.zig");
const runtime = @import("support.zig");
const contract = @import("translation.zig");

export fn w32w_code_abi() u64 {
    return contract.fingerprint();
}

export fn w32w_code_enter(ctx: *model.Context, address: u64) u32 {
    const accepted = model.execute(ctx, address) catch |failure| return runtime.modelStatus(failure) + 2;
    return if (accepted) 0 else 1;
}

export fn w32w_code_count() u32 {
    return model.entry_addresses.len;
}

export fn w32w_code_address(index: u32) u64 {
    return model.entry_addresses[index];
}
