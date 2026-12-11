// The editor engine (zigzag-embroidery/editor) in Node: draw shapes, plan
// them, write every machine format, read one back.
//   node test/editor.mjs <package dir>
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const dir = resolve(process.argv[2] ?? 'pkg')
const { default: init, Studio, fabrics, thread_charts } = await import(
  pathToFileURL(`${dir}/editor/zigzag_editor.js`).href
)
await init({ module_or_path: readFileSync(`${dir}/editor/zigzag_editor_bg.wasm`) })

const fail = (m) => { throw new Error(`editor: ${m}`) }
if (!JSON.parse(fabrics()).length) fail('no fabrics')
if (!JSON.parse(thread_charts()).length) fail('no thread charts')
const icons = JSON.parse(readFileSync(`${dir}/editor/icons.json`, 'utf8'))
if (Object.keys(icons).length < 50) fail(`only ${Object.keys(icons).length} icons`)

const s = new Studio()
const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 60">
  <rect x="5" y="5" width="60" height="40" fill="#c33"/>
  <circle cx="75" cy="35" r="18" fill="#36c"/>
  <path d="M10 55 L90 55" stroke="#111" stroke-width="4" fill="none"/></svg>`
if (s.add_svg(svg, 0, 0, 80).length < 3) fail('shapes not added')
s.plan()
const stitches = s.stitch_points().length / 2
if (stitches < 200) fail(`only ${stitches} stitches`)
for (const ext of ['pes', 'dst', 'exp', 'jef', 'vp3']) {
  if (s.export(ext).length < 100) fail(`no ${ext} written`)
}
// Edit Colors: schemes in a chart's threads, one applied as an undo step.
const { threads, schemes } = JSON.parse(s.color_schemes('madeira-polyneon'))
if (threads.length !== 3) fail(`${threads.length} threads in the design`)
if (schemes.length < 4 || schemes.some((x) => x.threads.length !== threads.length)) fail('schemes')
s.recolor(JSON.stringify(threads), JSON.stringify(schemes[0].threads))
if (JSON.stringify(JSON.parse(s.color_schemes('madeira-polyneon')).threads) !== JSON.stringify(schemes[0].threads)) fail('recolor')
// (Saved as the object's thread setting, `t=rrggbb`.)
if (!s.to_svg().includes(`t=${schemes[0].threads.find((c, i) => c !== threads[i]).slice(1)}`)) fail('recolor not saved')
if (!s.undo()) fail('recolor undo')
s.open(s.export('pes'), 'test.pes')
console.log(`editor: ${stitches} stitches, 5 formats written, ${schemes.length} color schemes, PES read back`)
