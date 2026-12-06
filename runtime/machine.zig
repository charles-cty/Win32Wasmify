//! The execution machine is typed state and compiled model functions.
pub const values = @import("support.zig");
pub const Error = values.Error;
pub const Machine = @import("semantics.zig").Context;
