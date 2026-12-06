import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
for (let iteration = 0; iteration < 2; iteration++) {
    assert.equal(exports.wani_main(), 13);
    assert.equal(exports.translation_failure(), 0);
    assert.equal(exports.translation_loader_status(), 0n);
    if (process.argv[3] === "lifecycle") {
        assert.equal(exports.translation_tls_callbacks(), 4n);
        assert.equal(exports.translation_dll_calls(), 6n);
    } else if (process.argv[3] === "dynamic") {
        assert(exports.translation_tls_callbacks() > 0n);
        assert(exports.translation_dll_calls() > 0n);
        assert(exports.translation_imports() > 0n);
    }
}
console.log(`Compiled loader: ${process.argv[3]} returned 13 twice`);
