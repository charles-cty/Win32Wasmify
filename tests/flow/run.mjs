import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { exports } = new WebAssembly.Instance(module);
assert.equal(exports.verify(), 0);
console.log('Generated block, region and generic dispatch passed with a 256 KiB host stack.');
