import { readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";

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
    let instance;
    let compilations = 0;
    const translate = (context, request, length) => {
        const memory = instance.exports.memory;
        const table = instance.exports.__indirect_function_table;
        const text = Buffer.from(new Uint8Array(memory.buffer, request, length)).toString("utf8");
        const description = JSON.parse(text);
        if (BigInt(description.abi) !== BigInt.asUintN(64, instance.exports.w32w_application_abi())) throw new Error("Application request ABI mismatch");
        const address = BigInt(description.address);
        const previous = modules.get(address.toString());
        if (previous) {
            for (const code of previous) {
                const status = code.exports.w32w_code_enter(context, address);
                if (status !== 1) return status;
            }
        }
        const result = spawnSync(compiler, ["serve", model, cache, "standard32"], { input: text + "\n", encoding: "utf8", maxBuffer: 1024 * 1024 });
        if (result.error) throw result.error;
        if (result.status !== 0) throw new Error(result.stderr);
        const response = JSON.parse(result.stdout);
        if (response.error) throw new Error(response.error);
        const module = new WebAssembly.Module(readFileSync(response.module));
        const allocation = layout(module);
        const dataBase = instance.exports.w32w_reserve(Math.max(1, allocation.memoryBytes), 2 ** allocation.memoryAlignment);
        if (dataBase === 0) throw new Error("Cannot allocate code-module data");
        const alignment = 2 ** allocation.tableAlignment;
        const tableBase = Math.ceil(table.length / alignment) * alignment;
        table.grow(tableBase + allocation.tableElements - table.length);
        const code = new WebAssembly.Instance(module, {
            wani_v5: { memory },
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
        modules.set(address.toString(), [...(previous ?? []), code]);
        compilations++;
        const status = code.exports.w32w_code_enter(context, address);
        if (status === 1) throw new Error("Newly compiled instruction failed its validity guard");
        return status;
    };
    instance = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(application)), { wani_v5: { translate } });
    return { instance, get compilations() { return compilations; } };
}
