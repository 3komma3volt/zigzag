//! The Eyedropper (E): click an object and the selection takes its thread
//! and its stitch settings, in one step. After VectorCraft's (and
//! Illustrator's):
//!
//! - A click reads the object under the pointer (locked ones too: reading
//!   changes nothing) and gives what it read to the selection. With
//!   nothing selected it's only kept.
//! - Alt-click goes the other way: the object clicked takes the look of
//!   the selection (its first object), or with nothing selected, the look
//!   last read.
//! - Shift-click reads the thread alone.
//!
//! "Stitch settings" are what Edit › Paste Stitch Settings pastes: the
//! stitch type where the object can be sewn that way, and its settings.
//! Each object keeps its place in the sewing order and where it starts and
//! ends.

use crate::editor::Editor;
use crate::editor::cursor::Glyph;
use crate::editor::icon::Icon;
use crate::editor::input::CanvasInput;
use crate::editor::objects::give_settings;
use crate::editor::workspace::Workspace;
use crate::params::Params;
use epaint::emath::Rect;

/// A look read by the Eyedropper: the stitch settings and the thread.
pub type Look = (Params, [u8; 3]);

impl Workspace {
    /// The Eyedropper on the canvas `rect`.
    pub fn eyedropper(&mut self, ed: &mut Editor, input: &CanvasInput, rect: Rect) {
        self.want_cursor(Glyph::Cross(Some(Icon::Eyedropper)));
        self.hint(
            "Click an object to give the selection its thread and stitch settings · Alt-click to give it the selection's · Shift-click for the thread alone",
        );
        // On the press, as in VectorCraft: nothing to drag.
        let pressed = input.primary_pressed() && input.is_pointer_button_down_on();
        let Some(pos) = input.interact_pointer_pos().filter(|_| pressed) else {
            return;
        };
        let q = self.view.to_design(rect, pos);
        let tol = self.tol(f64::from(self.grab_radius(6.0)));
        let (shift, alt) = (input.mods.shift, input.mods.alt);
        if alt {
            // The other way: onto the object clicked, which has to be one
            // that can be changed.
            let Some(target) = ed.pick(q, tol) else {
                return;
            };
            let from = ed.subjects().first().copied();
            if from == Some(target) {
                return;
            }
            let look = match from {
                Some(i) => Some(look_of(ed, i)),
                None => self.sample.clone(),
            };
            let Some(look) = look else {
                self.status = crate::i18n::tr("Click an object first, to read its thread and settings.").into();
                return;
            };
            self.give_look(ed, &[target], &look, shift);
            return;
        }
        // Anything that shows can be read, locked or not.
        let hit = crate::editor::hit::hit_test_where(&ed.doc.shapes, q, tol, |i| {
            ed.in_scope(i) && !ed.doc.shapes[i].params.hidden()
        })
        .or_else(|| {
            crate::editor::hit::hit_test_where(&ed.doc.shapes, q, tol, |i| !ed.doc.shapes[i].params.hidden())
        });
        let Some(src) = hit else {
            return;
        };
        let look = look_of(ed, src);
        self.sample = Some(look.clone());
        let targets: Vec<usize> = ed
            .subjects()
            .into_iter()
            .filter(|&i| i != src && ed.free(i))
            .collect();
        if targets.is_empty() {
            self.status = crate::tr!(
                "Read {object}: Alt-click an object to give it this thread and these settings.",
                object = ed.doc.shapes[src].label
            );
            return;
        }
        self.give_look(ed, &targets, &look, shift);
    }

    /// Give `targets` a look (its thread alone, if `thread_only`), as one
    /// undo step; none if they have it already.
    fn give_look(&mut self, ed: &mut Editor, targets: &[usize], look: &Look, thread_only: bool) {
        let (params, color) = look;
        let updates: Vec<(usize, crate::svg::Shape)> = targets
            .iter()
            .filter_map(|&i| {
                let mut s = ed.doc.shapes[i].clone();
                s.color = *color;
                if !thread_only {
                    give_settings(&mut s, params);
                }
                (s.color != ed.doc.shapes[i].color || s.params != ed.doc.shapes[i].params)
                    .then_some((i, s))
            })
            .collect();
        let changed = updates.len();
        if changed == 0 {
            self.status = crate::i18n::tr("Nothing to change: it's sewn that way already.").into();
            return;
        }
        let _ = self.structural(ed, |d| {
            for (i, s) in updates {
                d.shapes[i] = s;
            }
            Ok(())
        });
        self.status = if thread_only {
            crate::trn!(
                "Eyedropper: {n} object given the thread.",
                "Eyedropper: {n} objects given the thread.",
                n = changed
            )
        } else {
            crate::trn!(
                "Eyedropper: {n} object given the thread and stitch settings.",
                "Eyedropper: {n} objects given the thread and stitch settings.",
                n = changed
            )
        };
    }
}

/// Object `i`'s look.
fn look_of(ed: &Editor, i: usize) -> Look {
    let s = &ed.doc.shapes[i];
    (s.params.clone(), s.color)
}
