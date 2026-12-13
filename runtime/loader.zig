//! Runtime DLL transactions share one executor and keep guest callbacks explicit.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const mem = @import("memory.zig");
const pe = @import("pe.zig");
const lookup = @import("lookup.zig");
const library = @import("library.zig");
const Frame = @import("callback.zig").Frame;
const profile = @import("profile.zig");
extern fn wani_pe_register_image(u64, u64, [*:0]const u16) u32;
extern fn wani_pe_unregister_image(u64) u32;

pub const Initial = struct { base: u64, entry: ?u64, tls_directory: ?u64 };
pub const Kind = enum { load, free, notification };
pub const Completion = struct { entry: u64, kind: Kind, value: u64, failure: ?u32 };
const LoadFlags = struct {
    const packaged = 0x4;
    const altered_search = 0x8;
    const dll_directory = 0x100;
    const application = 0x200;
    const default_directories = 0x1000;
    const search = 0x1f00;
    const new_image_capabilities = 0xe0f3;
    const known = 0xffff;
};
const State = enum { mapped, attaching, ready, detaching, unloaded };
const Id = usize;
const Module = struct {
    name: []const u8,
    base: u64,
    bytes: usize,
    entry: ?u64,
    tls_directory: ?u64,
    sdk: bool,
    pinned: bool,
    initial: bool = false,
    state: State,
    references: u32 = 0,
    initialized: u64 = 0,
    dependencies: std.ArrayList(Id) = .empty,
    image: ?pe.Image = null,
    tls_slot: ?usize = null,
    tls_base: u64 = 0,
    tls_bytes: usize = 0,
    registered: bool = false,
};
const Transaction = struct {
    kind: Kind,
    entry: u64,
    root: ?Id = null,
    created: std.ArrayList(Id) = .empty,
    order: std.ArrayList(Id) = .empty,
    cursor: usize = 0,
    mode: enum { attach, rollback, unload, notify } = .attach,
    phase: enum { start, tls, entry, done } = .start,
    tls_cursor: u64 = 0,
    tls_count: usize = 0,
    reason: u32 = 1,
    reserved: u64 = 0,
    notify_tls: bool = true,
    frame: ?Frame = null,
    returning_entry: bool = false,
    failure: ?u32 = null,

    fn deinit(self: *Transaction, allocator: v.Allocator) void {
        if (self.frame) |*frame| frame.deinit();
        self.created.deinit(allocator);
        self.order.deinit(allocator);
    }
};

pub const Manager = struct {
    allocator: v.Allocator,
    guest64: bool,
    thread_base: u64,
    continuation: u64,
    source: library.Source = .{},
    modules: std.ArrayList(Module) = .empty,
    views: std.ArrayList(lookup.Module) = .empty,
    transactions: std.ArrayList(Transaction) = .empty,
    dynamic_tls: @import("tls.zig").Process,
    fls: @import("fls.zig").Process = .{},
    tls_slots: [1024]bool = @splat(false),
    sequence: u64 = 0,
    callbacks: u64 = 0,
    dll_calls: u64 = 0,
    aliases: []const lookup.Alias = &.{},

    pub fn init(allocator: v.Allocator, guest64: bool, thread_base: u64, continuation: u64, registered: []const lookup.Module, initial: []const Initial) v.Error!Manager {
        var self: Manager = .{ .dynamic_tls = .{ .guest64 = guest64 }, .allocator = allocator, .guest64 = guest64, .thread_base = thread_base, .continuation = continuation };
        errdefer self.deinit();
        try self.dynamic_tls.attach(allocator, thread_base);
        var slots: usize = 0;
        for (registered) |loaded| {
            var entry: ?u64 = null;
            var tls: ?u64 = null;
            for (initial) |state| if (state.base == loaded.base) {
                entry = state.entry;
                tls = state.tls_directory;
                break;
            };
            if (tls != null) slots += 1;
            try self.modules.append(allocator, .{ .name = loaded.name, .base = loaded.base, .bytes = loaded.bytes, .entry = entry, .tls_directory = tls, .sdk = loaded.sdk, .pinned = true, .initial = true, .state = .ready });
            try self.registerImage(self.modules.items.len - 1);
        }
        if (slots > self.slotLimit()) return error.Limit;
        @memset(self.tls_slots[0..slots], true);
        try self.refresh();
        return self;
    }

    pub fn deinit(self: *Manager) void {
        self.fls.deinit(self.allocator);
        self.dynamic_tls.threads.deinit(self.allocator);
        for (self.transactions.items) |*transaction| transaction.deinit(self.allocator);
        self.transactions.deinit(self.allocator);
        for (self.modules.items) |*module| {
            if (comptime profile.uses_sdk) {
                if (module.registered and wani_pe_unregister_image(module.base) != 0) @trap();
            }
            if (module.image) |*image| image.deinit();
            module.dependencies.deinit(self.allocator);
            if (!module.initial) self.allocator.free(module.name);
        }
        self.modules.deinit(self.allocator);
        self.views.deinit(self.allocator);
    }

    pub fn registry(self: *Manager) lookup.Registry {
        return .{ .modules = self.views.items, .observer = .{ .context = self, .visit = observe }, .aliases = self.aliases, .directory = self.source.directory };
    }

    fn registerImage(self: *Manager, id: Id) v.Error!void {
        if (comptime !profile.uses_sdk) return;
        const module = &self.modules.items[id];
        if (module.sdk) return;
        const path = try self.registry().path(self.allocator, .{ .name = module.name, .base = module.base, .bytes = module.bytes, .sdk = module.sdk });
        defer self.allocator.free(path);
        const wide = std.unicode.utf8ToUtf16LeAllocZ(self.allocator, path) catch |failure| return switch (failure) {
            error.OutOfMemory => error.OutOfMemory,
            else => error.InvalidModel,
        };
        defer self.allocator.free(wide);
        if (wani_pe_register_image(module.base, module.bytes, wide.ptr) != 0) return error.Capability;
        module.registered = true;
    }

    pub fn initializeThread(self: *Manager, machine: *vm.Context, base: u64) v.Error!void {
        if (comptime !mem.native64) return error.Capability;
        for (self.modules.items) |module| {
            if (module.state != .ready or module.tls_directory == null) continue;
            const directory = module.tls_directory.?;
            const first = try self.readPointer(machine, directory);
            const last = try self.readPointer(machine, directory + self.width());
            const index = try self.readPointer(machine, directory + 2 * self.width());
            var scalar: [4]u8 = undefined;
            try machine.memory.readInto(index, &scalar, false);
            const slot = std.mem.readInt(u32, &scalar, .little);
            if (slot >= self.slotLimit() or last < first) return error.InvalidModel;
            try machine.memory.readInto(directory + 4 * self.width(), &scalar, false);
            const zero = std.mem.readInt(u32, &scalar, .little);
            const size = std.math.add(u64, last - first, zero) catch return error.Limit;
            if (size > 64 * 1024 * 1024) return error.Limit;
            const storage = try machine.memory.allocate(@intCast(@max(size, 1)), .read_write, !self.guest64);
            if (last != first) {
                const source: [*]const u8 = @ptrFromInt(first);
                try machine.memory.write(storage, source[0..@intCast(last - first)]);
            }
            try self.pointer(machine, base + 0x3000 + slot * self.width(), storage);
        }
    }

    fn observe(context: *anyopaque, initial: lookup.Module, current: lookup.Module) v.Error!void {
        const self: *Manager = @ptrCast(@alignCast(context));
        const owner = self.handle(initial.base) orelse return error.InvalidModel;
        const target = self.handle(current.base) orelse return error.InvalidModel;
        try self.dependency(owner, target);
    }

    fn refresh(self: *Manager) v.Error!void {
        self.views.clearRetainingCapacity();
        for (self.modules.items) |module| {
            if (module.state == .unloaded) continue;
            try self.views.append(self.allocator, .{ .name = module.name, .base = module.base, .bytes = module.bytes, .sdk = module.sdk });
        }
    }

    fn find(self: *const Manager, name: []const u8) ?Id {
        for (self.modules.items, 0..) |module, id| {
            if (module.state != .unloaded and std.ascii.eqlIgnoreCase(module.name, name)) return id;
        }
        return null;
    }

    fn handle(self: *const Manager, base: u64) ?Id {
        for (self.modules.items, 0..) |module, id| if (module.base == base and module.state != .unloaded) return id;
        return null;
    }

    pub fn canonical(allocator: v.Allocator, name: []const u8) v.Error![]const u8 {
        for (name) |byte| if (byte >= 128 or byte == '/' or byte == '\\' or byte == ':') return error.Capability;
        const extension = std.mem.indexOfScalar(u8, name, '.') == null;
        const result = try allocator.alloc(u8, name.len + if (extension) @as(usize, 4) else 0);
        for (name, 0..) |byte, index| result[index] = std.ascii.toLower(byte);
        if (extension) @memcpy(result[name.len..], ".dll");
        return result;
    }

    fn appendTransaction(self: *Manager, kind: Kind, entry: u64) v.Error!usize {
        if (self.transactions.items.len == 4096) return error.Limit;
        try self.transactions.append(self.allocator, .{ .kind = kind, .entry = entry });
        return self.transactions.items.len - 1;
    }

    pub fn retainHandle(self: *Manager, base: u64, pin: bool) v.Error!void {
        const id = self.handle(base) orelse return error.InvalidModel;
        const module = &self.modules.items[id];
        if (module.state == .detaching) return error.Capability;
        if (pin) module.pinned = true else module.references = std.math.add(u32, module.references, 1) catch return error.Limit;
    }

    fn rejectLoad(self: *Manager, transaction: usize, code: u32) void {
        self.transactions.items[transaction].failure = code;
        self.transactions.items[transaction].mode = .rollback;
    }

    pub fn load(self: *Manager, machine: *vm.Context, entry: u64, name: ?[]const u8, flags: u32, file: u64) v.Error!void {
        const transaction = try self.appendTransaction(.load, entry);
        if (file != 0 or flags & ~@as(u32, LoadFlags.known) != 0) return self.rejectLoad(transaction, 87);
        const requested = std.mem.trimEnd(u8, name orelse return self.rejectLoad(transaction, 87), " ");
        if (flags & LoadFlags.packaged != 0) return self.rejectLoad(transaction, 15700);
        if (requested.len == 0) return self.rejectLoad(transaction, 126);
        if (try self.registry().module(requested)) |loaded| {
            const id = self.handle(loaded.base).?;
            switch (self.modules.items[id].state) {
                .ready, .attaching => {},
                else => return error.Capability,
            }
            self.transactions.items[transaction].root = id;
            return;
        }
        // Resource-only mappings, signature policy and extended search modes
        // need distinct loading behavior for a new image.
        if (flags & LoadFlags.new_image_capabilities != 0) return error.Capability;
        const full_path = std.mem.indexOfAny(u8, requested, "/\\:") != null;
        if (flags & LoadFlags.dll_directory != 0 and !full_path) return self.rejectLoad(transaction, 87);
        if (flags & LoadFlags.search != 0 and flags & (LoadFlags.application | LoadFlags.default_directories) == 0 and !(flags & LoadFlags.dll_directory != 0 and full_path))
            return self.rejectLoad(transaction, 126);
        if (flags & LoadFlags.altered_search != 0 and !full_path) return error.Capability;
        if (full_path and lookup.relativePath(requested, lookup.system_directory) != null) return self.rejectLoad(transaction, 126);
        const relative = if (full_path) lookup.relativePath(requested, self.source.directory) orelse return error.Capability else requested;
        const normalized = try canonical(self.allocator, relative);
        defer self.allocator.free(normalized);
        const root = try self.obtain(machine, normalized, transaction);
        self.transactions.items[transaction].root = root;
        if (root != null) {
            var cursor: usize = 0;
            while (cursor < self.transactions.items[transaction].created.items.len) : (cursor += 1) {
                const id = self.transactions.items[transaction].created.items[cursor];
                const image = self.modules.items[id].image.?;
                const imports = image.imports(self.allocator) catch |failure| {
                    _ = try self.imageFailure(transaction, failure);
                    break;
                };
                defer self.allocator.free(imports);
                for (imports) |import| {
                    const dependency_name = try canonical(self.allocator, import.library);
                    defer self.allocator.free(dependency_name);
                    const target = (try self.obtain(machine, dependency_name, transaction)) orelse break;
                    try self.dependency(id, target);
                }
                if (self.transactions.items[transaction].failure != null) break;
            }
            if (self.transactions.items[transaction].failure == null) try self.prepare(machine, transaction);
            if (self.transactions.items[transaction].failure == null) try self.initializationOrder(transaction);
        }
        if (self.transactions.items[transaction].failure != null) {
            self.transactions.items[transaction].mode = .rollback;
            self.transactions.items[transaction].order.clearRetainingCapacity();
        }
    }

    fn imageFailure(self: *Manager, transaction: usize, failure: pe.Error) v.Error!?Id {
        switch (failure) {
            error.InvalidImage, error.WrongArchitecture => {
                self.transactions.items[transaction].failure = 193;
                return null;
            },
            error.UnsupportedImage, error.UnrelocatableImage => return error.Capability,
            else => return @errorCast(failure),
        }
    }

    fn obtain(self: *Manager, machine: *vm.Context, requested: []const u8, transaction: usize) v.Error!?Id {
        const name = if (self.find(requested) != null) requested else lookup.apiSetTarget(self.aliases, requested) orelse requested;
        if (self.find(name)) |id| {
            if (self.modules.items[id].state == .detaching) return error.Capability;
            return id;
        }
        if (self.modules.items.len == 65536) return error.Limit;
        const content = switch (try self.source.open(self.allocator, name)) {
            .content => |content| content,
            .failure => |code| {
                self.transactions.items[transaction].failure = code;
                return null;
            },
        };
        defer content.deinit(self.allocator);
        var image = pe.Image.parse(self.allocator, content.bytes, self.guest64, .{}) catch |failure| return self.imageFailure(transaction, failure);
        const id = self.modules.items.len;
        {
            var transferred = false;
            defer if (!transferred) image.deinit();
            if (!image.is_dll) return error.Capability;
            if (image.directory(14).bytes != 0) return error.Capability;
            const base = try self.place(&machine.memory, image.preferred, image.bytes.len);
            image.relocate(base) catch |failure| return self.imageFailure(transaction, failure);
            image.validateDelays() catch |failure| return self.imageFailure(transaction, failure);
            const owned_name = try self.allocator.dupe(u8, name);
            errdefer self.allocator.free(owned_name);
            try self.modules.append(self.allocator, .{ .name = owned_name, .base = base, .bytes = image.bytes.len, .entry = if (image.entry_rva == 0) null else base + image.entry_rva, .tls_directory = null, .sdk = false, .pinned = false, .state = .unloaded, .image = image });
            transferred = true;
        }
        try machine.memory.map(image.base, image.bytes, .read_write);
        self.modules.items[id].state = .mapped;
        try self.transactions.items[transaction].created.append(self.allocator, id);
        try self.registerImage(id);
        try self.refresh();
        return id;
    }

    fn initializationOrder(self: *Manager, transaction: usize) v.Error!void {
        const Visit = struct { id: Id, next: usize = 0 };
        const owned = try self.allocator.alloc(bool, self.modules.items.len);
        defer self.allocator.free(owned);
        @memset(owned, false);
        for (self.transactions.items[transaction].created.items) |id| owned[id] = true;
        const seen = try self.allocator.alloc(u8, self.modules.items.len);
        defer self.allocator.free(seen);
        @memset(seen, 0);
        var stack: std.ArrayList(Visit) = .empty;
        defer stack.deinit(self.allocator);
        for (self.transactions.items[transaction].created.items) |root| {
            if (seen[root] != 0) continue;
            seen[root] = 1;
            try stack.append(self.allocator, .{ .id = root });
            while (stack.items.len != 0) {
                const top = &stack.items[stack.items.len - 1];
                const edges = self.modules.items[top.id].dependencies.items;
                if (top.next == edges.len) {
                    const id = top.id;
                    seen[id] = 2;
                    try self.transactions.items[transaction].order.append(self.allocator, id);
                    _ = stack.pop();
                    continue;
                }
                const target = edges[top.next];
                top.next += 1;
                if (!owned[target] or seen[target] != 0) continue;
                seen[target] = 1;
                try stack.append(self.allocator, .{ .id = target });
            }
        }
    }

    fn dependency(self: *Manager, owner: Id, target: Id) v.Error!void {
        if (owner == target) return;
        for (self.modules.items[owner].dependencies.items) |existing| if (existing == target) return;
        try self.modules.items[owner].dependencies.append(self.allocator, target);
    }

    fn prepare(self: *Manager, machine: *vm.Context, transaction: usize) v.Error!void {
        for (self.transactions.items[transaction].created.items) |id| {
            const image = self.modules.items[id].image.?;
            const imports = image.imports(self.allocator) catch |failure| {
                _ = try self.imageFailure(transaction, failure);
                return;
            };
            defer self.allocator.free(imports);
            for (imports) |import| {
                const target = (try self.registry().module(import.library)) orelse return error.InvalidModel;
                const result = try self.registry().resolve(&machine.memory, self.allocator, target, import.symbol);
                const address = switch (result) {
                    .found => |address| address,
                    .missing => |failure| {
                        self.transactions.items[transaction].failure = @intFromEnum(failure);
                        return;
                    },
                };
                try self.pointer(machine, image.base + import.iat, address);
                for (self.modules.items, 0..) |module, target_id| {
                    if (module.state != .unloaded and address >= module.base and address - module.base < module.bytes) {
                        try self.dependency(id, target_id);
                        break;
                    }
                }
            }
        }
        for (self.transactions.items[transaction].created.items) |id| {
            const image = self.modules.items[id].image.?;
            const tls = image.tls() catch |failure| {
                _ = try self.imageFailure(transaction, failure);
                return;
            };
            if (tls) |tls_| {
                var slot: usize = 0;
                while (slot < self.slotLimit() and self.tls_slots[slot]) : (slot += 1) {}
                if (slot == self.slotLimit()) return error.Limit;
                const bytes = try self.allocator.alloc(u8, @max(tls_.template.len, 1));
                defer self.allocator.free(bytes);
                @memset(bytes, 0);
                if (tls_.template.len != 0) try machine.memory.readInto(tls_.template_address, bytes[0..tls_.template.len], false);
                const base = try self.place(&machine.memory, 0, bytes.len);
                try machine.memory.map(base, bytes, .read_write);
                self.modules.items[id].tls_base = base;
                self.modules.items[id].tls_bytes = bytes.len;
                self.modules.items[id].tls_slot = slot;
                self.modules.items[id].tls_directory = tls_.directory;
                self.tls_slots[slot] = true;
                try self.pointer(machine, self.thread_base + 0x3000 + slot * self.width(), base);
                var index: [4]u8 = undefined;
                std.mem.writeInt(u32, &index, @intCast(slot), .little);
                try machine.memory.write(tls_.index, &index);
            }
        }
        for (self.transactions.items[transaction].created.items) |id| {
            const image = self.modules.items[id].image.?;
            for (image.protections) |protection| try machine.memory.protect(image.base + protection.rva, protection.length, protection.permissions);
            self.modules.items[id].image.?.deinit();
            self.modules.items[id].image = null;
        }
    }

    fn width(self: *const Manager) usize {
        return if (self.guest64) 8 else 4;
    }

    fn slotLimit(self: *const Manager) usize {
        return 0x1000 / self.width();
    }

    fn pointer(self: *const Manager, machine: *vm.Context, address: u64, value: u64) v.Error!void {
        if (!self.guest64 and value > std.math.maxInt(u32)) return error.Capability;
        var bytes: [8]u8 = undefined;
        std.mem.writeInt(u64, &bytes, value, .little);
        try machine.memory.write(address, bytes[0..self.width()]);
    }

    fn readPointer(self: *const Manager, machine: *vm.Context, address: u64) v.Error!u64 {
        var bytes: [8]u8 = @splat(0);
        try machine.memory.readInto(address, bytes[0..self.width()], false);
        return std.mem.readInt(u64, &bytes, .little);
    }

    fn available(self: *const Manager, memory: *mem.Memory, base: u64, bytes: usize) bool {
        const limit: u64 = if (self.guest64) 0x800000000000 else 0x100000000;
        if (base == 0 or base % 0x10000 != 0 or base >= limit or bytes > limit - base) return false;
        if (mem.native64 and base < 0x10010000) return false;
        if (comptime mem.native64) return memory.available(base, bytes);
        const rounded = std.mem.alignForward(u64, base + bytes, 0x10000);
        for (memory.mappings.items) |mapping| {
            const end = std.mem.alignForward(u64, mapping.end, 0x10000);
            if (base < end and mapping.start < rounded) return false;
        }
        return true;
    }

    fn place(self: *const Manager, memory: *mem.Memory, preferred: u64, bytes: usize) v.Error!u64 {
        if (self.available(memory, preferred, bytes)) return preferred;
        var base: u64 = if (self.guest64) 0x200000000 else 0x50000000;
        const limit: u64 = if (self.guest64) 0x800000000000 else 0x100000000;
        while (base < limit and bytes <= limit - base) {
            if (self.available(memory, base, bytes)) return base;
            var next = base + 0x10000;
            for (memory.mappings.items) |mapping| {
                if (base < mapping.end and mapping.start < base + bytes) next = @max(next, std.mem.alignForward(u64, mapping.end, 0x10000));
            }
            base = next;
        }
        return error.Limit;
    }

    fn retained(self: *Manager) v.Error![]bool {
        const kept = try self.allocator.alloc(bool, self.modules.items.len);
        errdefer self.allocator.free(kept);
        @memset(kept, false);
        var work: std.ArrayList(Id) = .empty;
        defer work.deinit(self.allocator);
        for (self.modules.items, 0..) |module, id| {
            if (module.state != .unloaded and (module.pinned or module.references != 0)) try work.append(self.allocator, id);
        }
        for (self.transactions.items) |transaction| {
            if (transaction.kind == .load and transaction.mode == .attach) {
                if (transaction.root) |root| try work.append(self.allocator, root);
            }
            // A module still executing detach may call FreeLibrary for a
            // separate load reference. Its own imports remain valid until
            // that callback returns, even if the nested free releases a root.
            if (transaction.frame != null and transaction.cursor < transaction.order.items.len) {
                const active = transaction.order.items[transaction.cursor];
                for (self.modules.items[active].dependencies.items) |target| try work.append(self.allocator, target);
            }
        }
        while (work.pop()) |id| {
            if (kept[id]) continue;
            kept[id] = true;
            for (self.modules.items[id].dependencies.items) |target| try work.append(self.allocator, target);
        }
        return kept;
    }

    fn reverseInitialization(self: *Manager, order: []Id) void {
        std.mem.sort(Id, order, self, struct {
            fn before(manager: *Manager, a: Id, b: Id) bool {
                return manager.modules.items[a].initialized > manager.modules.items[b].initialized;
            }
        }.before);
    }

    pub fn free(self: *Manager, entry: u64, base: u64) v.Error!void {
        const transaction = try self.appendTransaction(.free, entry);
        self.transactions.items[transaction].mode = .unload;
        self.transactions.items[transaction].reason = 0;
        const id = self.handle(base) orelse {
            self.transactions.items[transaction].failure = 126;
            return;
        };
        if (self.modules.items[id].pinned) {
            if (self.modules.items[id].references != 0) self.modules.items[id].references -= 1;
            return;
        }
        if (self.modules.items[id].state != .ready or self.modules.items[id].references == 0) return error.Capability;
        self.modules.items[id].references -= 1;
        const kept = try self.retained();
        defer self.allocator.free(kept);
        for (self.modules.items, 0..) |module, candidate| {
            if (module.state == .ready and !kept[candidate]) try self.transactions.items[transaction].order.append(self.allocator, candidate);
        }
        self.reverseInitialization(self.transactions.items[transaction].order.items);
        for (self.transactions.items[transaction].order.items) |candidate| self.modules.items[candidate].state = .detaching;
    }

    pub fn notify(self: *Manager, entry: u64, reason: u32, reserved: u64, tls: bool) v.Error!void {
        const transaction = try self.appendTransaction(.notification, entry);
        self.transactions.items[transaction].mode = .notify;
        self.transactions.items[transaction].reason = reason;
        self.transactions.items[transaction].reserved = reserved;
        self.transactions.items[transaction].notify_tls = tls;
        for (self.modules.items, 0..) |module, id| {
            if (!module.initial and module.state == .ready) try self.transactions.items[transaction].order.append(self.allocator, id);
        }
        self.reverseInitialization(self.transactions.items[transaction].order.items);
    }

    pub fn accepts(self: *const Manager, address: u64) bool {
        return address == self.continuation and self.transactions.items.len != 0 and self.transactions.items[self.transactions.items.len - 1].frame != null;
    }

    pub fn returned(self: *Manager, machine: *vm.Context) v.Error!void {
        const index = self.transactions.items.len - 1;
        var frame = self.transactions.items[index].frame orelse return error.InvalidModel;
        self.transactions.items[index].frame = null;
        defer frame.deinit();
        const result = try frame.complete(machine);
        if (self.transactions.items[index].returning_entry) {
            self.dll_calls += 1;
            if (self.transactions.items[index].mode == .attach and @as(u32, @truncate(result)) == 0) try self.rollback(index);
        } else self.callbacks += 1;
    }

    fn rollback(self: *Manager, transaction: usize) v.Error!void {
        const failed = self.transactions.items[transaction].order.items[self.transactions.items[transaction].cursor];
        self.transactions.items[transaction].mode = .rollback;
        self.transactions.items[transaction].failure = 1114;
        self.modules.items[failed].references = 0;
        const kept = try self.retained();
        defer self.allocator.free(kept);
        if (kept[failed]) return error.Capability;
        const prefix = self.transactions.items[transaction].cursor + 1;
        self.transactions.items[transaction].order.items.len = prefix;
        std.mem.reverse(Id, self.transactions.items[transaction].order.items);
        var count: usize = 0;
        for (self.transactions.items[transaction].order.items) |id| {
            if (kept[id]) continue;
            self.transactions.items[transaction].order.items[count] = id;
            self.modules.items[id].state = .detaching;
            count += 1;
        }
        self.transactions.items[transaction].order.items.len = count;
        self.transactions.items[transaction].cursor = 0;
        self.transactions.items[transaction].phase = .start;
        self.transactions.items[transaction].reason = 0;
    }

    pub fn advance(self: *Manager, machine: *vm.Context) v.Error!?Completion {
        const index = self.transactions.items.len - 1;
        while (true) {
            if (self.transactions.items[index].cursor == self.transactions.items[index].order.items.len) {
                if (self.transactions.items[index].mode == .unload and self.transactions.items[index].failure == null) {
                    const kept = try self.retained();
                    defer self.allocator.free(kept);
                    const previous = self.transactions.items[index].order.items.len;
                    for (self.modules.items, 0..) |module, id| {
                        if (module.state != .ready or kept[id]) continue;
                        try self.transactions.items[index].order.append(self.allocator, id);
                        self.modules.items[id].state = .detaching;
                    }
                    if (self.transactions.items[index].order.items.len != previous) {
                        self.reverseInitialization(self.transactions.items[index].order.items[previous..]);
                        continue;
                    }
                }
                break;
            }
            const transaction = &self.transactions.items[index];
            const id = transaction.order.items[transaction.cursor];
            const module = self.modules.items[id];
            if (transaction.mode == .notify and module.state == .unloaded) {
                transaction.cursor += 1;
                transaction.phase = .start;
                continue;
            }
            switch (transaction.phase) {
                .start => {
                    if (transaction.mode == .attach) self.modules.items[id].state = .attaching;
                    transaction.tls_cursor = if (transaction.notify_tls and module.tls_directory != null) try self.readPointer(machine, module.tls_directory.? + 3 * self.width()) else 0;
                    transaction.tls_count = 0;
                    transaction.phase = .tls;
                },
                .tls => {
                    if (transaction.tls_cursor == 0) {
                        transaction.phase = .entry;
                        continue;
                    }
                    if (transaction.tls_count == 1_000_000) return error.Limit;
                    const target = try self.readPointer(machine, transaction.tls_cursor);
                    if (target == 0) {
                        transaction.phase = .entry;
                        continue;
                    }
                    transaction.tls_cursor = std.math.add(u64, transaction.tls_cursor, self.width()) catch return error.MemoryFault;
                    transaction.tls_count += 1;
                    transaction.returning_entry = false;
                    transaction.frame = try Frame.begin(machine, self.guest64, self.continuation, target, &.{ module.base, transaction.reason, 0 });
                    return null;
                },
                .entry => {
                    transaction.phase = .done;
                    if (module.entry) |entry| {
                        transaction.returning_entry = true;
                        transaction.frame = try Frame.begin(machine, self.guest64, self.continuation, entry, &.{ module.base, transaction.reason, transaction.reserved });
                        return null;
                    }
                },
                .done => {
                    if (transaction.mode == .attach) {
                        self.modules.items[id].state = .ready;
                        self.sequence += 1;
                        self.modules.items[id].initialized = self.sequence;
                    }
                    transaction.cursor += 1;
                    transaction.phase = .start;
                },
            }
        }
        return try self.finish(machine, index);
    }

    fn release(self: *Manager, machine: *vm.Context, id: Id) v.Error!void {
        const module = &self.modules.items[id];
        if (module.tls_slot) |slot| {
            try self.pointer(machine, self.thread_base + 0x3000 + slot * self.width(), 0);
            try machine.memory.unmap(module.tls_base, module.tls_bytes);
            self.tls_slots[slot] = false;
            module.tls_slot = null;
        }
        if (comptime profile.uses_sdk) {
            if (module.registered) {
                if (wani_pe_unregister_image(module.base) != 0) return error.InvalidModel;
                module.registered = false;
            }
        }
        try machine.memory.unmap(module.base, module.bytes);
        if (module.image) |*image| image.deinit();
        module.image = null;
        module.state = .unloaded;
    }

    fn finish(self: *Manager, machine: *vm.Context, index: usize) v.Error!Completion {
        const transaction = &self.transactions.items[index];
        var result: u64 = if (transaction.failure == null) 1 else 0;
        switch (transaction.mode) {
            .attach => {
                const root = transaction.root orelse return error.InvalidModel;
                self.modules.items[root].references = std.math.add(u32, self.modules.items[root].references, 1) catch return error.Limit;
                result = self.modules.items[root].base;
            },
            .rollback => {
                const kept = try self.retained();
                defer self.allocator.free(kept);
                for (transaction.created.items) |id| {
                    if (kept[id] and self.modules.items[id].state != .ready) return error.Capability;
                    if (!kept[id]) try self.release(machine, id);
                }
            },
            .unload => for (transaction.order.items) |id| try self.release(machine, id),
            .notify => {},
        }
        try self.refresh();
        const completion: Completion = .{ .entry = transaction.entry, .kind = transaction.kind, .value = result, .failure = transaction.failure };
        var completed = self.transactions.pop().?;
        completed.deinit(self.allocator);
        return completion;
    }
};
