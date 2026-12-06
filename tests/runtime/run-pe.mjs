import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
for (let iteration = 0; iteration < 2; iteration++) {
    assert.equal(exports.wani_main(), Number(process.argv[3]));
    assert.equal(exports.translation_failure(), 0);
    assert.ok(exports.translation_staged() > 0n, "PE entry did not use instruction staging");
    assert.ok(exports.translation_compiled() > 0n, "PE execution did not call typed model functions");
    assert.ok(exports.translation_lowered() > 0n, "PE execution did not use complete typed instructions");
    assert.ok(exports.translation_promoted() > 0n, "PE execution did not retain typed register state");
    assert.ok(exports.translation_effects() > 0n, "PE execution did not use ordered model effects");
}
console.log(`PE-to-Zig-to-wasm32: returned ${process.argv[3]} twice`);
