import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
for (let iteration = 0; iteration < 2; iteration++) {
    assert.equal(exports.check_compiled(), Number(process.argv[3]));
}
console.log(`Typed model calls: ${process.argv[3]} cases passed twice in standard wasm32`);
