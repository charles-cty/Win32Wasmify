# Executable model archive

The archive stores readonly model data. The Rust encoder interns equal nodes
and strings. The Zig reader borrows embedded bytes and allocates no model-node
graph. All offsets, lengths, and counts are unsigned little-endian 32-bit
integers. The archive must be smaller than 4 GiB.

| Header offset | Field |
| --- | --- |
| 0 | Eight-byte magic `W32MODEL` |
| 8 | Format version, currently 1 |
| 12 | Root node offset |
| 16 | String table offset |
| 20 | String count |
| 24 | First node offset |

Each string-table entry contains a byte offset and length. String IDs follow
lexical byte order. Strings contain UTF-8 bytes without terminators. Object
keys use string IDs and follow the same order, permitting binary search.

| Node tag | Payload |
| --- | --- |
| 0 | Null |
| 1 | False |
| 2 | True |
| 3 | Signed i64, ZigZag encoded then unsigned LEB128 |
| 4 | Number stored as a string ID |
| 5 | String ID |
| 6 | Element count, then child node offsets |
| 7 | Field count, then pairs of key string ID and child node offset |

Children precede their parents. The reader rejects forward child offsets,
unsupported tags, invalid bounds, and unsupported versions. The root object
has an independent execution schema version, currently 2. The schema includes
constant model values produced during translation. Sail mathematical integer
literals use decimal strings within that schema and retain unbounded values.

The integration tests check both signed i64 extremes, unsigned u64 maximum,
Unicode and escapes, lexical key order, repeated children, invalid indices,
truncated headers, and unsupported versions. The runtime owns the embedded
archive for the lifetime of all borrowed nodes.

`stages.bin` uses the same binary container with its own schema, currently 1.
Its entries are keyed by decimal guest addresses. Each entry holds configuration
guards, instruction fetches, constant global writes, buffered log events, and
model frames with typed locals. Frame PCs are remapped to the optimized model
archive. Active frame instructions are preserved during constant evaluation so
a child call returns through the correct parent operation. The generated project
ships the model and staging archives as one build output.

Complete instruction functions are bound to both archives. The runtime checks
the immutable staging object against the embedded archive before replacing its
frames. Known configuration and late instruction fetches add guards to the
existing entry fields. Compile-time configuration candidates and unused source
window bytes are omitted from serialization. The staging schema stays at 1.
