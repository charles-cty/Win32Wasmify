//! FLS indices belong to the process; values belong to an executor thread.
//! Callers hold the loader lock, including while invoking cleanup callbacks.
const std = @import("std");
const v = @import("support.zig");

pub const limit = 4080;
pub const Result = struct { value: u64, last_error: ?u32 = null };
const invalid: Result = .{ .value = 0, .last_error = 87 };
const Thread = struct { teb: u64, values: []u64 };

pub const Process = struct {
    callbacks: [limit]?u64 = @splat(null),
    freeing: std.StaticBitSet(limit) = .initEmpty(),
    threads: std.ArrayList(Thread) = .empty,

    pub fn deinit(self: *Process, allocator: v.Allocator) void {
        for (self.threads.items) |thread| allocator.free(thread.values);
        self.threads.deinit(allocator);
    }

    fn find(self: *const Process, teb: u64) ?usize {
        for (self.threads.items, 0..) |thread, index| if (thread.teb == teb) return index;
        return null;
    }

    fn ensure(self: *Process, allocator: v.Allocator, teb: u64) v.Error!usize {
        if (self.find(teb)) |index| return index;
        const values = try allocator.alloc(u64, limit);
        errdefer allocator.free(values);
        @memset(values, 0);
        try self.threads.append(allocator, .{ .teb = teb, .values = values });
        return self.threads.items.len - 1;
    }

    pub fn allocate(self: *Process, allocator: v.Allocator, teb: u64, callback: u64) v.Error!Result {
        _ = self.ensure(allocator, teb) catch |failure| {
            if (failure == error.OutOfMemory) return .{ .value = 0xffffffff, .last_error = 8 };
            return failure;
        };
        for (1..limit) |index| if (self.callbacks[index] == null) {
            self.callbacks[index] = callback;
            return .{ .value = index };
        };
        return .{ .value = 0xffffffff, .last_error = 8 };
    }

    // Windows get/set validate the range without requiring an allocated index.
    pub fn get(self: *const Process, teb: u64, index: u64) Result {
        if (index == 0 or index >= limit) return invalid;
        const thread = self.find(teb) orelse return .{ .value = 0, .last_error = 0 };
        return .{ .value = self.threads.items[thread].values[@intCast(index)], .last_error = 0 };
    }

    pub fn set(self: *Process, allocator: v.Allocator, teb: u64, index: u64, value: u64) v.Error!Result {
        if (index == 0 or index >= limit) return invalid;
        const thread = self.ensure(allocator, teb) catch |failure| {
            if (failure == error.OutOfMemory) return .{ .value = 0, .last_error = 8 };
            return failure;
        };
        self.threads.items[thread].values[@intCast(index)] = value;
        return .{ .value = 1 };
    }

    pub fn free(self: *Process, bridge: anytype, requested: u64) v.Error!Result {
        if (requested == 0 or requested >= limit) return invalid;
        const index: usize = @intCast(requested);
        const callback = self.callbacks[index] orelse return invalid;
        if (self.freeing.isSet(index)) return invalid;
        self.freeing.set(index);
        defer self.freeing.unset(index);
        // A callback can restore a value; Windows repeats free callbacks until
        // all values are empty. Each invocation sees its value already cleared.
        while (true) {
            var found = false;
            var thread: usize = 0;
            while (thread < self.threads.items.len) : (thread += 1) {
                const value = self.threads.items[thread].values[index];
                if (value == 0) continue;
                self.threads.items[thread].values[index] = 0;
                found = true;
                if (callback != 0) _ = try bridge.runCallback(callback, &.{value}, &.{0});
            }
            if (!found) break;
        }
        self.callbacks[index] = null;
        return .{ .value = 1 };
    }

    pub fn cleanup(self: *Process, allocator: v.Allocator, teb: u64, caller: anytype) v.Error!void {
        if (self.find(teb) == null) return;
        for (1..limit) |index| {
            const thread = self.find(teb) orelse return error.InvalidModel;
            const value = self.threads.items[thread].values[index];
            if (value == 0) continue;
            // Thread exit callbacks can read their current value. A value set
            // again by that callback is cleared after this one invocation.
            if (self.callbacks[index]) |callback| if (callback != 0) try caller.invoke(callback, value);
            const current = self.find(teb) orelse return error.InvalidModel;
            self.threads.items[current].values[index] = 0;
        }
        const thread = self.threads.swapRemove(self.find(teb).?);
        allocator.free(thread.values);
    }
};
