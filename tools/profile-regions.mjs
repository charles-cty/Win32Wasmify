// Collect a single unfused standard32 run. Observed edges only affect hints.
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createHash } from "node:crypto";
import { instantiate } from "./run-standard.mjs";

const [dir, threshold, output] = process.argv.slice(2);
if (!dir || !output || !/^[1-9][0-9]*$/.test(threshold)) {
    throw new Error("Usage: node tools/profile-regions.mjs PROJECT MIN_TRANSITIONS NEW_HINTS.json");
}
const minimum = BigInt(threshold);
const report = JSON.parse(readFileSync(join(dir, "translation.json")));
if (report.budget.fuse || report.fused_regions) throw new Error("Collect counts without --fuse-regions");
const index = readFileSync(join(dir, "dispatch.bin"));
const header = JSON.parse(readFileSync(join(dir, "guest-map.jsonl"), "utf8").split("\n", 1)[0]);
const image = header.origin.images[0];
const base = BigInt(image.base);
const wasm = join(dir, "zig-out/bin/program.wasm");
const runtime = instantiate(wasm, {
    compiler: process.env.W32W_COMPILER ?? "target/release/win32wasmify",
    model: process.env.W32W_MODEL ?? "build/model/x86.ir",
    cache: join(dir, "profile-cache"),
});
try {
    const api = runtime.instance.exports;
    const count = api.w32w_dispatch_profile;
    if (!count) throw new Error("Build the standard32 project with -Dprofile-dispatch=true");
    const result = api.wani_main() >>> 0;
    if (api.translation_failure() !== 0) throw new Error("Guest execution failed");
    const rows = [];
    for (let i = 0; i < index.length / 20; i++) {
        const pc = index.readBigUInt64LE(i * 20);
        if (BigInt.asUintN(64, count(i, 0)) !== pc) throw new Error("Dispatch index differs from Wasm");
        const rva = pc - base;
        rows.push({
            pc: "0x" + pc.toString(16),
            rva: rva >= 0n && rva < BigInt(image.length) ? Number(rva) : null,
            attempts: BigInt.asUintN(64, count(i, 1)).toString(),
            consecutive: BigInt.asUintN(64, count(i, 2)).toString(),
        });
    }
    const regions = [];
    let group = [];
    for (const [i, row] of rows.entries()) {
        if (row.rva === null) continue;
        group.push(row.rva);
        if (group.length < 8 && BigInt(row.consecutive) >= minimum &&
            rows[i+1]?.rva != null && (BigInt(row.pc) >> 12n) === (BigInt(rows[i+1].pc) >> 12n)) continue;
        if (group.length >= 2) regions.push(group);
        group = [];
    }
    const profile = {
        schema: 1, image, result, minimum: threshold, rows, host: runtime.stats,
        wasmSha256: createHash("sha256").update(readFileSync(wasm)).digest("hex"),
        retired: api.translation_retired().toString(), modelSteps: api.translation_model_steps().toString(),
    };
    writeFileSync(join(dir, "dispatch-profile.json"), JSON.stringify(profile, null, 2) + "\n");
    // An empty regions array currently requests unrestricted fusion.
    if (!regions.length) throw new Error("No hot adjacent entries. Leave fusion disabled.");
    writeFileSync(output, JSON.stringify({ regions }, null, 2) + "\n", {flag:"wx"});
} finally {
    runtime.close();
}
