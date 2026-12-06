import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
for (let iteration = 0; iteration < 2; iteration++) {
    assert.equal(exports.run(1), 17);
    assert.equal(exports.run(0), 41);
}
console.log("Typed model branches and mathematical integers passed in Wasm.");
