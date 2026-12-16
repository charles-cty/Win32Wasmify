// Run after tools/test-regions.sh. Exercise a repeated instruction under
// different admission, grouping, prediction and cache histories.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { instantiate } from "./run-standard.mjs";

const compiler = process.env.W32W_COMPILER ?? "target/release/win32wasmify";
const model = "build/model/x86.ir";
const root = mkdtempSync("build/perturb-");
const fields = ["failure", "pc", "fault_address", "exception_code", "exception_address",
    "exception_parameter", "imports", "tls_callbacks", "dll_calls", "loader_status", "model_steps", "retired"];
function observe(api) {
    const status = api.wani_main();
    const state = Object.fromEntries(fields.map(key => [key, api["translation_" + key]().toString()]));
    assert.equal(status, 13);
    assert.equal(state.failure, "0");
    assert.equal(state.model_steps, "8");
    assert.equal(state.retired, "7");
    return {status, ...state};
}
try {
    for (const width of [32,64]) {
        const baseline = `build/integration/regions/${width}-scan`;
        const image = join(root, `scan${width}.exe`);
        const original = readFileSync(`build/fixtures/image${width}.exe`);
        const pe = original.readUInt32LE(60);
        const entry = original.readUInt32LE(pe + 40);
        const section = original.indexOf(".text\0", pe);
        const start = original.readUInt32LE(section+20) + entry - original.readUInt32LE(section+12);
        const code = Buffer.from("680d0d0000" + (width===64 ? "48" : "") + "89e7b902000000b80d000000f3ae5ac3","hex");
        code.copy(original,start);
        writeFileSync(image, original);
        const hints = join(root, "misleading.json");
        // Predict the final RET immediately after the first PUSH, and suggest
        // an interior byte as an extra entry. Neither changes the actual PC.
        writeFileSync(hints, JSON.stringify({entries:[entry+1], regions:[[entry, entry+code.length-1]]}));
        let expected;
        for (const [name, args, predict] of [
            ["reference", [], true],
            ["zero", ["--aot-entries","0"], false],
            ["one", ["--aot-entries","1","--hints",hints], true],
            ["split", ["--unit-entries","1","--hints",hints], true],
        ]) {
            const dir = name==="reference" ? baseline : join(root, width+"-"+name);
            if (name!=="reference") {
                execFileSync(compiler, ["emit-pe", model, image, dir, "standard32", ...args], {stdio:"inherit"});
                execFileSync("zig", ["build","--build-file",join(dir,"build.zig"),"-j2","-Dregions="+predict], {stdio:"inherit"});
            }
            const cache = join(root, width+"-"+name+"-cache");
            for (const restart of [false,true]) {
                const host = instantiate(join(dir,"zig-out/bin/program.wasm"),{compiler,model,cache});
                try {
                    const first = observe(host.instance.exports);
                    expected ??= first;
                    assert.deepEqual(first,expected);
                    const initial = host.stats;
                    assert.deepEqual(observe(host.instance.exports),expected);
                    assert.deepEqual(host.stats,initial);
                    if (name==="zero" || name==="one") {
                        assert(initial.requests>0);
                        assert.equal(initial[restart?"cacheHits":"compiled"],initial.requests);
                    } else assert.equal(initial.requests,0);
                    console.log(JSON.stringify({width,name,restart,...first,...initial}));
                } finally { host.close(); }
            }
        }
    }
} finally {
    rmSync(root,{recursive:true,force:true});
}
