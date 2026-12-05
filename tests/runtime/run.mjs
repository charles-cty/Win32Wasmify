import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
let checkedStartupBudget = false;
function prepare(code, rax = 0n) {
    assert.equal(exports.initialize(), 0);
    if (!checkedStartupBudget) {
        assert.ok(exports.memory.buffer.byteLength <= 32 * 1024 * 1024, "model startup exceeds the validation memory budget");
        checkedStartupBudget = true;
    }
    assert.equal(exports.configure(0, 1n), 0);
    assert.equal(exports.configure(1, 1n), 0);
    assert.equal(exports.configure(2, 0x10000n), 0);
    assert.equal(exports.configure(3, BigInt.asIntN(64, rax)), 0);
    assert.equal(exports.configure(4, 0x20100n), 0);
    assert.equal(exports.configure(5, 2n), 0);
    assert.equal(exports.map_code(code), 0);
}

prepare(0);
for (let index = 0; index < 4; index++) assert.equal(exports.step(), 0);
assert.equal(exports.register(0), 0x10007n);
assert.equal(exports.register(1), 0x5an);
exports.destroy();

prepare(1);
for (const pc of [0x10005n, 0x10006n, 0x1000an, 0x1000bn, 0x1000cn, 0x1000en]) {
    assert.equal(exports.step(), 0);
    assert.equal(exports.register(0), pc);
}
assert.equal(exports.register(0), 0x1000en);
assert.equal(exports.register(1), 0x1005an);
assert.equal(exports.register(2), 0x20100n);
exports.destroy();

for (const [input, result, flags] of [
    [0xffffffffffffffffn, 0n, 0x57],
    [0x7fffffffffffffffn, 0x8000000000000000n, 0x896],
]) {
    prepare(2, input);
    assert.equal(exports.step(), 0);
    assert.equal(BigInt.asUintN(64, exports.register(1)), result);
    assert.equal(exports.flags(), flags);
    exports.destroy();
}
prepare(3);
assert.equal(exports.step(), 2);
exports.destroy();
prepare(4);
assert.equal(exports.step(), 3);
exports.destroy();
console.log("Generic Zig wasm32: decoder, overlapping streams, guest stack, arithmetic and fault distinctions passed");
