# What ZigZag takes from VectorCraft

[VectorCraft](https://github.com/storytold/vectorcraft) (the ArtCraft team,
MIT OR Apache-2.0) is where ZigZag's Illustrator-style editing comes from.
This is the list of every piece, the file of ours it lives in, and the
upstream file it came from, so that upstream fixes can be found and
brought over.

**Every path in backticks that begins with upstream's crates or apps folder
(as in the Upstream columns below) is an upstream path that gets watched.** Write upstream paths that way and nothing else.
When a piece is ported, add its row in the same commit; when upstream moves
a file, change the path here.

There are three kinds of piece, and they are watched differently:

- **Vendored**: upstream's source, copied. Nearly every upstream change
  applies; update as `README.md` describes.
- **Ported**: upstream's algorithm or layout, rewritten onto ZigZag's own
  types. A fix to the algorithm usually applies; a refactor doesn't.
- **Modelled**: our own code, following VectorCraft's rules for how the
  feature behaves. Only a change to the rule itself matters.

Upstream was reviewed through commit `a3b93d5` (2026-11-29) when the
vendored crates were last updated. For ported and modelled pieces, upstream
changes between the day each was taken and that commit have not been
reviewed.

## Vendored

| Piece | Ours | Upstream |
| --- | --- | --- |
| Image Trace | `vendor/vectorcraft-trace`, called from `src/trace.rs`, `src/studio/trace_ui.rs`, `src/studio/attach.rs`, `src/studio/library.rs`, `src/studio/reference_images.rs` | `crates/trace/src` `crates/trace/tests` |
| Geometry types | `vendor/vectorcraft-geom` | `crates/geom/src` |

What differs from upstream, on purpose, is in `README.md`: the manifests,
`raster.rs` on the `image` crate, `opaque.rs` and the quality harness left
out.

## Ported

| Piece | Ours | Upstream |
| --- | --- | --- |
| Corner cutting (Round Corners) | `src/bezier.rs` | `crates/geom/src/corners.rs` |
| Live Corners | `src/bezier.rs`, `src/document/paths.rs`, `src/document/edit.rs`, `src/editor/tools/path_edit.rs` | `crates/doc/src/corners.rs` `crates/tools/src/corners.rs` |
| Curve fitting (least squares) | `src/bezier.rs` | `crates/pathops/src/fit.rs` |
| Freehand fit (Brush) | `src/bezier.rs` (`fit_stroke`), `src/studio/brush.rs` | `crates/engine/src/cmd/draw2/freehand.rs` |
| A stroke's ends without the hand's wobble (Brush) | `src/bezier.rs` (`settle_ends`), `src/editor/tools/brush.rs` | `crates/tools/src/draw2/gesture/settle.rs` |
| Pencil (Fill, Fidelity) | `src/editor/tools/brush.rs` (`finish_pencil`, `pencil_bar`) | `crates/tools/src/draw2/gesture.rs` |
| Curvature tool's curve and edit rules | `src/bezier.rs` (`curvature_*`), `src/studio/curvature.rs` | `crates/tools/src/draw2.rs` `crates/tools/src/draw2/curvature.rs` |
| Distort & Transform effects | `src/distort.rs`, `src/studio/distort.rs`, `src/document/effects.rs` | `crates/effects/src/distort.rs` `crates/effects/src/util.rs` `crates/doc/src/live/warp.rs` |
| Smooth, Path Eraser, Simplify levels | `src/pathtools.rs`, `src/document/cleanup.rs`, `src/studio/path_tools.rs`, `src/studio/tools.rs` (`simplify`) | `crates/engine/src/cmd/draw2/smooth.rs` `crates/pathops/src/edit.rs` `crates/ui-egui/src/dialogs/simplify_slider.rs` `crates/ui-egui/src/dialogs/smooth_slider.rs` |
| CIEDE2000 colour difference | `src/formats/mod.rs` | `crates/color/src/cms/lab.rs` |
| Pattern tile layout (grid, brick, hex) | `src/stitch/motif.rs` | `crates/doc/src/pattern.rs` |
| Smart guides and snap targets | `src/studio/snap.rs` | `crates/tools/src/guides.rs` `crates/tools/src/guides` |
| Canvas cursors | `src/studio/cursors.rs` | `crates/ui-egui/src/cursors.rs` `crates/tools/src/cursors.toml` |
| Task bar's grip and pinning | `src/studio/taskbar.rs` | `crates/ui-egui/src/canvas/task_bar.rs` |
| Rotate tool and its dialog | `src/studio/rotate.rs`, `src/studio/icons.rs`, `src/studio/chrome.rs` | `crates/tools/src/xform/transform.rs` `crates/ui-egui/src/dialogs/transform.rs` |
| Text on a path | `src/document/lettering.rs` (`path_span`), `src/studio/path_text.rs` | `crates/doc/src/text/runs.rs` `crates/tools/src/pathtype.rs` |
| Recolor Artwork's color math (Preserve, methods, Global Adjust, random generator) | `src/recolor.rs` | `crates/color/src/recolor.rs` |

Differences kept on purpose:

- The document is the SVG itself, so what VectorCraft keeps in memory with
  an object (live corners, an effect, a rotate point) is `data-tl-*`
  attributes on the element here.
- Distort & Transform: one effect an element, not a list; sizes in
  millimetres; the other differences are at the top of `src/distort.rs`.
- Live Corners kept through point edits (`LiveCorners::carried`) are told
  from the drawn path before and after the edit, not from the command, and
  a handle moved away from any round keeps them too.
- `settle_ends` settles a stroke's two ends only; upstream also takes a
  wobble at a pause out of its middle.
- Sizes that upstream gives in typographic points are converted to design
  units (0.1 mm).

## Modelled

| Piece | Ours | Upstream |
| --- | --- | --- |
| Pen | `src/studio/pen.rs` | `crates/tools/src/pen.rs` |
| Pathfinder (Shape Modes and Pathfinders) | `src/document/pathfinder.rs` | `crates/pathops/src/pathfinder.rs` `crates/engine/src/cmd/pathops.rs` |
| Knife, Blob Brush, Shape Builder | `src/document/build.rs`, `src/studio/build_tools.rs` | `crates/engine/src/cmd/draw2/cut.rs` `crates/engine/src/cmd/buildcmds/shape_builder.rs` `crates/tools/src/builder.rs` |
| Brush group's drags (Path Eraser, Join, Knife, Blob) | `src/studio/path_tools.rs`, `src/studio/build_tools.rs` | `crates/tools/src/draw2/gesture.rs` |
| Scissors and Eraser | `src/document/cut.rs`, `src/studio/build_tools.rs` | `crates/engine/src/cmd/draw2/cut.rs` `crates/tools/src/draw2/anchor.rs` `crates/tools/src/draw2/gesture.rs` |
| Layers: moving rows, the panel, thumbnails | `src/document/groups.rs`, `src/studio/dock.rs`, `src/studio/thumbs.rs` | `crates/engine/src/cmd/layer.rs` `crates/ui-egui/src/panels/layers.rs` `crates/ui-egui/src/panels/layers` |
| Docked panel dividers | `src/studio/dock.rs` | `crates/ui-egui/src/panel_docking.rs` |
| Number fields with units and arithmetic | `src/studio/units.rs` | `crates/doc/src/units.rs` |
| Edit Toolbar (rearranging tools) | `src/studio/widgets.rs` | `crates/ui-egui/src/edit_toolbar.rs` |
| Tool groups (Brush group) | `src/studio/flyout.rs` | `crates/tools/src/catalog.rs` |
| Eyedropper | `src/studio/eyedropper.rs` | `crates/tools/src/xform/eyedropper.rs` |
| Measure | `src/studio/view_tools.rs` | `crates/tools/src/xform/measure.rs` |
| Lasso | `src/studio/lasso.rs` | `crates/tools/src/xform.rs` |
| Type tool, Character and Paragraph settings | `src/studio/lettering.rs` | `crates/tools/src/text/tool.rs` `crates/ui-egui/src/panels/character.rs` `crates/ui-egui/src/panels/paragraph.rs` |
| Document tabs, asking before quitting | `src/studio/tabs.rs` | `crates/ui-egui/src/chrome/tabs.rs` |
| Dialog layout | `src/studio/dialog.rs` | `crates/ui-egui/src/dialogs.rs` |
| Direct Selection, isolation mode | `src/studio/path_edit.rs`, `src/studio/stitch_edit.rs`, `src/studio/app.rs` | `crates/tools/src/direct.rs` `crates/tools/src/select.rs` |
| Transform Again; Paste in Front, in Back, in Place | `src/studio/layout.rs`, `src/studio/commands.rs` | `crates/engine/src/cmd/object/transform.rs` `crates/engine/src/cmd/clipboard.rs` |
| Recolor Artwork (rows, a row's arrow, Preserve, Limit to Library, preview) | `src/studio/recolor_artwork.rs` | `crates/ui-egui/src/dialogs/recolor.rs` |

The geometry under Pathfinder and the build tools is ZigZag's own (areas
flattened, combined with i_overlay, curves fitted to the result), so
upstream changes to its `pathops` geometry don't apply to them.

## Looked at and not taken

- VectorCraft's `pathops` crate as a vendored dependency for the Knife,
  Blob Brush and Shape Builder: offered and declined; that geometry stays
  in-house.
- Its `craft-image-codecs` decoders (a git dependency with several more
  decoders): `raster.rs` uses the `image` crate instead.
- A list of effects per object: one effect an element here.
