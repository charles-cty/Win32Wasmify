import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const { exports } = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(process.argv[2])));
const cases = JSON.parse(readFileSync(process.argv[3], 'utf8'));
assert.equal(exports.mixedComparisons(), 1);
for (const test of cases) {
    assert.equal(exports.run(test.which, BigInt(test.left), BigInt(test.right), BigInt(test.offset)), test.status, JSON.stringify(test));
    const actual = test.outputs.map((_, index) => BigInt.asUintN(64, exports.result(index)).toString());
    assert.deepEqual(actual, test.outputs, JSON.stringify(test));
    if (test.memory) {
        assert.deepEqual(test.memory.map((_, index) => exports.memoryResult(index)), test.memory, JSON.stringify(test));
        assert.equal(BigInt.asUintN(64, exports.faultAddress()).toString(), test.fault_address, JSON.stringify(test));
        assert.equal(exports.faultCompleted(), test.fault_completed, JSON.stringify(test));
    }
}
console.log(`Fixed state operations agree with the reference model in ${cases.length} cases without work allocation.`);
