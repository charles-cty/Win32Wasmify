import assert from "node:assert/strict";
import { instantiate } from "../../tools/run-standard.mjs";

const [application, compiler, model, cache] = process.argv.slice(2);
const runtime = instantiate(application, { compiler, model, cache });
try {
    const exports = runtime.instance.exports;
    for (let iteration = 0; iteration < 2; ++iteration) {
        const result = exports.wani_main();
        assert.equal(exports.translation_failure(), 0,
            `runtime failure at ${exports.translation_pc().toString(16)}`);
        assert.equal(result, 13,
            `exception ${exports.translation_exception_code().toString(16)} at ${exports.translation_exception_address().toString(16)}, parameter ${exports.translation_exception_parameter().toString(16)}`);
    }
    console.log("Guest execution returned 13 twice.");
} finally {
    runtime.close();
}
