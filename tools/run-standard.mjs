import { readFileSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { Worker } from "node:worker_threads";

function unsigned(bytes, cursor) {
    let result = 0, shift = 0;
    while (true) {
        const byte = bytes[cursor.offset++];
        result += (byte & 127) * 2 ** shift;
        if (byte < 128) return result;
        shift += 7;
        if (shift > 53) throw new Error("Dynamic module limit exceeds the host address range");
    }
}

function layout(module) {
    const sections = WebAssembly.Module.customSections(module, "dylink.0");
    if (sections.length !== 1) throw new Error("Code module needs one dynamic-link header");
    const bytes = new Uint8Array(sections[0]);
    const cursor = { offset: 0 };
    while (cursor.offset < bytes.length) {
        const kind = bytes[cursor.offset++];
        const length = unsigned(bytes, cursor);
        const end = cursor.offset + length;
        if (kind === 1) return {
            memoryBytes: unsigned(bytes, cursor), memoryAlignment: unsigned(bytes, cursor),
            tableElements: unsigned(bytes, cursor), tableAlignment: unsigned(bytes, cursor),
        };
        cursor.offset = end;
    }
    throw new Error("Code module omits its dynamic allocation requirements");
}

export function instantiate(application, { compiler, model, cache }) {
    const modules = new Map();
    const control = new Int32Array(new SharedArrayBuffer(8));
    const output = new Uint8Array(new SharedArrayBuffer(1024 * 1024));
    const service = new Worker(new URL("./compiler-worker.mjs", import.meta.url), { execArgv: [], workerData: { compiler, model, cache, control: control.buffer, output: output.buffer } });
    service.unref();
    let instance;
    let compilations = 0;
    const loadedModules = [];
    const publications = [];
    const digest = data => createHash("sha256").update(data).digest("hex");
    const stats = { probes: 0, hits: 0, requests: 0, requestBytes: 0, snapshotBytes: 0, loaded: 0, cacheHits: 0, compiled: 0 };
    const try_registered = (context, pc) => {
        stats.probes++;
        const address = BigInt.asUintN(64, pc);
        const entries = modules.get(address);
        if (entries) {
            for (let index = entries.length - 1; index >= 0; --index) {
                const status = entries[index].exports.w32w_code_enter(context, address);
                if (status !== 1) {
                    stats.hits++;
                    return status;
                }
            }
        }
        return 1;
    };
    const translate = (context, request, length) => {
        const memory = instance.exports.memory;
        const table = instance.exports.__indirect_function_table;
        const text = Buffer.from(new Uint8Array(memory.buffer, request, length)).toString("utf8");
        const description = JSON.parse(text);
        stats.requests++;
        stats.requestBytes += length;
        stats.snapshotBytes += description.code_length;
        if (BigInt(description.abi) !== BigInt.asUintN(64, instance.exports.w32w_application_abi())) throw new Error("Application request ABI mismatch");
        const address = BigInt(description.address);
        if (legacy) {
            const status = try_registered(context, address);
            if (status !== 1) return status;
        }
        Atomics.store(control, 0, 0);
        service.postMessage({ request: text });
        if (Atomics.wait(control, 0, 0, 300000) === "timed-out") throw new Error("Host compiler deadline exceeded");
        const reply = new TextDecoder().decode(output.subarray(0, Atomics.load(control, 1)));
        if (Atomics.load(control, 0) !== 1) throw new Error(reply);
        const response = JSON.parse(reply);
        if (response.error) throw new Error(response.error);
        const binary = readFileSync(response.module);
        const module = new WebAssembly.Module(binary);
        const allocation = layout(module);
        const dataBase = instance.exports.w32w_reserve(Math.max(1, allocation.memoryBytes), 2 ** allocation.memoryAlignment);
        if (dataBase === 0) throw new Error("Cannot allocate code-module data");
        const alignment = 2 ** allocation.tableAlignment;
        const tableBase = Math.ceil(table.length / alignment) * alignment;
        table.grow(tableBase + allocation.tableElements - table.length);
        const code = new WebAssembly.Instance(module, {
            wani_v6: { memory },
            env: {
                memory,
                __indirect_function_table: table,
                __memory_base: new WebAssembly.Global({ value: "i32", mutable: false }, dataBase),
                __table_base: new WebAssembly.Global({ value: "i32", mutable: false }, tableBase),
                __stack_pointer: instance.exports.__stack_pointer,
            },
        });
        if (BigInt.asUintN(64, code.exports.w32w_code_abi()) !== BigInt(response.abi)) throw new Error("Compiled code-module ABI mismatch");
        code.exports.__wasm_apply_data_relocs?.();
        code.exports.__wasm_call_ctors?.();
        const count = code.exports.w32w_code_count();
        if (count < 1 || count > 16) throw new Error("Invalid code-module entry count");
        const publish = process.env.W32W_DISABLE_SLOTS ? undefined : instance.exports.w32w_register_slot;
        let slot = 0;
        if (publish) {
            try { slot = table.grow(1, code.exports.w32w_code_enter); }
            catch (error) { if (!(error instanceof RangeError)) throw error; }
        }
        const entries = [];
        for (let index = 0; index < count; index++) {
            const key = BigInt.asUintN(64, code.exports.w32w_code_address(index));
            entries.push("0x" + key.toString(16));
            if (slot) publish(context, key, slot);
            modules.set(key, [...(modules.get(key) ?? []), code]);
        }
        compilations++;
        stats.loaded++;
        loadedModules.push(response.module);
        if (process.env.W32W_EXECUTION) publications.push({
            module: response.module, sha256: digest(binary), entries,
            requested: "0x" + address.toString(16), cacheHit: !!response.cache_hit,
        });
        if (response.cache_hit) stats.cacheHits++;
        else stats.compiled++;
        const status = code.exports.w32w_code_enter(context, address);
        if (status === 1) throw new Error("Newly compiled instruction failed its validity guard");
        return status;
    };
    const applicationBytes = readFileSync(application);
    const app = new WebAssembly.Module(applicationBytes);
    const legacy = !WebAssembly.Module.imports(app).some(i => i.module === "wani_v6" && i.name === "try_registered");
    instance = new WebAssembly.Instance(app, { wani_v6: { translate, try_registered } });
    return { instance, get stats() { return { ...stats }; }, close() {
        service.postMessage({ close: true });
        if (process.env.W32W_EXECUTION) {
            writeFileSync(process.env.W32W_EXECUTION, JSON.stringify({
                schema: 1, application, applicationSha256: digest(applicationBytes), ...stats, loadedModules, publications,
                lastRetired: instance.exports.translation_retired?.().toString(),
                lastModelSteps: instance.exports.translation_model_steps?.().toString(),
                lastFusedSteps: instance.exports.translation_fused_steps?.().toString(),
            }, null, 2) + "\n");
        }
    }, get compilations() { return compilations; } };
}
