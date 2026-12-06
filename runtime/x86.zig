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
    machine: model.Context,
    imports: ?ImportHook = null,
    guest_instructions: u64 = 0,

    pub fn init(allocator: std.mem.Allocator, guest64: bool) !X86 {
        var self: X86 = .{ .machine = model.Context.init(allocator) };
        errdefer self.machine.deinit();
        try model.initialize(&self.machine);
        if (guest64) {
            try self.configure("set64bit", 1);
        } else {
            const attributes = &@field(self.machine.state, model.registers.seg_hidden_attrs);
            @memset(attributes, 0xcf3);
            attributes[1] = 0xcfb;
            @memset(&@field(self.machine.state, model.registers.seg_visibles), 0x23);
            @memset(&@field(self.machine.state, model.registers.seg_hidden_limits), 0xffffffff);
        }
        try self.configure("app_view", 1);
        try self.configure("rflags", 2);
        return self;
    }
    pub fn deinit(self: *X86) void {
        self.machine.deinit();
    }
    pub fn configure(self: *X86, field: []const u8, value: u64) rt.Error!void {
        try model.functions.__SetConfig(&self.machine, field, try rt.coerce(rt.Integer, &self.machine, value));
        try rt.commit(&self.machine, false);
    }
    pub fn pc(self: *const X86) rt.Error!u64 {
        return @field(self.machine.state, model.registers.rip);
    }
    pub fn threadBase(self: *X86, guest64: bool, address: u64) rt.Error!void {
        @field(self.machine.state, model.registers.seg_hidden_bases)[if (guest64) @as(usize, 5) else 4] = address;
        if (guest64) @field(self.machine.state, model.registers.msrs)[2] = address;
    }
    pub fn step(self: *X86) rt.Error!void {
        return self.stepAt(try self.pc());
    }
    pub fn stepAt(self: *X86, address: u64) rt.Error!void {
        if (self.imports) |hook| if (try hook.before(hook.context, &self.machine, address) == .redirect) return;
        const known = model.execute(&self.machine, address) catch |failure| {
            try rt.commit(&self.machine, false);
            return failure;
        };
        if (!known) model.functions.x86_fetch_decode_execute(&self.machine, {}) catch |failure| {
            try rt.commit(&self.machine, false);
            return failure;
        };
        self.machine.checkException() catch |failure| {
            try rt.commit(&self.machine, false);
            return failure;
        };
        try rt.commit(&self.machine, false);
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
