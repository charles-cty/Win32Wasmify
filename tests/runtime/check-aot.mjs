import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const report = JSON.parse(readFileSync(process.argv[2], "utf8"));
assert.equal(report.stop, "entries");
assert.equal(report.attempted, 128);
assert.equal(report.accepted, 128);
assert.equal(report.template_hits, report.accepted - 1);
assert(report.effect_dag_functions > 0);
assert(report.units.length > 1);
assert(report.units[0].functions > 0);
for (const unit of report.units) {
    assert(unit.entries <= report.budget.unit_entries);
    assert(unit.slots_before_sharing <= report.budget.unit_slots);
}
for (const unit of report.units.slice(1)) {
    assert.equal(unit.slots_before_sharing, 0);
    assert.equal(unit.functions, 0);
}
assert.equal(report.exit_slots, 0);
