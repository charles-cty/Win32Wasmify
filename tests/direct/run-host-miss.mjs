import assert from "node:assert/strict";
import { instantiate } from "../../tools/run-standard.mjs";

const runtime = instantiate(process.argv[2], { compiler: process.argv[3], model: process.argv[4], cache: process.argv[5] });
for (const value of [0n, 0x7fffffffffffffffn, 0xfffffffffffffff9n, 0xffffffffffffffffn]) {
    const actual = BigInt.asUintN(64, runtime.instance.exports.run(value, 7, 0));
    assert.equal(runtime.instance.exports.status(), 0);
    assert.equal(actual, BigInt.asUintN(64, value + 7n));
}
assert.equal(runtime.compilations, 1);
assert.equal(runtime.stats.requests, 1);
const slots = !process.env.W32W_DISABLE_SLOTS;
assert.equal(runtime.stats.hits, slots ? 0 : 3);
const warm = runtime.stats;
for (let i = 0n; i < 1000n; i++) assert.equal(runtime.instance.exports.run(i, 7, 0), i + 7n);
assert.deepEqual(runtime.stats, slots ? warm : { ...warm, probes: warm.probes + 1000, hits: warm.hits + 1000 });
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
for (const pe32 of [false, true]) {
    const check = (kind, expected, executable = false) => {
        const api = runtime.instance.exports;
        const ptr = api.probe(kind, pe32, executable);
        assert.ok(ptr);
        const actual = Array.from(new BigUint64Array(api.memory.buffer, ptr, 10), Number);
        assert.deepEqual(actual, expected, JSON.stringify({pe32, kind, actual, expected}));
    };
    const initial = [0, 125, 2, 0x30000, 0x40ffe, 165, 165, 0, 0, 0];
    const fetchFault = initial.with(7, 0x11000).with(8, 1).with(9, 1);
    check(0, fetchFault);
    check(0, initial.with(0, 2).with(1, 90), true);
    check(0, fetchFault);
    check(1, initial.with(0, 1));
    check(2, initial.with(0, 2).with(2, 0));
    check(3, initial.with(2, 1).with(3, 0x30001).with(4, 0x40fff).with(5, 49));
    check(4, initial.with(2, 1).with(4, 0x40fff).with(5, 125));
    check(5, initial.with(1, 0x12345678).with(7, 0x41000).with(8, 1));
    check(6, initial.with(2, 0).with(8, 2));
    check(7, initial.with(8, 2));
}
console.log(runtime.stats);
runtime.close();
