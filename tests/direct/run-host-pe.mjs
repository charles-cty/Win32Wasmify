import assert from "node:assert/strict";
import { instantiate } from "../../tools/run-standard.mjs";

const runtime = instantiate(process.argv[2], { compiler: process.argv[3], model: process.argv[4], cache: process.argv[5] });
for (let iteration = 0; iteration < 2; iteration++) {
    assert.equal(runtime.instance.exports.wani_main(), Number(process.argv[6] ?? 13));
    assert.equal(runtime.instance.exports.translation_failure(), 0);
}
console.log(`Host-compiled PE returned 13 twice; ${runtime.compilations} runtime code modules.`);

runtime.close();
