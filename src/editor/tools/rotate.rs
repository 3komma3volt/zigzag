//! What the rotate tool keeps between frames (moved from the studio's
//! `rotate.rs`).

use crate::document::Document;
use crate::geom::P;
use crate::editor::Editor;
use crate::editor::cursor::Glyph;
use crate::editor::overlay::Overlay;
use crate::editor::workspace::Workspace;
use crate::i18n::tr;
use epaint::{Color32, Shape, Stroke};
use epaint::emath::{Pos2, Rect, Vec2};
use crate::geom::rotate_about;
use crate::editor::tools::layout::{DragMode, DragMods};

#[derive(Default, Clone)]
pub struct RotateState {
    /// A reference point placed by hand (design units), and the selection
    /// it was placed for (its objects' uids, in order).
    pub origin: Option<(P, Vec<usize>)>,
    /// The reference point being dragged: where it is so far. Let go, it's
    /// placed there.
    pub held: Option<P>,
    /// The window for an exact angle, when open.
    pub dialog: Option<RotateDialog>,
}

/// The Rotate dialog: the angle (degrees, clockwise as in the Transform
/// panel), the point to turn about, and its two checkboxes.
#[derive(Clone)]
pub struct RotateDialog {
    pub angle: f64,
    pub origin: P,
    /// Leave the selection as it is and turn a copy of it.
    pub copy: bool,
    /// Show the turn on the canvas as the values change.
    pub preview: bool,
    /// Just opened, or a quarter turn was just added: the angle field
    /// takes the keyboard, its number selected.
    pub fresh: bool,
    /// While a preview is showing: the document before it (Cancel puts
    /// it back; OK makes the turn one undo step from it), and the angle
    /// and Copy it shows.
    pub base: Option<Document>,
    pub shown: Option<(f64, bool)>,
}


/// The reference point's target (cyan, as VectorCraft's and the Measure
/// tool's line), and its half-width on screen (points).
pub const CYAN: Color32 = Color32::from_rgb(40, 200, 255);
pub const TARGET: f32 = 8.0;
/// How near the reference point (points on screen) a press takes hold of
/// it, to drag it elsewhere (VectorCraft's `GRAB_REFERENCE_POINT`).
const GRAB: f32 = 6.0;
/// The dialog's number field (VectorCraft's `FIELD_W`).
pub const FIELD_W: f32 = 132.0;

/// Whether a turn of `deg` leaves things where they were (none, or whole
/// turns).
pub fn no_turn(deg: f64) -> bool {
    let d = deg.rem_euclid(360.0);
    d.min(360.0 - d) < 1e-6
}

impl Workspace {
    /// The selection as the Rotate tool knows it: its objects' uids.
    pub fn rotate_subject(&self, ed: &Editor) -> Vec<usize> {
        let mut uids: Vec<usize> = ed
            .sel_indices()
            .iter()
            .map(|&i| ed.doc.shapes[i].uid)
            .collect();
        uids.sort_unstable();
        uids
    }

    /// The point the selection turns about: the one placed for it by hand,
    /// else its center. None with nothing selected.
    pub fn rotate_reference(&self, ed: &Editor) -> Option<P> {
        let uids = self.rotate_subject(ed);
        if uids.is_empty() {
            return None;
        }
        if let Some((p, of)) = &self.view_tools.rotate.origin
            && *of == uids
        {
            return Some(*p);
        }
        let b = self.selection_bounds(ed);
        (!b.is_empty()).then(|| b.center())
    }

    /// Turn the selection `deg` about `c`, or with `copy` leave it and add
    /// a turned copy: one undo step, which Transform Again repeats about
    /// the same point.
    pub fn rotate_selected_about(&mut self, ed: &mut Editor, c: P, deg: f64, copy: bool) -> bool {
        // (A whole turn, or none: nothing to do, and no copy on top of
        // the original to be sewn twice.)
        if no_turn(deg) {
            return false;
        }
        let m = rotate_about(c, deg);
        let done = if copy {
            self.copy_selection_with(ed, m, "Copied")
        } else {
            self.transform_selected(ed, m, "Rotated")
        };
        if done {
            self.keep_last_fixed();
        }
        done
    }

    /// Open the Rotate dialog, to turn the selection about `origin` (the
    /// reference point as it is, if none is given).
    pub fn open_rotate_dialog(&mut self, ed: &mut Editor, origin: Option<P>) {
        let Some(origin) = origin.or_else(|| self.rotate_reference(ed)) else {
            return;
        };
        self.close_rotate_dialog(ed);
        self.view_tools.rotate.dialog = Some(RotateDialog {
            angle: 0.0,
            origin,
            copy: false,
            preview: false,
            fresh: true,
            base: None,
            shown: None,
        });
    }

    /// Close the Rotate dialog as Cancel does: a preview on show goes, the
    /// document back as it was.
    pub fn close_rotate_dialog(&mut self, ed: &mut Editor) {
        if let Some(d) = self.view_tools.rotate.dialog.take()
            && let Some(base) = d.base
        {
            ed.doc = base;
            ed.dirty = true;
        }
    }

    /// Whether `at` (on screen) is on the reference point, near enough to
    /// drag it.
    fn on_rotate_reference(&self, ed: &Editor, rect: Rect, at: Pos2) -> bool {
        self.rotate_reference(ed)
            .is_some_and(|c| self.view.to_screen(rect, c).distance(at) <= self.grab_radius(GRAB))
    }

    /// The Rotate tool's pointer on the canvas: a click places the
    /// reference point, a drag that begins on the point moves it, and any
    /// other turns the selection about it.
    pub fn rotate_canvas(
        &mut self,
        ed: &mut Editor,
        input: &crate::editor::input::CanvasInput,
        rect: Rect,
        mods: DragMods,
    ) {
        let primary = crate::editor::input::Button::Primary;
        let uids = self.rotate_subject(ed);
        if uids.is_empty() {
            // Nothing to turn yet: a click selects what's under the pointer.
            self.view_tools.rotate.held = None;
            self.want_cursor(Glyph::Cross(None));
            if input.clicked()
                && let Some(i) = self.hovered
            {
                self.click_select(ed, i, false, false);
            }
            return;
        }
        if input.drag_started_by(primary)
            && let Some(c) = self.rotate_reference(ed)
        {
            let start = input.press_origin
                .or(input.interact_pointer_pos())
                .unwrap_or(rect.center());
            if self.on_rotate_reference(ed, rect, start) {
                self.view_tools.rotate.held = Some(c);
            } else {
                self.begin_rotate(ed, c, self.view.to_design(rect, start));
            }
        }
        if self.view_tools.rotate.held.is_some() {
            // The point follows the pointer, landing where a click would
            // put it. It's no edit: nothing is turned, nothing to undo.
            if (input.dragged_by(primary) || input.drag_stopped())
                && let Some(pos) = input.interact_pointer_pos()
            {
                self.snap_targets(ed, None, false);
                let center = self.selection_bounds(ed).center();
                let at = self.snap_pick(self.view.to_design(rect, pos), &[center]);
                self.view_tools.rotate.held = Some(at);
                self.repaint = true;
            }
            if input.drag_stopped() || !input.primary_down() {
                self.view_tools.rotate.origin = self.view_tools.rotate.held.take().map(|p| (p, uids));
            }
            self.want_cursor(Glyph::Hollow(true));
            return;
        }
        if self.drag.is_some()
            && input.dragged_by(primary)
            && let Some(pos) = input.interact_pointer_pos()
        {
            // (The pointer sets an angle, in whole degrees: nothing for
            // it to snap to.)
            let mods = DragMods {
                snap: false,
                ..mods
            };
            self.update_drag(ed, self.view.to_design(rect, pos), mods);
            self.repaint = true;
        }
        if input.drag_stopped() {
            // Option as the button comes up decides whether it's a copy.
            if let Some(d) = &mut self.drag {
                d.copy = mods.alt && d.tool;
            }
            self.end_drag(ed);
        }
        // The cursor, as VectorCraft's: a plain crosshair to place the
        // point with, the curved arrow while turning.
        match (&self.drag, input.interact_pointer_pos()) {
            (Some(d), Some(hp)) => {
                if let DragMode::Rotate { center } = d.mode {
                    let v = hp - self.view.to_screen(rect, center);
                    self.want_cursor(Glyph::Rotate(v.y.atan2(v.x)));
                }
            }
            // (Over the point: it can be dragged.)
            (None, _) if input.hover_pos().is_some_and(|p| self.on_rotate_reference(ed, rect, p)) => {
                self.want_cursor(Glyph::Hollow(true));
            }
            _ => self.want_cursor(Glyph::Cross(None)),
        }
        if self.drag.is_some() {
            return;
        }
        // Where a click would put the point (the snap is labelled), and
        // the click itself.
        self.snap_targets(ed, None, false);
        let center = self.selection_bounds(ed).center();
        let at = if input.clicked() {
            input.interact_pointer_pos()
        } else {
            input.hover_pos().filter(|_| !input.dragged())
        };
        let Some(at) = at else { return };
        let pick = self.snap_pick(self.view.to_design(rect, at), &[center]);
        if input.clicked() {
            self.view_tools.rotate.origin = Some((pick, uids));
            // Option-click, or a double-click: the exact angle.
            if mods.alt || input.double_clicked() {
                self.open_rotate_dialog(ed, Some(pick));
            }
        }
    }

    /// The reference point's target, the line out to the pointer while
    /// turning, and the tool's hint.
    pub fn draw_rotate(&self, ed: &Editor, overlay: &mut Overlay, rect: Rect, pointer: Option<Pos2>) {
        let turning = match &self.drag {
            Some(d) => match d.mode {
                DragMode::Rotate { center } => Some(center),
                _ => None,
            },
            None => None,
        };
        let Some(c) = turning.or(self.view_tools.rotate.held).or_else(|| self.rotate_reference(ed)) else {
            self.hint(tr("Click an object to rotate it"));
            return;
        };
        if self.window().playing {
            return;
        }
        let c = self.view.to_screen(rect, c);
        if let (Some(_), Some(p)) = (turning, pointer) {
            overlay.extend(Shape::dashed_line(
                &[c, p],
                Stroke::new(1.0, CYAN),
                4.0,
                3.0,
            ));
        }
        // VectorCraft's target: a circle and a crosshair, a point wide
        // (over a halo, as the Measure tool's line is, to read on any
        // thread).
        for (w, color) in [(3.0, Color32::from_white_alpha(200)), (1.0, CYAN)] {
            let s = Stroke::new(w, color);
            overlay.circle_stroke(c, TARGET * 0.6, s);
            overlay.line_segment([c - Vec2::new(TARGET, 0.0), c + Vec2::new(TARGET, 0.0)], s);
            overlay.line_segment([c - Vec2::new(0.0, TARGET), c + Vec2::new(0.0, TARGET)], s);
        }
        self.hint(tr("Click to set the reference point · drag to rotate · Shift: 45° steps · Option: a copy · Option-click for an exact angle"),
        );
    }
}
