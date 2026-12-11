// Each way of loading the engine gives a working one, and a design freed
// says so: node test/load.mjs <pkg dir> <a .pes file>
import { readFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { join, resolve } from "node:path";
import assert from "node:assert/strict";

const [pkg, sample] = process.argv.slice(2).map((p) => resolve(p));
const { load } = await import(pathToFileURL(join(pkg, "index.js")));
const bytes = await readFile(join(pkg, "zigzag.wasm"));
const ways = {
  default: () => load(),
  bytes: () => load(bytes),
  module: async () => load(await WebAssembly.compile(bytes)),
  streamed: () => load(new Response(bytes, { headers: { "content-type": "application/wasm" } })),
  response: () => load(new Response(bytes)),
};
const pes = await readFile(sample);
for (const [way, f] of Object.entries(ways)) {
  const zz = await f();
  const d = zz.read(pes, "design.PES");
  assert.ok(d.info().stats.stitches > 0, way);
  assert.equal(typeof d.check().verdict, "string", way);
  d.free();
  assert.throws(() => d.info(), /freed/, way);
  assert.throws(() => zz.read(new Uint8Array([1, 2, 3]), "pes"), /PES/, way);
  assert.throws(() => zz.read(pes, "svg"), /can't read \.svg/, way);
  console.log(`ok ${way}`);
}
