import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
const failed = process.argv[3] === "fail";
for (let iteration = 0; iteration < 2; iteration++) {
    assert.equal(exports.wani_main(), failed ? -1073741502 : 13);
    assert.equal(exports.translation_failure(), 0);
    assert.equal(exports.translation_loader_status(), failed ? 0xc0000142n : 0n);
    assert.equal(exports.translation_dll_calls(), failed ? 2n : 6n);
    assert.equal(exports.translation_tls_callbacks(), failed ? 2n : 4n);
    assert.ok(exports.translation_lowered() > 0n);
    assert.ok(exports.translation_effects() > 0n);
}
console.log(`DLL lifecycle: ${failed ? "static attach failure" : "thread and process detach"} passed twice`);
