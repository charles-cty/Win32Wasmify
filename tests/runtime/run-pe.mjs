import assert from "node:assert/strict";
import { instantiate } from "../../tools/run-standard.mjs";
const runtime = instantiate(process.argv[2], { compiler: process.argv[5], model: process.argv[6], cache: process.argv[7] });
const { exports } = runtime.instance;
const requireHost = process.argv[8] === "--require-host";
let firstRunModules;
for (let iteration = 0; iteration < 2; iteration++) {
    assert.equal(exports.wani_main() >>> 0, Number(process.argv[3]) >>> 0);
    if (requireHost) {
        assert(runtime.compilations > 0);
        firstRunModules ??= runtime.compilations;
        assert.equal(runtime.compilations, firstRunModules);
    } else if (process.argv[8] === "--aot-only") {
        assert.equal(runtime.compilations, 0);
    } else if (process.argv[8]) {
        assert.equal(exports.translation_exception_code(), BigInt(process.argv[8]));
        assert.equal(exports.translation_imports(), 0n);
    }
    if (process.argv[9]) assert.equal(runtime.compilations, Number(process.argv[9]));
    assert.equal(exports.translation_failure(), 0);
    assert.equal(exports.translation_tls_callbacks(), BigInt(process.argv[4] ?? 0));
}
console.log(`PE-to-Zig-to-wasm32: returned ${process.argv[3]} twice`);

runtime.close();
