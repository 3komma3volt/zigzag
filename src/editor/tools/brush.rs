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
use crate::stitch::satin::SatinBrush;
use crate::tr;
use epaint::emath::{Pos2, Rect};
use epaint::{Color32, Shape, Stroke};

/// What the Angle of a flat or an oval brush is, where it's set (here and
/// in the Stitch panel).
pub fn angle_tip() -> &'static str {
    tr("How the brush's edge is held, like a calligraphy pen: 0° lying flat, 90° upright. Lines across the edge sew wide, lines along it narrow")
}

pub fn brush_name(brush: SatinBrush) -> &'static str {
    match brush {
        SatinBrush::Round => tr("Round"),
        SatinBrush::Flat => tr("Flat"),
        SatinBrush::Oval => tr("Oval"),
        SatinBrush::Tapered => tr("Tapered"),
    }
}

/// Preview the same width changes as the sewn column. Work in screen
/// points so a long stroke never needs resampling on every pointer move.
pub fn brush_preview(brush: SatinBrush, points: &[Pos2], width: f32, ink: Color32) -> Shape {
    brush_preview_turned(brush, 0.0, points, width, ink)
}

/// [`brush_preview`], the brush turned by `turn` degrees from the way it's
/// held (see `SatinBrush::turn_for`).
pub fn brush_preview_turned(brush: SatinBrush, turn: f64, points: &[Pos2], width: f32, ink: Color32) -> Shape {
    if points.len() < 2 {
        return Shape::Noop;
    }
    if brush == SatinBrush::Round {
        return Shape::line(points.to_vec(), Stroke::new(width, ink));
    }
    // Include the middle of a straight, two-point taper.
    let straight;
    let points = if brush == SatinBrush::Tapered && points.len() == 2 {
        straight = (0..=24)
            .map(|i| points[0].lerp(points[1], i as f32 / 24.))
            .collect::<Vec<_>>();
        &straight[..]
    } else {
        points
    };
    let len: f32 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
    let mut d = 0.0;
    let mut mesh = epaint::Mesh::default();
    for (i, &p) in points.iter().enumerate() {
        let prev = points[i.saturating_sub(1)];
        let next = points[(i + 1).min(points.len() - 1)];
        let t = (next - prev).normalized();
        d += p.distance(prev);
        let ratio = brush.turned_width_factor(P::new(t.x as f64, t.y as f64), (d / len.max(0.01)) as f64, turn);
        let side = t.rot90() * (width * ratio as f32 * 0.5);
        mesh.colored_vertex(p + side, ink);
        mesh.colored_vertex(p - side, ink);
        if i > 0 {
            let j = (i as u32 - 1) * 2;
            mesh.add_triangle(j, j + 1, j + 2);
            mesh.add_triangle(j + 1, j + 3, j + 2);
        }
    }
    Shape::mesh(mesh)
}

pub struct BrushState {
    /// Satin or Run.
    pub kind: Kind,
    /// Passes over a running stitch.
    pub repeats: u32,
    /// Cross section of new satin strokes.
    pub nib: SatinBrush,
    /// The angle a flat or an oval brush's edge is held at for new strokes,
    /// degrees (see `SatinBrush::angle`): the brush's own until it's set.
    pub angle: f64,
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
            repeats: 1,
            nib: SatinBrush::Round,
            angle: FLAT_ANGLE,
            width_mm: 2.0,
            smoothness: SMOOTHNESS,
            smooth_tool: SMOOTHNESS,
            samples: Vec::new(),
            straight: false,
        }
    }
}

/// The angle a flat brush is held at to begin with: an italic pen's.
const FLAT_ANGLE: f64 = 45.0;

/// What the Brush's and the Smooth tool's smoothness start as.
pub(crate) const SMOOTHNESS: f64 = 50.0;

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
    /// The stroke `samples` with no hook where the hand pressed or let go
    /// (`bezier::settle_ends`). Not one drawn straight: that's two points.
    fn settled(&self, samples: &[P], px: f64) -> Vec<P> {
        if self.straight {
            return samples.to_vec();
        }
        bezier::settle_ends(samples, self.fidelity(false).0 / px, px)
    }
    /// How far the brush chosen is turned from the way it's held, for the
    /// angle it's set to (none for a brush without an edge).
    fn turn(&self) -> f64 {
        self.nib.turn_for(self.angle).unwrap_or(0.0)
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
            let samples = &self.brush.samples;
            let settled = if pencil { samples.clone() } else { self.brush.settled(samples, px) };
            let pts: Vec<Pos2> = settled.iter().map(|&p| self.view.to_screen(rect, p)).collect();
            let nib = if !pencil && self.brush.kind == Kind::Satin {
                self.brush.nib
            } else {
                SatinBrush::Round
            };
            overlay.add(brush_preview_turned(
                nib,
                self.brush.turn(),
                &pts,
                (radius * 2.0).max(1.5),
                ink.gamma_multiply(0.55),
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
            // (One that closes has no ends to settle.)
            let samples = if closed { samples.to_vec() } else { self.brush.settled(samples, px) };
            let Some(sp) = bezier::fit_stroke(&samples, tol, passes, closed) else {
                return;
            };
            sp
        };
        let n = sp.anchors.len();
        let path = vec![sp];
        let repeats = self.brush.repeats;
        let (nib, turn) = (self.brush.nib, self.brush.turn());
        let (kind, width) = (self.brush.kind, self.brush.sewn_width());
        let color = ed.new_shape_color();
        let mut idx = 0;
        match self.edit(ed, |d| {
            idx = d.add_drawing_stroke(&path, color, kind, width)?;
            if kind == Kind::Run {
                d.shapes[idx].params.repeats = Some(repeats);
            } else {
                let p = &mut d.shapes[idx].params;
                p.satin_brush = (nib != SatinBrush::Round).then_some(nib);
                p.satin_brush_turn = (turn != 0.0).then_some(turn);
                // A closed drawing is a fill in the SVG. Sew its edge.
                if closed {
                    p.border = Some(true);
                    p.width = Some(width);
                }
            }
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
            use crate::editor::bars::{MenuIcon, MenuOption};
            items.push(Item::Menu {
                id: "nib",
                name: tr("Brush style").into(),
                label: brush_name(b.nib).into(),
                options: SatinBrush::ALL
                    .into_iter()
                    .map(|nib| MenuOption {
                        name: brush_name(nib).into(),
                        icon: MenuIcon::Brush(nib),
                    })
                    .collect(),
                chosen: SatinBrush::ALL.iter().position(|&nib| nib == b.nib),
            });
            // (A flat or an oval brush has an edge to hold: a calligraphy
            // pen's angle.)
            if b.nib.axis().is_some() {
                items.push(Item::Number(Number {
                    id: "angle",
                    label: tr("Angle").into(),
                    value: b.angle,
                    range: (0.0, 179.0),
                    speed: 1.0,
                    unit: Unit::Degrees,
                    tip: Some(angle_tip().into()),
                    name: None,
                    late: false,
                }));
            }
            items.push(Item::Number(Number {
                id: "width",
                label: tr("Width").into(),
                value: b.width_mm,
                range: (0.5, 8.0),
                speed: 0.05,
                unit: Unit::Mm,
                tip: Some(tr!("Satin column width. Keep it under {limit}.", limit = crate::editor::units::fmt_mm(7.0))),
                name: None,
                late: false,
            }));
        } else {
            items.push(Item::Words {
                id: "passes",
                options: vec![tr("Single").into(), tr("Double").into(), tr("Triple").into()],
                chosen: b.repeats.saturating_sub(1) as usize,
            });
        }
        items.push(Item::Slider {
            id: "smoothness",
            label: tr("Smoothness").into(),
            value: b.smoothness,
            home: SMOOTHNESS,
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
            Change::Choose("nib", k) if k < SatinBrush::ALL.len() => {
                let nib = SatinBrush::ALL[k];
                // (Another brush, held its own way to begin with.)
                if nib != self.brush.nib {
                    self.brush.angle = nib.angle(0.0).unwrap_or(FLAT_ANGLE);
                }
                self.brush.nib = nib;
            }
            Change::Set("angle", v) if v.is_finite() => self.brush.angle = v.clamp(0.0, 179.0),
            Change::Choose("passes", k) if k < 3 => self.brush.repeats = k as u32 + 1,
            Change::Set("width", v) if v.is_finite() => self.brush.width_mm = v.clamp(0.5, 8.0),
            Change::Set("smoothness", v) if v.is_finite() => self.brush.smoothness = v.clamp(0.0, 100.0),
            _ => {}
        }
    }
}
