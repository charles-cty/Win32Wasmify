//! CPU profile and dispatch into compiled Sail functions.
const std = @import("std");
const model = @import("semantics.zig");
const rt = @import("support.zig");
pub const X86 = struct {
    pub const Action = enum { proceed, redirect };
    pub const ImportHook = struct {
        context: *anyopaque,
        before: *const fn (*anyopaque, *model.Context, u64) rt.Error!Action,
        after: *const fn (*anyopaque, u64) void,
    };
    pub const FaultHook = struct {
        context: *anyopaque,
        dispatch: *const fn (*anyopaque, *model.Context, rt.Error, u64) rt.Error!void,
    };
    machine: model.Context,
    imports: ?ImportHook = null,
    faults: ?FaultHook = null,
    guest_instructions: u64 = 0,

    pub fn init(allocator: std.mem.Allocator) !X86 {
        var self: X86 = .{ .machine = model.Context.init(allocator) };
        errdefer self.machine.deinit();
        try model.initialize(&self.machine);
        return self;
    }
    pub fn deinit(self: *X86) void {
        self.machine.deinit();
    }
    pub fn configure(self: *X86, field: []const u8, value: u64) rt.Error!void {
        try self.machine.setScalarRegister(field, value);
    }
    pub fn pc(self: *const X86) rt.Error!u64 {
        return @field(self.machine.state, model.registers.rip);
    }
    pub fn threadBase(self: *X86, guest64: bool, address: u64) rt.Error!void {
        @field(self.machine.state, model.registers.seg_hidden_bases)[if (guest64) @as(usize, 5) else 4] = address;
        if (guest64) @field(self.machine.state, model.registers.msrs)[2] = address;
    }
    fn begin(self: *X86, address: u64) rt.Error!bool {
        if (self.imports) |hook| if (try hook.before(hook.context, &self.machine, address) == .redirect) return false;
        // The SDK record owns floating state between instructions, including
        // changes made by a callback whose integer checkpoint was restored.
        @field(self.machine.state, model.registers.x87_control) = @intCast(self.machine.floating.x87_control);
        @field(self.machine.state, model.registers.x87_status) = @intCast(self.machine.floating.x87_status);
        return true;
    }
    pub fn step(self: *X86) rt.Error!void {
        const address = try self.pc();
        if (try self.begin(address)) try self.complete(address, false);
    }

    pub fn dispatchFailure(self: *X86, failure: rt.Error, address: u64) rt.Error!void {
        if (failure != error.MemoryFault and failure != error.ArchitecturalFault) return failure;
        if (self.faults) |hook| return hook.dispatch(hook.context, &self.machine, failure, address);
        return failure;
    }
    pub noinline fn stepKnown(self: *X86, address: u64, unit: *const fn (*model.Context, *const rt.Site) callconv(.c) u32, offset: u32) rt.Error!void {
        const site = rt.Site.init(address, @embedFile("sites.bin"), offset);
        if (try self.begin(address)) try self.complete(address, rt.entryResult(unit(&self.machine, &site)));
    }
    fn complete(self: *X86, address: u64, result: rt.Error!bool) rt.Error!void {
        const known = result catch |failure| {
            try rt.commit(&self.machine, false);
            return failure;
        };
        if (!known) @import("translation.zig").resolve(&self.machine, address) catch |failure| {
            try rt.commit(&self.machine, false);
            return failure;
        };
        self.machine.checkException() catch |failure| {
            try rt.commit(&self.machine, false);
            return failure;
        };
        try rt.commit(&self.machine, false);
        self.machine.floating.x87_control = @field(self.machine.state, model.registers.x87_control);
        self.machine.floating.x87_status = @field(self.machine.state, model.registers.x87_status);
        self.guest_instructions += 1;
        if (self.imports) |hook| hook.after(hook.context, address);
    }
    pub fn runUntil(self: *X86, stop: u64, budget: u64) rt.Error!void {
        var remaining = budget;
        while (remaining != 0) : (remaining -= 1) {
            if (try self.pc() == stop) return;
            try self.step();
        }
        if (try self.pc() != stop) return error.Limit;
    }
};
