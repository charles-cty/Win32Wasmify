//! Architectural entry profile. Instruction behavior remains in the model.
const std = @import("std");
const vm = @import("machine.zig");
const v = vm.values;
pub const X86 = struct {
    pub const Action = enum { proceed, redirect };
    pub const ImportHook = struct {
        context: *anyopaque,
        before: *const fn (*anyopaque, *vm.Machine, u64) v.Error!Action,
        after: *const fn (*anyopaque, u64) void,
    };
    machine: vm.Machine,
    imports: ?ImportHook = null,
    guest_instructions: u64 = 0,
    stages: ?v.Node = null,
    staged_instructions: u64 = 0,
    fallback_instructions: u64 = 0,

    pub fn init(allocator: std.mem.Allocator, data: []const u8, guest64: bool) !X86 {
        var self: X86 = .{ .machine = try vm.Machine.init(allocator, data) };
        errdefer self.machine.deinit();
        if (guest64) {
            try self.configure("set64bit", 1);
        } else {
            var arena = std.heap.ArenaAllocator.init(allocator);
            defer arena.deinit();
            const temporary = arena.allocator();
            const attributes = try temporary.alloc(v.Value, 6);
            for (attributes) |*entry| entry.* = try v.bitvector(temporary, 16, try v.scalar(temporary, 0xcf3));
            attributes[1] = try v.bitvector(temporary, 16, try v.scalar(temporary, 0xcfb));
            try self.machine.setRegister("seg_hidden_attrs", .{ .vector = attributes });
            const selectors = try temporary.alloc(v.Value, 6);
            for (selectors) |*entry| entry.* = try v.bitvector(temporary, 16, try v.scalar(temporary, 0x23));
            try self.machine.setRegister("seg_visibles", .{ .vector = selectors });
            const limits = try temporary.alloc(v.Value, 6);
            for (limits) |*entry| entry.* = try v.bitvector(temporary, 32, try v.scalar(temporary, 0xffffffff));
            try self.machine.setRegister("seg_hidden_limits", .{ .vector = limits });
        }
        try self.configure("app_view", 1);
        try self.configure("rflags", 2);
        return self;
    }

    pub fn deinit(self: *X86) void {
        self.machine.deinit();
    }

    pub fn configure(self: *X86, name: []const u8, value: u64) v.Error!void {
        var arena = std.heap.ArenaAllocator.init(self.machine.allocator);
        defer arena.deinit();
        _ = try self.machine.call("__SetConfig", &.{ .{ .string = name }, .{ .integer = try v.scalar(arena.allocator(), value) } });
    }

    pub fn pc(self: *const X86) v.Error!u64 {
        return self.machine.scalarRegister("rip");
    }

    pub fn threadBase(self: *X86, guest64: bool, address: u64) v.Error!void {
        var arena = std.heap.ArenaAllocator.init(self.machine.allocator);
        defer arena.deinit();
        const allocator = arena.allocator();
        const bases = try self.machine.register("seg_hidden_bases");
        const updated = try allocator.dupe(v.Value, bases.vector);
        updated[if (guest64) @as(usize, 5) else 4] = try v.bitvector(allocator, 64, try v.scalar(allocator, address));
        try self.machine.setRegister("seg_hidden_bases", .{ .vector = updated });
        if (guest64) {
            const msrs = try self.machine.register("msrs");
            const changed = try allocator.dupe(v.Value, msrs.vector);
            changed[2] = try v.bitvector(allocator, 64, try v.scalar(allocator, address));
            try self.machine.setRegister("msrs", .{ .vector = changed });
        }
    }

    pub fn step(self: *X86) v.Error!void {
        return self.stepAt(try self.pc());
    }

    pub fn stepAt(self: *X86, address: u64) v.Error!void {
        if (self.imports) |hook| if (try hook.before(hook.context, &self.machine, address) == .redirect) return;
        var resumed = false;
        if (self.stages) |entries| {
            var key: [24]u8 = undefined;
            const name = std.fmt.bufPrint(&key, "{d}", .{address}) catch unreachable;
            if (entries.object.get(name)) |entry| resumed = try self.machine.resumeStage(entry);
        }
        if (resumed) {
            self.staged_instructions += 1;
            self.guest_instructions += 1;
        } else {
            try self.executeGeneric();
        }
        if (self.imports) |hook| hook.after(hook.context, address);
    }

    pub fn stepGeneric(self: *X86) v.Error!void {
        const address = try self.pc();
        if (self.imports) |hook| if (try hook.before(hook.context, &self.machine, address) == .redirect) return;
        try self.executeGeneric();
        if (self.imports) |hook| hook.after(hook.context, address);
    }

    fn executeGeneric(self: *X86) v.Error!void {
        _ = try self.machine.call("x86_fetch_decode_execute", &.{.unit});
        self.fallback_instructions += 1;
        self.guest_instructions = std.math.add(u64, self.guest_instructions, 1) catch return error.Limit;
    }

    pub fn runUntil(self: *X86, stop: u64, budget: u64) v.Error!void {
        var remaining = budget;
        while (remaining > 0) : (remaining -= 1) {
            if (try self.pc() == stop) return;
            try self.step();
        }
        if (try self.pc() != stop) return error.Limit;
    }
};
