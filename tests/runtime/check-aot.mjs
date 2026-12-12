import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const report = JSON.parse(readFileSync(process.argv[2], "utf8"));
assert.equal(report.stop, "entries");
assert.equal(report.attempted, 128);
assert.equal(report.accepted, 128);
assert(report.functions > 0 && report.functions < report.functions_before_sharing);
assert(report.slots > 0 && report.slots < report.slots_before_sharing);
assert.equal(report.exit_slots, 0);
