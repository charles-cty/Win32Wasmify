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
    model_steps: u64 = 0,
    fused_steps: u64 = 0,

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
    pub noinline fn stepRegion(self: *X86, address: *u64, unit: *const fn (*model.Context, *const rt.Site) callconv(.c) u32, offset: u32, stop: u64, remaining: *u64) rt.Error!void {
        if (self.imports != null or model.trace_enabled) return self.stepKnown(address.*, unit, offset);
        var site = rt.Site.init(address.*, @embedFile("sites.bin"), offset);
        var progress: rt.RegionProgress = .{ .pc = address.*, .stop = stop, .available = remaining.* + 1 };
        site.progress = &progress;
        const status = unit(&self.machine, &site);
        // First attempt was charged by flow. complete counts one success.
        remaining.* -= progress.attempted -| 1;
        address.* = progress.pc;
        self.fused_steps += progress.completed -| 1;
        // The region planner excludes repeat prefixes. All earlier steps retired.
        const prior = progress.completed -| @as(u64, @intFromBool(status == 0));
        self.model_steps += prior;
        self.guest_instructions += prior;
        try self.complete(address.*, rt.entryResult(status));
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
        self.model_steps += 1;
        if (@field(self.machine.state, model.registers.repeat_pending) == 0) self.guest_instructions += 1;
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
