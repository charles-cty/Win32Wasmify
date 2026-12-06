const std = @import("std");
const model = @import("model.zig");
const vm = model.runtime;
const v = vm.values;
const abi = model.abi;
const X86 = model.cpu.X86;
const Frame = model.callback.Frame;
const Protection = struct { start: u32, length: u32, read: bool, write: bool, execute: bool };
const Case = struct { guest64: bool, base: u64, entry: u64, api: u64, continuation: u64, rounds: u64, depth: u64, code: []const u8, protections: []const Protection };
const images = [_][]const u8{ @embedFile("image32.mem"), @embedFile("image64.mem") };
const thunks = [_][]const u8{ @embedFile("api32.mem"), @embedFile("api64.mem") };
var failure_code: u32 = 0;
extern "wani_v5" fn stream_write(u32, u32, [*]const u8, u32, *u32) u32;

fn report(message: []const u8) v.Error!void {
    if (comptime @import("memory.zig").native64) {
        var transferred: u32 = 0;
        if (stream_write(1, 0, message.ptr, @intCast(message.len), &transferred) != 0 or transferred != message.len) return error.Capability;
    }
}

const Dispatcher = struct {
    cpu: *X86,
    case: Case,
    frames: std.ArrayList(Frame) = .empty,
    returning: bool = false,
    calls: u64 = 0,
    returns: u64 = 0,
    staged_returns: u64 = 0,
    before_return: u64 = 0,
    peak: usize = 0,

    fn deinit(self: *Dispatcher) void {
        for (self.frames.items) |*frame| frame.deinit();
        self.frames.deinit(self.cpu.machine.allocator);
    }
    fn hook(self: *Dispatcher) X86.ImportHook {
        return .{ .context = self, .before = before, .after = after };
    }
    fn before(context: *anyopaque, machine: *vm.Machine, address: u64) v.Error!X86.Action {
        const self: *Dispatcher = @ptrCast(@alignCast(context));
        if (address == self.case.continuation and self.frames.items.len != 0) {
            var frame = self.frames.pop().?;
            defer frame.deinit();
            const result = try frame.complete(machine);
            var arena = std.heap.ArenaAllocator.init(machine.allocator);
            defer arena.deinit();
            try abi.result(arena.allocator(), machine, self.case.guest64, .u32, result);
            self.returning = true;
            return .redirect;
        }
        if (address != self.case.api or !machine.memory.matches(address, self.case.code)) return .proceed;
        if (self.returning) {
            self.before_return = self.cpu.staged_instructions;
            return .proceed;
        }
        var arena = std.heap.ArenaAllocator.init(machine.allocator);
        defer arena.deinit();
        const arguments = try abi.arguments(arena.allocator(), machine, self.case.guest64, &.{ .pointer, .u32 });
        var frame = try Frame.begin(machine, self.case.guest64, self.case.continuation, arguments[0], &.{ 0x12345000, arguments[1], 0x31415926 });
        errdefer frame.deinit();
        try self.frames.append(machine.allocator, frame);
        self.peak = @max(self.peak, self.frames.items.len);
        self.calls += 1;
        return .redirect;
    }
    fn after(context: *anyopaque, address: u64) void {
        const self: *Dispatcher = @ptrCast(@alignCast(context));
        if (address == self.case.api and self.returning) {
            self.returning = false;
            self.returns += 1;
            if (self.cpu.staged_instructions != self.before_return) self.staged_returns += 1;
        }
    }
};

fn put(machine: *vm.Machine, address: u64, value: u64, length: usize) !void {
    var bytes: [8]u8 = undefined;
    std.mem.writeInt(u64, &bytes, value, .little);
    try machine.memory.write(address, bytes[0..length]);
}
fn run(allocator: v.Allocator, index: usize, staged: bool, rounds: u32, depth: u32) !void {
    try report(if (index == 0)
        (if (staged) "PE32 staged callbacks: start\n" else "PE32 generic callbacks: start\n")
    else
        (if (staged) "PE32+ staged callbacks: start\n" else "PE32+ generic callbacks: start\n"));
    const parsed = try std.json.parseFromSlice([]Case, allocator, @embedFile("cases.json"), .{});
    defer parsed.deinit();
    const case = parsed.value[index];
    var cpu = try X86.init(allocator, model.data, case.guest64);
    defer cpu.deinit();
    if (staged) cpu.stages = try v.object(try vm.model_data.root(model.stages), "entries");
    try cpu.machine.memory.map(case.base, images[index], .read_write);
    for (case.protections) |protection| try cpu.machine.memory.protect(case.base + protection.start, protection.length, .{ .read = protection.read, .write = protection.write, .execute = protection.execute });
    try cpu.machine.memory.map(case.api, thunks[index], .read_execute);
    const stack = try allocator.alloc(u8, 0x10000);
    defer allocator.free(stack);
    @memset(stack, 0);
    try cpu.machine.memory.map(0x70000000, stack, .read_write);
    const stop: u64 = 0x7ff00000;
    const stack_pointer: u64 = 0x70010000 - (if (case.guest64) @as(u64, 40) else 4);
    try put(&cpu.machine, stack_pointer, stop, if (case.guest64) 8 else 4);
    try put(&cpu.machine, case.rounds, rounds, 4);
    try put(&cpu.machine, case.depth, depth, 4);
    try cpu.configure("rip", case.entry);
    try cpu.configure("rsp", stack_pointer);
    var dispatcher: Dispatcher = .{ .cpu = &cpu, .case = case };
    defer dispatcher.deinit();
    cpu.imports = dispatcher.hook();
    try cpu.runUntil(stop, 1_000_000);
    if (try abi.register(&cpu.machine, "rax") != 13) return error.Assertion;
    const count = @as(u64, rounds) * (depth + 1);
    if (dispatcher.calls != count or dispatcher.returns != count or dispatcher.peak != depth + 1 or dispatcher.frames.items.len != 0 or dispatcher.returning) return error.Assertion;
    if (dispatcher.staged_returns != (if (staged) count else 0)) return error.Assertion;
    if (try abi.register(&cpu.machine, "rsp") != stack_pointer + (if (case.guest64) @as(u64, 8) else 4)) return error.Assertion;
    try report("Callback case passed.\n");
}

test "nested callbacks return to one executor with staged and generic API thunks" {
    for (0..2) |index| {
        try run(std.testing.allocator, index, true, 16, 4);
        try run(std.testing.allocator, index, true, 1, 8);
        try run(std.testing.allocator, index, false, 1, 1);
    }
}

test "model checkpoints restore architecture and keep guest memory side effects" {
    var cpu = try X86.init(std.testing.allocator, model.data, true);
    defer cpu.deinit();
    var other = try X86.init(std.testing.allocator, model.data, false);
    defer other.deinit();
    try cpu.configure("rax", 0xfedcba9876543210);
    try cpu.configure("rflags", 0x8d7);
    try cpu.machine.memory.map(0x10000, &.{ 1, 2, 3, 4 }, .read_write);
    var saved = try cpu.machine.checkpoint();
    defer saved.deinit();
    try cpu.configure("rax", 0x1234);
    try cpu.configure("rflags", 2);
    try cpu.threadBase(true, 0x31415926);
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const before_vector = try cpu.machine.register("zmms");
    const changed = try arena.allocator().dupe(v.Value, before_vector.vector);
    changed[3] = try v.bitvector(arena.allocator(), 512, try v.scalar(arena.allocator(), 0x91a2b3c4d5e6f708));
    try cpu.machine.setRegister("zmms", .{ .vector = changed });
    try cpu.machine.memory.write(0x10000, &.{0xa5});
    try std.testing.expectError(error.InvalidModel, other.machine.restoreCheckpoint(&saved));
    try cpu.machine.restoreCheckpoint(&saved);
    for (saved.registers) |entry| try std.testing.expect(v.equal(entry.value, try cpu.machine.global(entry.symbol)));
    var byte: [1]u8 = undefined;
    try cpu.machine.memory.readInto(0x10000, &byte, false);
    try std.testing.expectEqual(@as(u8, 0xa5), byte[0]);
}

export fn wani_main() i32 {
    failure_code = 0;
    const arch = @import("builtin").cpu.arch;
    const allocator = if (arch == .wasm32 or arch == .wasm64) std.heap.wasm_allocator else std.heap.page_allocator;
    for (0..2) |index| {
        run(allocator, index, true, 4, 4) catch |err| {
            failure_code = @intFromError(err);
            return -1;
        };
        run(allocator, index, false, 1, 1) catch |err| {
            failure_code = @intFromError(err);
            return -1;
        };
    }
    return 13;
}
export fn callback_failure() u32 {
    return failure_code;
}

test "callback return validates the ABI stack before restoring its caller" {
    for ([_]bool{ false, true }) |guest64| {
        var cpu = try X86.init(std.testing.allocator, model.data, guest64);
        defer cpu.deinit();
        const bytes = try std.testing.allocator.alloc(u8, 0x2000);
        defer std.testing.allocator.free(bytes);
        @memset(bytes, 0);
        try cpu.machine.memory.map(0x70000000, bytes, .read_write);
        try cpu.configure("rip", 0x50000000);
        try cpu.configure("rsp", 0x70001038);
        try cpu.configure("rax", 0xa5c39128);
        var frame = try Frame.begin(&cpu.machine, guest64, 0x50000800, 0x60001000, &.{ 0x12345000, 7, 0x31415926 });
        defer frame.deinit();
        try std.testing.expectEqual(@as(u64, if (guest64) 0x70000fd0 else 0x70000ff0), frame.return_stack);
        try cpu.configure("rip", frame.continuation);
        try cpu.configure("rsp", frame.return_stack + 4);
        try cpu.configure("rax", 0x7efed001);
        try std.testing.expectError(error.Capability, frame.complete(&cpu.machine));
        try std.testing.expectEqual(frame.continuation, try cpu.pc());
        try cpu.configure("rsp", frame.return_stack);
        try std.testing.expectEqual(@as(u64, 0x7efed001), try frame.complete(&cpu.machine));
        try std.testing.expectEqual(@as(u64, 0x50000000), try cpu.pc());
        try std.testing.expectEqual(@as(u64, 0x70001038), try abi.register(&cpu.machine, "rsp"));
        try std.testing.expectEqual(@as(u64, 0xa5c39128), try abi.register(&cpu.machine, "rax"));
    }
}
