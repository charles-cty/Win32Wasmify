import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
const { instance } = await WebAssembly.instantiate(await readFile(process.argv[2]));
for (const count of [0, 1, 2, 3, 4, 17, 1_000_003]) {
    for (const initial of [0, 0xfffffff1]) {
        let remaining = count;
        let value = initial;
        let pc = 0;
        while (remaining > 0) {
            value = (value + [7, 5, 11][pc]) >>> 0;
            remaining -= 1;
            pc = remaining % 3;
        }
        assert.equal(instance.exports.exercise(count, initial) >>> 0, value);
    }
}
console.log("Generated tail dispatch: known entries, unknown entries and million-transfer chain passed");
