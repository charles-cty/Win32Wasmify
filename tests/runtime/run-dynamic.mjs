import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
const expected = BigInt(process.argv[3] ?? 18);
for (let iteration = 0; iteration < 2; iteration++) {
    const result = exports.wani_main();
    assert.equal(result, 13, `Guest failed: ${exports.translation_failure()}`);
    assert.equal(exports.translation_failure(), 0);
    assert.equal(exports.translation_tls_callbacks(), expected);
    assert.equal(exports.translation_dll_calls(), BigInt(process.argv[4] ?? 18));
    assert.ok(exports.translation_fallback() > 0n, "Runtime DLL instructions did not enter the generic model");
    assert.ok(exports.translation_staged() > 0n, "The initial image did not use staging");
    assert.ok(exports.translation_imports() > 0n, "The loader API bridge was not used");
}
console.log("Runtime DLL loading, TLS, references, rollback and guest calls passed twice.");
