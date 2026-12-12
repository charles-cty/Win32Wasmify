import assert from "node:assert/strict";
import { instantiate } from "../../tools/run-standard.mjs";

const runtime = instantiate(process.argv[2], { compiler: process.argv[3], model: process.argv[4], cache: process.argv[5] });
for (const value of [0n, 0x7fffffffffffffffn, 0xfffffffffffffff9n, 0xffffffffffffffffn]) {
    const actual = BigInt.asUintN(64, runtime.instance.exports.run(value, 7, 0));
    assert.equal(runtime.instance.exports.status(), 0);
    assert.equal(actual, BigInt.asUintN(64, value + 7n));
}
assert.equal(runtime.compilations, 1);
for (const value of [0n, 0x7fffffffffffffffn, 0xfffffffffffffff9n, 0xffffffffffffffffn]) {
    assert.equal(BigInt.asUintN(64, runtime.instance.exports.run(value, -3, 0)), BigInt.asUintN(64, value - 3n));
    assert.equal(runtime.instance.exports.status(), 0);
}
assert.equal(runtime.compilations, 2);
for (const value of [0n, 0x100000004n, 0xffffffffffffffffn]) {
    assert.equal(BigInt.asUintN(64, runtime.instance.exports.run(value, -3, 1)), BigInt.asUintN(32, value - 3n));
    assert.equal(runtime.instance.exports.status(), 0);
}
assert.equal(runtime.compilations, 2);
for (let iteration = 0; iteration < 8; iteration++) {
    assert.equal(BigInt.asUintN(64, runtime.instance.exports.run(0x100000004n, 7, 0)), 0x10000000bn);
    assert.equal(BigInt.asUintN(64, runtime.instance.exports.run(0x100000004n, -3, 0)), 0x100000001n);
}
assert.equal(runtime.compilations, 2);
assert.equal(runtime.instance.exports.run_fault(), 1);
assert.equal(runtime.instance.exports.run_fault(), 1);
assert.equal(runtime.compilations, 3);
assert.equal(BigInt.asUintN(64, runtime.instance.exports.run32(0x123400000004n)), 3n);
assert.equal(BigInt.asUintN(64, runtime.instance.exports.run(4n, 7, 0)), 11n);
assert.equal(runtime.compilations, 4);
console.log("Host compilation preserves inputs and memory faults, rejects stale bytes and supports overlapping instruction streams.");

const beforeBlock = runtime.compilations;
assert.equal(BigInt.asUintN(64, runtime.instance.exports.run_block(0xfffffffffffffff9n)), 9n);
assert.equal(runtime.compilations, beforeBlock + 1);
assert.equal(BigInt.asUintN(64, runtime.instance.exports.run_block(5n)), 21n);
assert.equal(runtime.compilations, beforeBlock + 1);
assert.equal(runtime.instance.exports.run_fninit(), 1);
assert.equal(runtime.instance.exports.run_fninit(), 1);
runtime.close();
