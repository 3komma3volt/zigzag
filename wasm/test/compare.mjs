// Two folders of outputs (native's and the WebAssembly's) hold the same
// files with the same contents; .json files are compared as JSON.
//   node test/compare.mjs <native dir> <wasm dir>
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";

const [a, b] = process.argv.slice(2);
const [fa, fb] = await Promise.all([readdir(a), readdir(b)]);
let bad = 0;
const fail = (m) => (bad++, console.error(m));
if (fa.length === 0) fail(`nothing in ${a}`);
for (const f of fb) if (!fa.includes(f)) fail(`only in ${b}: ${f}`);
for (const f of fa.sort()) {
  if (!fb.includes(f)) {
    fail(`only in ${a}: ${f}`);
    continue;
  }
  const [x, y] = await Promise.all([readFile(join(a, f)), readFile(join(b, f))]);
  const same = f.endsWith(".json") ? isDeepStrictEqual(JSON.parse(x), JSON.parse(y)) : x.equals(y);
  if (!same) fail(`differs: ${f}`);
}
if (bad) process.exit(1);
console.log(`${fa.length} outputs the same`);
