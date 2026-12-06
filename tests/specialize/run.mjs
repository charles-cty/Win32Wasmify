import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const module = await WebAssembly.compile(await readFile(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = await WebAssembly.instantiate(module);
const cases = JSON.parse(await readFile(process.argv[3], "utf8"));

function expected(operation, width, a, b, flags) {
    const bits = BigInt(width);
    const mask = (1n << bits) - 1n;
    const raw = operation === "add" ? a + b : a - b;
    const result = raw & mask;
    const carry = operation === "add" ? raw > mask : a < b;
    const signBit = 1n << (bits - 1n);
    const signed = x => x < signBit ? x : x - (1n << bits);
    const signedRaw = operation === "add" ? signed(a) + signed(b) : signed(a) - signed(b);
    const overflow = signedRaw < -signBit || signedRaw >= signBit;
    const auxiliary = ((a ^ b ^ result) & 16n) !== 0n;
    let parity = true;
    for (let byte = Number(result & 255n); byte; byte &= byte - 1) parity = !parity;
    const flagValue = (flags & ~0x8d5n)
        | BigInt(carry) | (BigInt(parity) << 2n) | (BigInt(auxiliary) << 4n)
        | (BigInt(result === 0n) << 6n) | (BigInt((result & signBit) !== 0n) << 7n)
        | (BigInt(overflow) << 11n);
    return [result, flagValue, 0n];
}

function execute(name, width, inputs, outputCount, inputWidths) {
    const parameters = inputs.map((value, index) => (inputWidths?.[index] ?? (index < 2 ? width : 32)) === 64 ? BigInt(value) : Number(value));
    return Array.from({ length: outputCount }, (_, index) => {
        const result = exports[`${name}_result_${index}`](...parameters);
        return typeof result === "bigint" ? BigInt.asUintN(64, result) : BigInt(result >>> 0);
    });
}

let assertions = 0;
for (const test of cases) {
    const actual = execute(test.name, test.width, test.inputs, test.expected.length, test.input_bits);
    assert.deepEqual(actual, test.expected.map(BigInt), JSON.stringify(test));
    assertions++;
    if (test.operation) {
        assert.deepEqual(actual, expected(test.operation, test.width, ...test.inputs.map(BigInt)));
        assertions++;
    } else if (test.shift) {
        const [value, flags] = test.inputs.map(BigInt);
        const count = BigInt(test.count);
        const left = test.shift === "sal_shl_spec_64";
        const result = BigInt.asUintN(64, left ? value << count : value >> count);
        assert.equal(actual[0], result);
        if (count === 0n) {
            assert.equal(actual[1], flags);
            assert.equal(actual[2], 0n);
        } else {
            const carry = ((value >> (left ? 64n - count : count - 1n)) & 1n) !== 0n;
            let parity = true;
            for (let byte = Number(result & 255n); byte; byte &= byte - 1) parity = !parity;
            const sign = (result >> 63n) !== 0n;
            const overflow = left ? (sign !== carry) : (value >> 63n) !== 0n;
            const mask = count === 1n ? 0x8c5n : 0xc5n;
            const updated = (flags & ~mask) | BigInt(carry) | (BigInt(parity) << 2n)
                | (BigInt(result === 0n) << 6n) | (BigInt(sign) << 7n)
                | (count === 1n ? BigInt(overflow) << 11n : 0n);
            assert.equal(actual[1], updated);
            assert.equal(actual[2], count === 1n ? 0x10n : 0x810n);
        }
        assertions++;
    } else if (!test.reference_only) {
        const input = BigInt(test.inputs[0]);
        const signed = BigInt.asIntN(64, input);
        const independent = {
            quotient: BigInt.asUintN(64, -signed),
            remainder: BigInt.asUintN(64, signed % -7n),
            arithmetic_shift: BigInt.asUintN(64, signed >> 100n),
            negative_slice: (signed >> 4n) & 255n,
        }[test.name];
        assert.equal(actual[0], independent);
        assertions++;
    }
}

if (cases.some(test => test.operation)) {
    for (const operation of ["add", "sub"]) {
        for (let a = 0; a < 256; a++) {
            for (let b = 0; b < 256; b++) {
                const flags = ((a << 24) | (b << 16) | 0x8d7) >>> 0;
                assert.deepEqual(
                    execute(`gpr_${operation}_spec_1`, 8, [a, b, flags], 3),
                    expected(operation, 8, BigInt(a), BigInt(b), BigInt(flags)),
                );
                assertions++;
            }
        }
    }
}
console.log(`Generated Zig wasm32: ${assertions} comparisons passed`);
