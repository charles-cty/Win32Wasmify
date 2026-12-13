import assert from "node:assert/strict";
import { instantiate } from "../../tools/run-standard.mjs";

const runtime = instantiate(process.argv[2], { compiler: process.argv[4], model: process.argv[5], cache: process.argv[6] });
const { exports } = runtime.instance;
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
    } else if (process.argv[3] === "shutdown-return" || process.argv[3] === "shutdown-exit") {
        assert.equal(exports.translation_tls_callbacks(), 4n);
        assert.equal(exports.translation_dll_calls(), process.argv[3] === "shutdown-return" ? 6n : 4n);
    }
}
console.log(`Compiled loader: ${process.argv[3]} returned 13 twice`);

runtime.close();
