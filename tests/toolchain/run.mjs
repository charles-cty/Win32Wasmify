import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
assert.equal(exports.pointer_width(), 32);

function expected(count, input) {
    let value = input >>> 0;
    for (let remaining = count; remaining > 0; remaining -= 1) {
        value = remaining % 2 === 0 ? (value + 7) >>> 0 : (value ^ 0x5a) >>> 0;
    }
    return value;
}

let assertions = 2;
for (const count of [0, 1, 2, 3, 16, 17, 1_000_001]) {
    for (const input of [0, 1, 0x7fffffff, 0xfffffff9, 0xffffffff]) {
        const result = expected(count, input);
        assert.equal(exports.blocks(count, input) >>> 0, result);
        assert.equal(exports.region(count, input) >>> 0, result);
        assertions += 2;
    }
}
console.log(`Zig/C wasm32 integration: ${assertions} assertions passed`);
