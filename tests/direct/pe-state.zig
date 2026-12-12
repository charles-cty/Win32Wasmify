pub const rt = @import("support.zig");
pub const registers = .{ .rsp = "rsp", .rax = "rax", .rcx = "rcx", .rip = "rip" };
pub const Context = rt.Context(struct {
    rsp: u64 = 0x21000,
    rax: u64 = 0,
    rcx: u64 = 0,
    rip: u64 = 0,
    g3: u64 = 0,
    g4: bool = false,
    g5: u64 = 0,
});
