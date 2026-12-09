//! The Brush (B): paint a line freehand and it comes out as a smooth path,
//! sewn as a satin column at the width you choose, or as a running stitch.
//! The hand's wobble is taken out (Smoothness), sharp turns stay sharp, and
//! ending the stroke where it began closes it. After VectorCraft's
//! Paintbrush (see `bezier::fit_stroke`). Alt held as the stroke begins
//! paints it straight, and Shift keeps that to 45° steps, as the Knife's
//! straight cut does.

use crate::editor::Editor;
use crate::editor::bars::{Bar, Change};
use crate::editor::cursor::Glyph;
use crate::editor::input::{Button, CanvasInput};
use crate::editor::overlay::Overlay;
use crate::editor::workspace::Workspace;
use crate::bezier;
use crate::geom::P;
use crate::i18n::tr;
use crate::params::Kind;
use crate::tr;
use epaint::emath::{Pos2, Rect};
use epaint::{Color32, Shape, Stroke};

pub struct BrushState {
    /// Satin or Run.
    pub kind: Kind,
    /// Satin column width (mm).
    pub width_mm: f64,
    /// 0–100: how much of the hand's wobble is smoothed away.
    pub smoothness: f64,
    /// 0–100: how far the Smooth tool may move a path to smooth it.
    pub smooth_tool: f64,
    /// The stroke being painted (design units).
    samples: Vec<P>,
    /// Begun with Alt held: a straight line from the press to the pointer.
    straight: bool,
}

impl BrushState {
    /// Whether a brush stroke is currently being painted.
    pub fn active(&self) -> bool {
        !self.samples.is_empty()
    }

    /// Drop the stroke being painted (or smoothed, or erased), nothing
    /// drawn.
    pub fn call_off(&mut self) {
        self.samples.clear();
    }
}

impl Default for BrushState {
    fn default() -> Self {
        BrushState {
            kind: Kind::Satin,
            width_mm: 2.0,
            smoothness: 50.0,
            smooth_tool: 50.0,
            samples: Vec::new(),
            straight: false,
        }
    }
}

/// How much of the hand's wobble the Pencil takes out (0–100).
const PENCIL_SMOOTHNESS: f64 = 50.0;

impl BrushState {
    /// The fitting tolerance (screen points) and relaxation passes for the
    /// smoothness setting.
    fn fidelity(&self, pencil: bool) -> (f64, usize) {
        // (The Pencil has no settings: a filled shape, half smoothed; the
        // stitch type, set after, is what it sews.)
        let s = if pencil { PENCIL_SMOOTHNESS } else { self.smoothness }.clamp(0.0, 100.0) / 100.0;
        (0.6 + 7.4 * s, (s * 4.0).round() as usize)
    }
    /// How wide the line sews (mm): the satin width, or a run's thin line.
    fn sewn_width(&self) -> f64 {
        if self.kind == Kind::Satin {
            self.width_mm
        } else {
            0.5
        }
    }
}

impl Workspace {
    /// The Brush (or, `pencil`, the Pencil) on the canvas `rect`: what it
    /// paints drawn into `overlay`.
    pub fn brush(&mut self, ed: &mut Editor, input: &CanvasInput, rect: Rect, overlay: &mut Overlay, pencil: bool) {
        let px = self.view.scale as f64 / 10.0; // screen points per design unit
        let radius = if pencil { 0.75 } else { (self.brush.sewn_width() * 10.0 * px / 2.0) as f32 };
        self.want_cursor(Glyph::Brush(radius.max(1.5)));
        let color = ed.new_shape_color();
        let ink = Color32::from_rgb(color[0], color[1], color[2]);
        let (alt, shift) = (input.mods.alt, input.mods.shift);
        if input.drag_started_by(Button::Primary)
            && let Some(at) = input.press_origin
        {
            self.brush.samples = vec![self.view.to_design(rect, at)];
            self.brush.straight = alt;
        }
        if !self.brush.samples.is_empty()
            && input.dragged_by(Button::Primary)
            && let Some(pos) = input.interact_pointer_pos()
        {
            let q = self.view.to_design(rect, pos);
            let b = &mut self.brush;
            if b.straight {
                // From the press straight to the pointer.
                let from = b.samples[0];
                b.samples.truncate(1);
                b.samples.push(if shift { bezier::constrain_45(from, q) } else { q });
            } else if b.samples.last().is_none_or(|l| l.dist(q) * px >= 0.75) {
                b.samples.push(q);
            }
            self.repaint = true;
        }
        // The stroke so far, at the width it will sew.
        if self.brush.samples.len() > 1 {
            let pts: Vec<Pos2> = self
                .brush
                .samples
                .iter()
                .map(|&p| self.view.to_screen(rect, p))
                .collect();
            overlay.add(Shape::line(
                pts.clone(),
                Stroke::new((radius * 2.0).max(1.5), ink.gamma_multiply(0.55)),
            ));
            overlay.add(Shape::line(
                pts,
                Stroke::new(1.0, Color32::from_rgb(40, 140, 255)),
            ));
        }
        if input.drag_stopped() {
            let samples = std::mem::take(&mut self.brush.samples);
            if pencil {
                self.finish_pencil(ed, &samples, px);
            } else {
                self.finish_brush(ed, &samples, px);
            }
        } else if !input.dragged_by(Button::Primary) {
            self.brush.samples.clear();
        }
        self.hint(if pencil {
            tr("Draw a shape freehand: it's smoothed and filled, closed if you don't close it · Alt for a straight line")
        } else {
            tr("Paint a line: it's smoothed and sewn as satin (or a run) · end where you began to close it · Alt for a straight line (Shift: 45° steps)")
        });
    }

    /// Fit the painted samples and add the line.
    fn finish_brush(&mut self, ed: &mut Editor, samples: &[P], px: f64) {
        if samples.len() < 2 {
            return;
        }
        let length: f64 = samples.windows(2).map(|w| w[0].dist(w[1])).sum();
        if length * px < 4.0 {
            return; // a click, not a stroke
        }
        let (tol_pt, passes) = self.brush.fidelity(false);
        let tol = tol_pt / px;
        // Ending on the start (on screen) closes it.
        let closed = !self.brush.straight
            && samples.len() > 8
            && samples[0].dist(samples[samples.len() - 1]) * px < 10.0
            && length * px > 60.0;
        let sp = if self.brush.straight {
            bezier::line(samples[0], samples[samples.len() - 1]).remove(0)
        } else {
            let Some(sp) = bezier::fit_stroke(samples, tol, passes, closed) else {
                return;
            };
            sp
        };
        let n = sp.anchors.len();
        let path = vec![sp];
        let (kind, width) = (self.brush.kind, self.brush.sewn_width());
        let color = ed.new_shape_color();
        let mut idx = 0;
        match self.edit(ed, |d| {
            idx = d.add_drawing_stroke(&path, color, kind, width)?;
            Ok(())
        }) {
            Ok(()) => {
                ed.set_selection(&[idx]);
                let width = format!("{width:.1}");
                self.status = match (kind, closed) {
                    (Kind::Satin, false) => tr!(
                        "Painted a satin line {width} mm wide ({n} points).",
                        width = width,
                        n = n
                    ),
                    (Kind::Satin, true) => tr!(
                        "Painted a closed satin line {width} mm wide ({n} points).",
                        width = width,
                        n = n
                    ),
                    (_, false) => tr!("Painted a running-stitch line ({n} points).", n = n),
                    (_, true) => tr!("Painted a closed running-stitch line ({n} points).", n = n),
                };
            }
            Err(e) => self.status = tr!("Couldn't add the line: {error}", error = format!("{e:#}")),
        }
    }

    /// Fit the Pencil's samples and add the shape, filled (a straight line,
    /// which can't be, sews as a run).
    fn finish_pencil(&mut self, ed: &mut Editor, samples: &[P], px: f64) {
        if samples.len() < 2 {
            return;
        }
        let length: f64 = samples.windows(2).map(|w| w[0].dist(w[1])).sum();
        if length * px < 4.0 {
            return; // a tap, not a stroke
        }
        let fill = !self.brush.straight;
        let (tol_pt, passes) = self.brush.fidelity(true);
        let tol = tol_pt / px;
        // Filled: always closed. A line: closed when it ends where it began.
        let closed = fill
            || (!self.brush.straight
                && samples.len() > 8
                && samples[0].dist(samples[samples.len() - 1]) * px < 10.0
                && length * px > 60.0);
        let sp = if self.brush.straight {
            bezier::line(samples[0], samples[samples.len() - 1]).remove(0)
        } else {
            let Some(mut sp) = bezier::fit_stroke(samples, tol, passes, closed) else {
                return;
            };
            sp.closed = closed;
            sp
        };
        if fill && sp.anchors.len() < 3 && !sp.anchors.iter().any(|a| a.has_handles()) {
            self.status = tr("Draw round a shape to fill it.").into();
            return;
        }
        let path = vec![sp];
        let color = ed.new_shape_color();
        let kind = if fill { Kind::Fill } else { Kind::Run };
        let mut idx = 0;
        match self.edit(ed, |d| {
            idx = d.add_drawing_stroke(&path, color, kind, 0.5)?;
            Ok(())
        }) {
            Ok(()) => {
                ed.set_selection(&[idx]);
                self.status = if fill {
                    tr("Drew a filled shape.").into()
                } else {
                    tr("Drew a running-stitch line.").into()
                };
            }
            Err(e) => self.status = tr!("Couldn't add the line: {error}", error = format!("{e:#}")),
        }
    }

    /// The Brush's bar: how the line sews, its width (satin), and how
    /// smooth.
    pub fn brush_bar(&self) -> Bar {
        use crate::editor::bars::{Item, Number, Unit};
        let b = &self.brush;
        let mut items = vec![Item::Words {
            id: "kind",
            options: vec![tr("Satin").into(), tr("Run").into()],
            chosen: usize::from(b.kind != Kind::Satin),
        }];
        if b.kind == Kind::Satin {
            items.push(Item::Number(Number {
                id: "width",
                label: tr("Width").into(),
                value: b.width_mm,
                range: (0.5, 8.0),
                speed: 0.05,
                unit: Unit::Mm,
                tip: Some(tr("Satin column width. Keep it under 7 mm.").into()),
                name: None,
                late: false,
            }));
        }
        items.push(Item::Slider {
            id: "smoothness",
            label: tr("Smoothness").into(),
            value: b.smoothness,
            range: (0.0, 100.0),
            tip: tr("How much of the hand's wobble is taken out").into(),
        });
        Bar { id: "brush", items }
    }

    pub fn set_brush_option(&mut self, change: &Change) {
        match *change {
            Change::Choose("kind", k) => {
                self.brush.kind = if k == 0 { Kind::Satin } else { Kind::Run }
            }
            Change::Set("width", v) if v.is_finite() => self.brush.width_mm = v.clamp(0.5, 8.0),
            Change::Set("smoothness", v) if v.is_finite() => self.brush.smoothness = v.clamp(0.0, 100.0),
            _ => {}
        }
    }
}
