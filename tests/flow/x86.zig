const model = @import("semantics.zig");
const Error = @import("support.zig").Error;

pub const X86 = struct {
    machine: model.Context = .{},
    generic_calls: u32 = 0,
    recover_fault: bool = false,

    pub fn pc(self: *const X86) Error!u64 {
        return self.machine.pc;
    }

    pub fn step(self: *X86) Error!void {
        self.generic_calls += 1;
        _ = try model.advance(&self.machine);
    }

    pub fn stepKnown(self: *X86, address: u64, instruction: model.Unit, offset: u32) Error!void {
        const expected: u32 = switch (address) {
            16 => 5,
            17, 32 => 0,
            33 => 13,
            else => return error.Capability,
        };
        if (offset != expected or self.machine.pc != address) return error.Capability;
        if (!try instruction(&self.machine)) try self.step();
    }

    pub fn dispatchFailure(self: *X86, failure: Error, address: u64) Error!void {
        if (address != self.machine.pc) return error.Capability;
        if (self.recover_fault and failure == error.MemoryFault) {
            self.machine.handled_faults += 1;
            self.machine.fault_at = null;
            // A handler redirects execution to an unknown address. The outer
            // loop must refresh PC before selecting the next entry.
            self.machine.pc = 99;
            return;
        }
        return failure;
    }
};
