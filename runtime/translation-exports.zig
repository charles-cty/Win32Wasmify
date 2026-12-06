const contract = @import("translation.zig");
const model = @import("semantics.zig");

export fn w32w_current_pc(context: *const model.Context) u64 {
    return @field(context.state, model.registers.rip);
}

export fn w32w_application_abi() u64 {
    return contract.applicationAbi();
}

export fn w32w_reserve(bytes: usize, alignment: usize) usize {
    return contract.reserve(bytes, alignment);
}
