import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
assert.equal(exports.validate(), 0);
console.log("Compiled Sail decoder checks passed in standard Wasm.");
