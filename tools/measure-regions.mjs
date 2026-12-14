// Run after test-regions.sh. Timings include guest startup and shutdown.
import { readFileSync } from "node:fs";
import { performance } from "node:perf_hooks";
import assert from "node:assert/strict";

const loop = process.argv.includes("--loop");
const repetitions = loop ? 1 : 100;
const suite = loop ? "loops" : "regions";
for (const width of [32,64]) {
    const variants = ["single","fused"].map(mode => {
        const data = readFileSync(`build/integration/${suite}/${width}-${mode}/zig-out/bin/program.wasm`);
        const miss = () => { throw new Error("Expected complete AOT coverage"); };
        const {exports: api} = new WebAssembly.Instance(new WebAssembly.Module(data), {
            wani_v6: { translate: miss, try_registered: miss },
        });
        function sample() {
            const start = performance.now();
            for (let i=0;i<repetitions;i++) assert.equal(api.wani_main(), loop ? 28678 : 13);
            const elapsed = performance.now()-start;
            assert.equal(api.translation_failure(),0);
            assert.equal(api.translation_model_steps(),loop ? 12291n : 5n);
            if (loop && mode === "fused") assert(api.translation_fused_steps() > 0n);
            else assert.equal(api.translation_fused_steps(),mode === "fused" ? 3n : 0n);
            return elapsed * 1000 / repetitions;
        }
        sample();
        return {mode, bytes:data.length, sample, timings:[]};
    });
    for (let i=0;i<21;i++) {
        for (const item of variants) item.timings.push(item.sample());
        variants.reverse();
    }
    for (const {mode,bytes,timings} of variants) {
        const sorted = timings.toSorted((a,b)=>a-b);
        console.log(JSON.stringify({width,mode,bytes,median_us:sorted[10],p95_us:sorted[19],samples_us:timings}));
    }
}
