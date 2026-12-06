import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
for (let iteration = 0; iteration < 2; iteration++) {
    const result = exports.wani_main();
    assert.equal(exports.callback_failure(), 0, "callback execution failed");
    assert.equal(result, 13);
}
console.log("Nested PE32/PE32+ callbacks passed twice with staged and generic returns.");
