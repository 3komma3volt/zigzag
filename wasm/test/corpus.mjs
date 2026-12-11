// The WebAssembly's outputs for a folder of machine files, to compare
// with the native ones (the `corpus` test in src/lib.rs):
//   node test/corpus.mjs <pkg dir> <corpus dir> <out dir>
import { readdir, readFile, writeFile, mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { join, resolve } from "node:path";

const [pkg, dir, out] = process.argv.slice(2).map((p) => resolve(p));
const { load } = await import(pathToFileURL(join(pkg, "index.js")));
const zz = await load();
await mkdir(out, { recursive: true });
let n = 0;
const enc = new TextEncoder();
// The stitches as the native test writes them: the same binary layout.
function binary(blocks) {
  const parts = [];
  const u32 = (v) => new Uint8Array(new Uint32Array([v]).buffer);
  parts.push(u32(blocks.length));
  for (const b of blocks) {
    const c = parseInt(b.color.slice(1), 16);
    parts.push(new Uint8Array([c >> 16, (c >> 8) & 255, c & 255, 0]), u32(b.runs.length));
    for (const r of b.runs) parts.push(u32(r.trimBefore ? 1 : 0), u32(r.points.length / 2));
  }
  for (const b of blocks) for (const r of b.runs) parts.push(new Uint8Array(r.points.slice().buffer));
  return Buffer.concat(parts);
}
const t0 = performance.now();
for (const name of (await readdir(dir)).sort()) {
  const ext = name.split(".").pop().toLowerCase();
  if (!zz.reads.includes(ext)) continue;
  let d;
  try {
    d = zz.read(await readFile(join(dir, name)), ext);
  } catch (e) {
    await writeFile(join(out, `${name}.error`), e.message);
    continue;
  }
  await writeFile(join(out, `${name}.info.json`), JSON.stringify(d.info()));
  await writeFile(join(out, `${name}.check.json`), JSON.stringify(d.check()));
  await writeFile(join(out, `${name}.stitches`), binary(d.stitches()));
  await writeFile(join(out, `${name}.fixed.stitches`), binary(d.stitches({ fixed: true })));
  for (const w of zz.writes) {
    await writeFile(join(out, `${name}.as.${w}`), d.write(w));
    await writeFile(join(out, `${name}.fixed.${w}`), d.write(w, { fixed: true }));
  }
  d.free();
  n++;
}
console.log(`${n} files in ${Math.round(performance.now() - t0)} ms, engine ${zz.version}`);
