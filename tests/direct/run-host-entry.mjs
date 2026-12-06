import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
assert.equal(exports.exceptions(), 1);
for (const value of [0n, 0x7fffffffffffffffn, 0xfffffffffffffff9n, 0xffffffffffffffffn]) {
    const actual = BigInt.asUintN(64, exports.run(value));
    assert.equal(exports.status(), 0);
    assert.equal(actual, BigInt.asUintN(64, value + 7n));
}
console.log("Host-specialized instruction preserves dynamic inputs in Wasm.");
