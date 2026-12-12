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
// The core's commands (agent tools), objects by index: Unite, then undo.
const shapes = () => JSON.parse(s.shapes()).length
const tool = (name, args) => {
  const r = JSON.parse(s.run_tool(name, JSON.stringify(args)))
  if (r.error) fail(`${name}: ${r.text}`)
  return r.text
}
const before = s.revision()
tool('combine_shapes', { objects: [0, 1], op: 'unite' })
if (shapes() !== 2 || s.revision() === before) fail('unite')
if (!s.undo() || shapes() !== 3) fail('unite undo')
// A group: the same for its members, none for the rest, gone once ungrouped.
const groups = () => JSON.parse(s.shapes()).map((x) => x.group)
tool('group_objects', { objects: [0, 1], name: 'Group' })
const g = groups()
if (g.length !== 3 || g.filter((x) => x && x === g[0]).length !== 2 || g.filter((x) => x == null).length !== 1) fail(`group: ${g}`)
tool('ungroup_objects', { objects: [0, 1] })
if (groups().some((x) => x != null)) fail('ungroup')
if (!s.undo() || !s.undo()) fail('group undo')
if (!JSON.parse(s.run_tool('no_such_tool', '{}')).error) fail('an unknown tool answered')
// Points: a curve bent by its handles, and a point put on it without changing it.
const path = () => JSON.parse(tool('get_path', { object: 0 })).subpaths[0].points
const points = path()
const [x, y] = points[0].at_mm
tool('edit_path', { object: 0, edits: [{ op: 'handles', subpath: 1, point: 1, in_mm: null, out_mm: [x + 1, y - 2] }] })
const bent = path()
if (bent[0].handle_in_mm || Math.hypot(bent[0].handle_out_mm[0] - x - 1, bent[0].handle_out_mm[1] - y + 2) > 0.03) fail(`handles: ${JSON.stringify(bent[0])}`)
tool('edit_path', { object: 0, edits: [{ op: 'insert', subpath: 1, after: 1, t: 0.25 }] })
const more = path()
const far = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1])
if (more.length !== points.length + 1 || far(more[1].at_mm, more[0].at_mm) >= far(more[1].at_mm, more[2].at_mm)) fail('insert at t')
for (const bad of [{ op: 'handles', point: 1 }, { op: 'insert', after: 1, t: 1 }, { op: 'insert', after: 1, t: 0.5, at_mm: [0, 0] }]) {
  if (!JSON.parse(s.run_tool('edit_path', JSON.stringify({ object: 0, edits: [{ subpath: 1, ...bad }] }))).error) fail(`took ${JSON.stringify(bad)}`)
}
if (!s.undo() || !s.undo() || path().length !== points.length) fail('points undo')
// Copy and paste; Copy Style and Paste Style.
s.select([0])
if (!s.copy().includes('<svg')) fail('copy')
if (s.paste().length !== 1 || shapes() !== 4) fail('paste')
s.copy_style(2)
if (s.paste_style([0]) !== 1) fail('paste style')
// Issues and their fixes, counted alike.
const plan = JSON.parse(s.plan())
if (JSON.parse(s.issue_fixes()).length !== plan.issues.length) fail('issue fixes')
const fixed = JSON.parse(s.auto_fix_issues())
if (typeof fixed.made !== 'number' || typeof fixed.left !== 'number') fail('auto-fix')
// Two widely separated objects. Once their colors match, a review tries
// alternate trim settings on the web's single thread.
const pair = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 60">
  <rect x="5" y="5" width="15" height="20" fill="#c33"/>
  <rect x="75" y="30" width="15" height="20" fill="#36c"/></svg>`
const review = new Studio()
review.add_svg(pair, 0, 0, 80)
review.copy_style(0)
const changed = (name, action) => {
  const before = review.revision()
  if (!action() || review.revision() === before) fail(name)
}
changed('paste revision', () => review.paste_style([1]))
changed('undo revision', () => review.undo())
changed('redo revision', () => review.redo())
if (!JSON.parse(review.plan()).trims) fail('review needs a trim')
const afterPaste = review.revision()
const result = JSON.parse(review.run_tool('review_design', '{}'))
if (result.error || !result.text) fail('review with trims')
if (review.redo() || review.revision() !== afterPaste) fail('read-only revision')
review.free()

// At 199 edits the second fix reaches beyond the 200-step history limit.
// Keep the original step through the entire batch, including a full history.
for (const edits of [199, 200]) {
  const q = new Studio()
  q.add_svg(pair, 0, 0, 4)
  for (let i = 1; i < edits; i++) {
    q.set_params([0], JSON.stringify({color: i % 2 ? '#445566' : '#cc3333'}))
  }
  const kinds = () => JSON.parse(q.shapes()).map(x => x.kind).join(',')
  if (kinds() !== 'fill,fill') fail('expected small fills')
  if (JSON.parse(q.auto_fix_issues()).made !== 2 || kinds() !== 'run,run') fail('auto-fix both')
  if (!q.undo() || kinds() !== 'fill,fill') fail('auto-fix must undo together')
  if (!q.redo() || kinds() !== 'run,run') fail('auto-fix must redo together')
  q.copy_style(0)
  const revision = q.revision()
  if (!q.paste_style([1]) || q.revision() === revision) fail('edit at undo limit')
  let count = 0
  while (q.undo()) count++
  if (count !== 200) fail(`expected 200 undo steps, got ${count}`)
  q.free()
}
// Kept and put back: the same stitches, nothing to undo.
const kept = new Studio()
kept.restore(s.to_svg(), 'kept')
if (kept.can_undo() || JSON.parse(kept.settings()).name !== 'kept') fail('restore')
if (JSON.parse(kept.plan()).stitches !== JSON.parse(s.plan()).stitches) fail('restored stitches')
s.open(s.export('pes'), 'test.pes')
console.log(`editor: ${stitches} stitches, 5 formats written, ${schemes.length} color schemes, commands, issues (${plan.issues.length}), PES read back`)
