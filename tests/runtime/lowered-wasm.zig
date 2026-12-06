const std = @import("std");
const model = @import("model");
const fixture = @import("fixture");
const vm = model.runtime;
const v = vm.values;

fn check() !u32 {
    try @import("staged.zig").checkChains(std.heap.wasm_allocator);
    const expected = try vm.model_data.root(fixture.data);
    var iterator = expected.object.iterator();
    var checked: u32 = 0;
    while (iterator.next()) |case| {
        var arena = std.heap.ArenaAllocator.init(std.heap.wasm_allocator);
        defer arena.deinit();
        const guest64 = (try v.object(case.value_ptr.*, "guest64")).bool;
        var cpu = try @import("staged.zig").setup(std.heap.wasm_allocator, case.value_ptr.*, guest64);
        defer cpu.deinit();
        try cpu.step();
        const lowered = (try v.object(case.value_ptr.*, "lowered")).bool;
        if (cpu.machine.lowered_instructions != @as(u64, if (lowered) 1 else 0)) return error.IncorrectPath;
        var registers = (try v.object(case.value_ptr.*, "globals")).object.iterator();
        while (registers.next()) |register| {
            const symbol = try std.fmt.parseInt(u32, register.key_ptr.*, 10);
            const wanted = try v.literal(arena.allocator(), register.value_ptr.*);
            if (!v.equal(try cpu.machine.global(symbol), wanted)) return error.IncorrectState;
        }
        const bytes = try cpu.machine.memory.read(arena.allocator(), 0x200f8, 8, false);
        const stack = try v.items(try v.object(case.value_ptr.*, "stack"));
        for (bytes, 0..) |byte, index| if (byte != try v.natural(try stack.at(index))) return error.IncorrectState;
        const messages = try v.items(try v.object(case.value_ptr.*, "events"));
        var count: usize = 0;
        for (cpu.machine.events.items) |event| if (event == .log) {
            if (count >= messages.len or !std.mem.eql(u8, try v.text(try messages.at(count)), event.log)) return error.IncorrectTrace;
            count += 1;
        };
        if (messages.len != count) return error.IncorrectTrace;
        checked += 1;
    }
    return checked;
}

export fn check_lowered() u32 {
    return check() catch 0;
}
