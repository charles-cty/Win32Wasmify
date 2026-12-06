import { parentPort, workerData } from "node:worker_threads";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";

const control = new Int32Array(workerData.control);
const output = new Uint8Array(workerData.output);
const compiler = spawn(workerData.compiler, ["serve", workerData.model, workerData.cache, "standard32"], { stdio: ["pipe", "pipe", "inherit"] });
let pending = false;
let unavailable;
function finish(text, status) {
    if (!pending) return;
    pending = false;
    let bytes = new TextEncoder().encode(text);
    if (bytes.length > output.length) {
        bytes = new TextEncoder().encode("Compiler response exceeds the protocol limit");
        status = 2;
    }
    output.set(bytes);
    Atomics.store(control, 1, bytes.length);
    Atomics.store(control, 0, status);
    Atomics.notify(control, 0);
}
function fail(message) {
    unavailable = message;
    finish(message, 2);
}
createInterface({ input: compiler.stdout }).on("line", line => finish(line, 1));
compiler.stdin.on("error", error => fail(error.message));
compiler.stdout.on("error", error => fail(error.message));
compiler.on("error", error => fail(error.message));
compiler.on("exit", code => fail(`Compiler exited with status ${code}`));
parentPort.on("message", message => {
    if (message.close) { compiler.stdin.end(); compiler.kill(); parentPort.close(); return; }
    pending = true;
    if (unavailable) { finish(unavailable, 2); return; }
    compiler.stdin.write(message.request + "\n", error => { if (error) fail(error.message); });
});
