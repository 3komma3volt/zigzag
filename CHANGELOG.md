# Changelog

## Unreleased

- Thread view on the GPU uses a textured yarn material at close zooms,
  with broad thread shading retained at smaller sizes. Settings › General › Performance › Thread
  switches between Realistic (default) and the previous Simple shading.
  CPU drawing and the thread width are unchanged.

- New "Underlay inset" setting per object (Advanced mode; `underlay_inset_mm` in the agent tools):
  how far inside the edge a satin's contour and zigzag underlay, or a fill's
  edge walk and underlay rows, run, 0 to 3 mm. Unset sews as before.
- A thread route drawn by hand (`route_mm`) turns, moves and scales with
  the design when the whole design is moved, turned or scaled, instead of
  staying where it was. (An object moved alone still keeps its route.)
- The agent sets where an object starts and ends in mm (`set_object`'s
  `start_mm` and `end_mm`) and reads them back in `get_design`.

## 0.1.17 — 2026-12-02

- A stroke set to Satin that's wider than 8 mm is sewn in rows that turn
  with it, each row across broken into stitches as long as a fill's,
  their needle points staggered. It was filled flat at one angle, which
  lost the look of satin as the stroke bent. A shape that isn't one
  stroke (a disc, a T) is still filled, and says so
  ([#58](https://github.com/simpsoka/zigzag/issues/58)).
- Object › Path › Narrow to Satin Width draws such a stroke in to what
  one satin stitch sews, where it's wider, and leaves the rest of it
  alone. The note on a satin sewn in rows has a button for it.
- A fill's rows can follow a line: along a leaf, round a bend, in
  waves. With the Fill Angle tool, drag across the fill for an angle as
  before; its line has a point at each end and one in its middle. Drag
  an end to turn it, the middle to bend it, and click the line for more
  points. Double-clicking a selected fill's direction line with the
  Selection tool takes the tool up. The line is a path: Direct
  Selection, Add and Delete Anchor Point and the Anchor Point tool edit
  it too while its fill is selected. It's saved with the fill and moves,
  turns and scales with it.
- Follow Shape, under Angle in the Stitch panel, lays that line down the
  middle of the shape, so its rows run the way the shape does. A shape
  with no bends to follow (a square, a rectangle, a disc, an oval) is
  sewn straight instead, along its long side. Sew Straight takes the
  line away again.
- The connection the thread arrives by is a path of the object it leads
  to. It lights up under the pointer as before: click it, and its object
  is selected with the connection shown. With the Selection tool, drag
  one of its points, or a stretch of it for a new point, and
  double-click a point to take it out. With Direct Selection or the
  Pen's tools it's edited like any path: pull handles out of a point
  for a curve. Its two ends stay where the thread leaves one object and
  begins the next.
- The two are told apart on the canvas: a fill's direction line is
  yellow, with a bigger arrowhead, and a connection is green (cuts are
  red). Both have a dark edge, to show on any thread colour. With Direct
  Selection, they're out of the way while points of the outline are
  picked, and back when the points are let go of. View › Editable Stitch
  Direction and View › Editable Connections turn off taking hold of them
  with the pointer at all, for working on shapes that lie under them:
  they're still drawn, the Fill Angle tool still edits the line, and
  the panels and menus still change both. The two switches are
  remembered. Neither is drawn in the Shapes view, which is the shapes
  alone (the Fill Angle tool shows its line there too).
- Edit › Paste in Place (⌘⇧V) puts a copy exactly where the original
  is, and Paste in Front (⌘F) and Paste in Back (⌘B) do the same
  sewn just after or just before what's selected (with nothing selected,
  last or first): an outline over a shape, the layers of an appliqué.
  Paste and Duplicate still step the copy aside.
- The Satin Column tool (Shift+P, with the Pen): draw a satin as a
  ladder. Click one edge of the column, then the other, and go on down it
  pair by pair; each pair is a rung, the line a stitch lies along, so the
  way the stitches lean is set as you draw. The clicks are those of the
  program you're likely to know. On Windows and Linux, Wilcom's and
  Hatch's: a click is a corner point and a right-click (or Alt-click) a
  curve point. On a Mac, Embrilliance's: a click is a curve point,
  Alt-click or Control-click a corner, and a right-click ends the column.
  Either edge can be clicked first.
  Enter ends it: one satin object, whose rails and rungs Direct Selection
  reshapes afterwards.
- The Curvature tool edits a path that's already drawn, whatever drew it,
  with no handles to pull: drag a point and only the curve at it moves,
  double-click it (or Alt-click) to turn it between smooth and corner,
  click the outline to add a point, Backspace to take the picked one out.
  Click an end of an open path and the next clicks go on from it; a click
  on its other end closes it. Smooth points are drawn round and corners
  square.
- Object › Distort & Transform: Free Distort, Pucker & Bloat, Roughen,
  Transform, Tweak, Twist and Zig Zag, as in Illustrator. Each previews
  as you set it, and stays with the shape: choose it again to change its
  settings, or Remove Effect to get the shape you drew back. Moving,
  turning and scaling keep the effect; editing the shape's points makes
  it the shape. With several shapes selected, Distort together treats
  them as one. Text is distorted once it's outlines (Type › Create
  Outlines).
- File › Open from Cloud… lists your designs, and not the pages you've
  shared. File › Share… keeps a copy of the design online for its page,
  and that copy was listed beside the design under the same name, as if
  the design had been saved twice. A page is still changed and taken down
  from File › Share…, with its design open.
- While an update is checked, the toolbar's button says Checking…. After
  a quick download it stayed at "Downloading 0%", or wherever it had got
  to when ZigZag last looked, until the update was ready.
- For VoiceOver and other assistive tools, what's under the pointer on an
  open menu is the menu's row. It was whatever the menu covered, and a
  tool that pressed it pressed that: a row of the toolbar's Update menu
  switched the panel underneath to Layers. Every menu and list of choices
  is put right; clicks of the mouse were never affected.
- Any object's stitches can be edited one needle point at a time. Object
  › Edit Stitches, or a double-click on the object with the Selection
  or Direct Selection tool, dims the rest of the design and shows its
  needle points (a breadcrumb says where you are, as in a group): drag
  one to move it,
  arrows nudge the picked ones and Backspace takes them out, the Add
  and Delete Anchor Point tools put one on the thread or take one away,
  and the Lasso picks many. Esc, Done or a double-click off the object
  comes back out, as out of a group. What's shown is
  the stitching on top, the rows of a fill or the stitches across a
  satin; the underlay beneath it and the thread carried under the object
  from one part to the next stay as they are, out of the way, until the
  bar's Underlay box is ticked, which brings them in (fainter) to edit
  as well. The object stays
  what it was, a fill or a satin with its shape and settings, and is
  sewn as you left it: its stitches are saved with it in the SVG, move,
  turn and scale with it, and nothing done to the rest of the design
  changes them. In Layers its stitch type's picture becomes a blue
  Edited mark. As in other digitizing programs, the edits are to the
  stitches as they stand: change the object's outline or one of its
  stitch settings and its stitches are made again (the status line
  says so, and Undo brings the edits back). Object › Discard Stitch
  Edits does that on purpose. Its thread, its place in the order, and
  trims and stops round it can change freely. Text, appliqué, tartan
  and objects sewn in several threads aren't edited this way; stitches
  from a machine file are edited as before.
- Agents have this release's tools too: `set_object`'s `direction_mm`
  lays a fill's direction line (your points, or "follow" for the middle
  of the shape) and `get_design` gives it back; `narrow_to_satin` is
  Narrow to Satin Width; `duplicate_objects` takes `order` front or back
  (Paste in Front and in Back); `distort` puts on, changes and takes off
  the seven Distort & Transform effects, which `get_design` lists as
  `effect`; and `get_stitches` and `edit_stitches` read an object's
  needle points (the stitching on top, or with its underlay) and move,
  add, take out or discard them.
- The Skitch window calls the machine "Skitch". It showed the model the
  machine reports, which is Brother's product code ("888R0050201") and
  read as an error code beside "Paused" or over a thread error. The code
  is still under Machine details.
- Starting a thread on the Skitch, the window says to hold the thread's
  end lightly, stop after 5 or 6 stitches, trim it and start again, as
  Brother's manual does: a loose end isn't always caught, and the machine
  then stops for a thread that came out.
- On the Skitch the thread is no longer cut for a hop of 5 mm or less.
  It's carried across, tied at both ends, for snipping afterwards, as
  Artspira does: it cuts long jumps only. Every cut is a fresh start the
  machine can miss, and lettering had many (13 of 24 in one two-line
  test). Longer hops are cut as before; other machines' files don't
  change.
- On Linux, ZigZag no longer looks frozen while Open, Place, Import
  Reference Image, Save As or Export has the desktop's file dialog
  open. The window went without drawing or answering until the dialog
  closed, and a click on it put the dialog behind it, out of sight. The
  window keeps drawing now, the dialog stays in front of it, and Esc in
  ZigZag's window gives up on a dialog that never appears
  ([#61](https://github.com/simpsoka/zigzag/issues/61)).
- Closing a tab you've just opened goes back to the tab you were in. It
  went to the next tab along, a different design each time. Once you've
  looked at another tab, closing goes to the one on the right, as
  before.
- With more tabs open than fit across the window, a click on a tab
  leaves the tabs where they are, and a tab dragged along them lands
  where it's dropped. The tabs slid along under the pointer at each
  click, so the one clicked jumped to the far end, and a dragged tab
  could land several places from where it was let go.
- The Skitch window's Machine details no longer has Settings bytes, a
  section for working out the machine's settings that read as part of
  the app.

[Full release notes](packaging/releases/0.1.17.md)
· [Downloads](https://github.com/simpsoka/zigzag/releases/tag/v0.1.17)

## 0.1.16 — 2026-12-01

- A Shapes view, beside Thread and Stitch Lines in the status bar (and
  View › Shapes), for designing: each object is a flat shape in its
  thread color, on your fabric. An edit shows at once, however long its
  stitches take, and they're updated once you pause; an export, the
  Skitch window or an agent doesn't wait for the pause. It doesn't show
  what only stitches do, so check Thread before you sew. Thread is still
  what ZigZag opens in.
- File › Import Reference Image… puts a picture under the stitches to
  trace over: in the middle of the hoop, locked and dimmed, and never
  sewn. Its row in Layers sets its opacity, hides it or unlocks it, and
  pictures embedded in an SVG are shown the same way. Images stay in
  your file, and are left out of shares and cloud uploads. Thanks to
  wesleydanieell ([#60](https://github.com/simpsoka/zigzag/pull/60)).
- The Type on a Path tool, with Type in the tool strip: click a path, or
  a shape's edge, and type. Brackets at the text's start and end set
  where on the path it begins and ends, and the one in the middle slides
  it along or flips it. The Type tool puts text along an open line you
  click. Deleting the text deletes its path too. It replaces Arc Over
  and Arc Under; text on an arc stays as it is.
- Kern, in the Lettering panel, goes by the cursor: click between two
  letters to set the space between them, or select several. The panel no
  longer has Scale or Case: stretched text has its Width there, with
  Reset, and Type › Change Case sets its case.
- With several objects selected, a change in the Stitch panel applies to
  all of them with the same stitch type, and so does the Angle tool. A
  setting they don't share shows a question mark, and whatever you set
  it to is for all of them. With different stitch types selected, a
  Multiple tile takes the place of settings they don't share. Thanks to
  rem-code-s for the report
  ([#56](https://github.com/simpsoka/zigzag/issues/56)).
- Click an object's stitch type in Layers or Sequence to pick another
  from a small bar.
- Panels fit themselves to their dock as you make it narrower: each
  setting stays on one line, lengths leave off their unit, and narrower
  still, numbers and menus are underlined text to click. In the Compact
  layout, or a narrow panel, a row of Layers or Sequence keeps its eye,
  lock and stitch type in a menu, so its name has the room. More, at the
  bottom of the Stitch and Document panels, opens the settings they
  leave out, and stays as you leave it.
- Preview a design on fabric: click the swatch next to Preview on's
  color in the Document panel for a library of 17 fabrics, tinted with
  that color. It's saved with the design and never changes the stitches.
- Four more fabrics to sew on: Light woven, Performance knit, Towel and
  high pile, and Leather and vinyl, each with its own density, stitch
  length, pull compensation and underlay.
- A fill's underlay can be picked, as a satin's can: an edge walk, rows,
  both or neither. Automatic is what the fabric needs, as before.
- A shape set to Satin that's too wide to be one (over 8 mm) is still
  filled, but now says so, in the Stitch panel, on its row in Layers and
  in Issues. A narrow fill is said to look cleaner as satin only where
  it would.
- A connection clicked on the canvas stays in hand while you use the
  panels, and both the objects it goes between are marked in Layers and
  Sequence. Turning off Run to Next takes a route drawn on the canvas
  with it. After the last object in a thread there's no longer a cut or
  a stop to set.
- The Agent panel's agent no longer goes round and round on a problem it
  can't fix: one that outlasts its fixes it's told to leave, and to say
  so. Its turn has a time limit (asked to finish at 5 minutes, to wrap
  up at 10, stopped 5 minutes later), with Keep Going for 10 minutes
  more. Its changes are kept.
- AI features can be turned off, in Settings › General or the Agent
  panel's menu: the panel, its commands, comments on the canvas, Fix and
  the server agents connect to all go, and come back as they were.
- Faster: opening a big design, or one with lettering, shows the artwork
  at once and the stitches when they're ready; a design of many traced
  shapes set to Satin that took over a minute to plan takes a few
  seconds, with the same stitches; and zoomed in, jump lines and
  outlines are only drawn where they show.
- Saving a design replaces the file only once the new one is whole on
  disk: a crash, a full disk or a drive pulled part-way left the design
  cut short. Settings, machines, palettes and the panel layout are
  written the same way. Unsaved changes made just before Simplify, Round
  Corners or Rotate was opened are kept through a quit.
- Updates are only installed if they're signed with a Developer ID that
  Apple issued to ZigZag's developer, and a download that stops arriving
  is given up and tried again later.
- Connecting to the Skitch always comes to an end: after about 40
  seconds without an answer its window says why, with Try Again, and one
  that stops answering is taken as lost after 10 seconds. The status bar
  says less of a Skitch that's at rest.
- A satin shape or letter is cut into the same columns every time: they
  could depend on what had been planned before it, so a design could sew
  a little differently in the studio than from a freshly opened file.
  Some are now cut a little differently than in 0.1.15, and sew as
  cleanly as before.
- An SVG that begins with a `<!DOCTYPE>` line opens, as Illustrator's
  Save As SVG and older Inkscape write.
- Fixes: Offset Path and Outline Stroke on several objects keep each
  one's thread and settings; Delete from a layer's right-click menu no
  longer closes ZigZag; the Transform panel's Rotate turns the selection
  once; selecting an object no longer resizes or moves it; a palette's
  new name is kept; Undo still goes back one step after Smooth, Path
  Eraser, Join or Clean Up can't change a path; a design exported from a
  share link ties off before a jump left uncut; a text's rows no longer
  answer for each other when Layers and Sequence both show (thanks to
  wesleydanieell, [#59](https://github.com/simpsoka/zigzag/pull/59));
  and design files with absurd sizes in their settings can't hang ZigZag.

[Full release notes](packaging/releases/0.1.16.md)
· [Downloads](https://github.com/simpsoka/zigzag/releases/tag/v0.1.16)

## 0.1.15 — 2026-11-29

- A Sequence panel beside Layers lists the design as it sews: a bar for
  each color block, in the machine's order, with its objects under it.
  Drag a row or a whole block to sew it somewhere else. It opens in front
  of Layers in a new layout. Thanks to wesleydanieell for the idea and
  the feedback on it
  ([#49](https://github.com/simpsoka/zigzag/issues/49)).
- Each row says what the thread does after its object, and lets you say
  it: Trim, Jump (carried to the next object uncut, to snip by hand), Run
  (sewn on to the next) or Stop, as the connectors of Wilcom and Hatch.
  What you set shows in blue; what ZigZag decides (a cut, a connection, a
  thread change) shows in gray for the row you point at or select, or for
  every row with the panel menu's Always Show Trims. Pointing at one
  shows it on the canvas: a red point for a cut, the yellow line for a
  connection. The same settings are in the Stitch panel, under Trim and
  Connect, and Layers rows have them too.
- A text's row opens to its letters, in the order sewn, each with the
  same place for the thread after it: cut between two letters, or run or
  jump from one to the next, and the text stays editable.
- Fills can fade: the rows open up across the shape until what's sewn
  under it shows through, for soft shading in thread. The agent shades
  with faded fills when asked.
- The stitch-out bar shows the design's stops in their thread colors;
  hover one for its thread or a break for the change there, and step from
  stop to stop with the arrows, View › Previous Stop / Next Stop, or `,`
  and `.`. It opens up while it plays. Thanks to MarcoDjallo for the idea
  ([#51](https://github.com/simpsoka/zigzag/issues/51)).
- Updates download in the background and wait for Relaunch to Update.
  The new copy is checked before it replaces the old one, which is kept
  so you can go back; Help › What's New shows what changed.
- Opens and places Coloreel CSE files, in the colors their threads are
  given. A gradient or stripes along a thread, which only a Coloreel unit
  can sew, comes in as one flat color.
- Direct Selection: Shift-click picks several objects, and a drag moves
  them together.
- Open from Cloud opens on what's kept on this computer, sorts, shows a
  list or pictures, and goes to the tab a design is already open in.
- Send to Machine names the machine that wasn't found and lets you change
  it from there; the Wi-Fi search says how many it found.
- Threads lists each thread once. Connect and Blend are in Object ›
  Simplify Design. A hidden color block keeps its place in the Sequence,
  its name struck through, and its thread leaves the Threads list.
- Faster where it was felt most (measured on a Mac, on a traced logo of
  16,000 stitches; the stitches themselves are unchanged):
  - Typing on the canvas: a keystroke takes about 10 ms where it took
    about 29, nearly 3× faster.
  - Changing a text's font: the switch is about 5× faster (1 to 2 ms
    from 8) and the frame after it about 6× (2 to 3 ms from 15 to 20).
  - The first shape drawn in a design with no text no longer waits for
    every font on the computer to be read: under 10 ms, where it could
    stall for a second.
- Typing a space into text on the canvas no longer starts the stitch-out
  playing, and text of only spaces no longer makes the object vanish.
  Thanks to Ansuman Samal for the fix
  ([#53](https://github.com/simpsoka/zigzag/pull/53)) and Ron Nabuurs for
  the report ([#52](https://github.com/simpsoka/zigzag/issues/52)).
- Machine files: a JEF file cuts the thread before a short move where it
  used to carry it across, and a PES or PEC file no longer marks every
  move as a trim.
- Agents: a batch takes up to 256 steps, and one step can change any
  number of objects; a cut, stop or connection an agent sets shows in
  gray, as ZigZag's own do, and leaves the sewing order as it was.
- Fixes: the trace window stays on screen and can be moved; the Issues
  list shows all of itself; recovery files are written off the window's
  thread, so saving them no longer holds up a frame; Clean Up leaves live
  lettering alone; VP3 files' trims are read as trims; and several rare
  crashes on malformed files and settings are gone.

[Full release notes](packaging/releases/0.1.15.md)
· [Downloads](https://github.com/simpsoka/zigzag/releases/tag/v0.1.15)

## 0.1.14 — 2026-11-28

- macOS: menu commands and keyboard shortcuts keep working after changing
  the interface language in Settings › General › Language.

[Full release notes](packaging/releases/0.1.14.md)
· [Downloads](https://github.com/simpsoka/zigzag/releases/tag/v0.1.14)

## 0.1.13 — 2026-11-28

- Send to Machine: Brother and Baby Lock machines with Wireless LAN
  (SE700, SE2000, PE900, Innov-is and others) take a design over your
  network, and ones plugged in by their USB cable take it as a drive.
  The window finds the machine, checks the design fits its field and
  memory, sends it in the machine's format and says where it is on the
  machine. Machines connected to before are remembered, and one can be
  added by its address in Settings › Machines. Not yet tried with a
  real machine.
- 59 more machines (Brother, Baby Lock, BERNINA, bernette, Janome, Elna,
  Husqvarna Viking, PFAFF, Singer, Melco, Tajima, Ricoma), chosen by
  brand. Settings › Machines lists your machines: add one with +, rename
  it by clicking its name, and tick one as the default ZigZag starts on.
- The machine is the app's, not each file's: choosing one sets every
  open design up for it, and a file is set up for it as it opens.
- Cloud designs: File › Save to Cloud keeps a design in your zigzag.diy
  account and File › Open from Cloud… opens it on any computer signed
  in. A design changed in both places asks which to keep, and the other
  is kept beside it.
- ZigZag in eleven more languages: German, French, Spanish, Italian,
  Brazilian Portuguese, Dutch, Polish, Turkish, Japanese, Simplified
  Chinese and Korean, in Settings › General › Language and the Windows
  installer. Lengths can be typed with a decimal comma.
- A Compact layout (Settings › General › Layout) with slimmer bars and
  narrower panels, and two-finger pan and pinch on touch screens.
- Stitch panel: the stitch types sit in one row with the rest behind
  "…", can be dragged into your own order, and the one in use, clicked
  again, turns stitching off.
- Thread charts: Madeira Polyneon joins Brother and Janome (425
  threads). Charts run as a rainbow or by number, each maker's whole
  chart is a palette, and a thread keeps the name of the chart it's
  from whichever chart is showing.
- Lettering in a font another computer hasn't got is set there in one
  like it (serif, sans, script or monospace), and Share says which
  fonts only this computer has.
- A saved design's canvas is the size of its hoop, so it opens whole in
  other apps.
- macOS: files opened from the Finder (double-click, Open With, the
  Dock) open as tabs.
- An EXP is exported with BERNINA's `.inf` thread colors beside it.
- Settings › General › Renderer chooses what draws the window (Metal,
  DirectX or Vulkan, or OpenGL); if one can't start, ZigZag starts
  again with the other.
- Help › Getting Started and Tools Glossary open the guides on
  zigzag.diy.
- File › Send to Skitch… is now Send to Machine…; agents have
  `send_to_machine` (with `host` or `drive`), and the command line has
  `zigzag wlan find | info | send` and `zigzag usb list | send`.

[Full release notes](packaging/releases/0.1.13.md)
· [Downloads](https://github.com/simpsoka/zigzag/releases/tag/v0.1.13)

## 0.1.12 — 2026-11-25

- A machine file placed with File › Place comes in as one group named
  after the file, with its whole name (words that are also stitch types
  too, like "Red Cross Logo"); renamed and copied groups keep theirs.
- Agents can place files with `place_file`, and the command line with
  `zigzag convert … --place FILE[@X,Y]` (PES, PEC, DST, EXP, JEF or VP3).
- The Pathfinder has all of Illustrator's operations: Divide, Trim,
  Merge, Crop, Outline and Minus Back join the Shape Modes, in the
  Transform panel and Object › Pathfinder, with Repeat Pathfinder (⌘4).
  Trim and Merge take out stitching hidden under what's sewn later;
  Outline makes running stitch along every edge, sewn once.
- A group selected among other objects is one shape to the Shape Modes,
  results stay in the group their objects were in, and corners stay
  sharp.
- Bundled lettering fonts work offline, including six single-line fonts
  for running stitch; more fonts can be downloaded from the font menu.
- Use artwork as a motif for patterned fills or repeated running stitch.
- Print Worksheet includes a picture of each color stop, thread-chart
  matches, adjustable production times and an optional client proof page.
- Open Recent and Contact Support are available from the menus.
- Trim Before can be set per object; manual routes survive saving and
  reopening, and travel previews stay clear while transforming objects.
- Windows downloads include an installer and Azure-signed executables.

[Full release notes](packaging/releases/0.1.12.md)
· [Downloads](https://github.com/simpsoka/zigzag/releases/tag/v0.1.12)

## 0.1.11 — 2026-11-23

- Layers shows a picture of each layer beside its stitch type, in rows
  laid out as Illustrator's.
- Layers are dragged into groups and out of them, and one group into
  another; Object › Group and Ungroup (⌘G, ⇧⌘G).
- A group with other layers sewn between its own is a row for each run,
  each selected, hidden, locked and opened on its own.
- Added artwork no longer arrives as one group of everything in it.
- A docked panel's bottom edge sets its height, and the Stitch panel
  keeps one height whichever layer is selected.
- VP3 files open, and File › Place takes machine files.
- Agents group what they draw, and can group and ungroup objects.
- On Windows, ZigZag opens without a console window.

[Full release notes](packaging/releases/0.1.11.md)
· [Downloads](https://github.com/simpsoka/zigzag/releases/tag/v0.1.11)

## Previous releases

- [0.1.10](packaging/releases/0.1.10.md): a Setup page in the Agent panel
  to install an assistant and sign in, Antigravity as a third agent, Jump
  Stitches and Smart Guides remembered, the file checker's engine.
- [0.1.9](packaging/releases/0.1.9.md): the agent reviews a design as an
  embroiderer would, chosen trim settings are kept, pull-compensated
  fills, Auto-Hide for the Agent panel, tabs that show their stitches at
  once.
- [0.1.8](packaging/releases/0.1.8.md): sharing to zigzag.diy, opening
  shared designs, an account that syncs machines and palettes, variable
  fonts, queued messages to the agent.

- [0.1.7](packaging/releases/0.1.7.md): chats kept with each design, images
  and slash commands in the prompt, design review, Blend, files opened in
  the running window.
- [0.1.6](packaging/releases/0.1.6.md): satin lettering read stroke by
  stroke with Corners, Break into Columns, Annotate and versions for the
  agent, stitch checks in Issues.
- [0.1.5](packaging/releases/0.1.5.md): Rotate, Curvature, Blob Brush,
  Lasso, Shape Builder, Knife and Eyedropper tools, Layers with the top at
  the top, a movable task bar, interface size.
- [0.1.4](packaging/releases/0.1.4.md): live corner handles, Add Outline,
  Simplify Design, draggable layers, unsaved-changes prompt on quit.

- [0.1.3](packaging/releases/0.1.3.md): machine profiles, in-app updates,
  satin lettering from filled letters, locking and hiding, more hoops.
- [0.1.2](packaging/releases/0.1.2.md): travel routed through fills and
  under later stitching, a Connect slider, and Skitch sewing fixes.
- [0.1.1](packaging/releases/0.1.1.md): faster editing and stitch planning,
  copy/paste and export fixes, and Windows builds through GitHub Actions.
- [0.1.0](packaging/releases/0.1.0.md): initial release.
