import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
for (let iteration = 0; iteration < 2; iteration++) {
    assert.equal(exports.check_lowered(), Number(process.argv[3]));
}
console.log(`Complete instruction lowering: ${process.argv[3]} cases passed twice in wasm32`);
