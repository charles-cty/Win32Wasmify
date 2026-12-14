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

// Slots are stable for the lifetime of this Store. Publication follows ABI
// validation, relocation and module initialization.
export fn w32w_register_slot(context: *model.Context, pc: u64, slot: u32) void {
    contract.register(context, pc, slot);
}
