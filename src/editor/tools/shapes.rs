//! The Shape tools, like Illustrator's: Rectangle (M), Ellipse (L), Polygon,
//! Star and Line (\). Drag to draw from a corner; Option draws from the
//! center; Shift makes a square or circle (or keeps a polygon upright, a line
//! at 45°). While dragging a polygon or star, ↑/↓ add or remove sides or
//! points. Click without dragging to type an exact size. Right-click the tool
//! (or use the bar at the top of the canvas) to pick the shape.

use crate::bezier::{self, BezPath};
use crate::editor::Editor;
use crate::editor::bars::{Bar, Change};
use crate::editor::cursor::Glyph;
use crate::editor::icon::Icon;
use crate::editor::input::{Button, CanvasInput};
use crate::editor::overlay::Overlay;
use crate::editor::tool::Tool;
use crate::editor::workspace::Workspace;
use crate::geom::P;
use crate::i18n::{tr, trc};
use crate::params::Kind;
use crate::{tr, trn};
use epaint::emath::{Pos2, Rect, Vec2};
use epaint::{Color32, Shape, Stroke};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ShapeKind {
    #[default]
    Rect,
    Ellipse,
    Polygon,
    Star,
    Line,
}

pub const KINDS: [ShapeKind; 5] = [
    ShapeKind::Rect,
    ShapeKind::Ellipse,
    ShapeKind::Polygon,
    ShapeKind::Star,
    ShapeKind::Line,
];

impl ShapeKind {
    /// Its name, in English: also a key (translated where it's shown,
    /// `tr(kind.name())`).
    pub fn name(self) -> &'static str {
        match self {
            ShapeKind::Rect => "Rectangle",
            ShapeKind::Ellipse => "Ellipse",
            ShapeKind::Polygon => "Polygon",
            ShapeKind::Star => "Star",
            ShapeKind::Line => "Line",
        }
    }
    pub fn icon(self) -> Icon {
        match self {
            ShapeKind::Rect => Icon::ShapeRect,
            ShapeKind::Ellipse => Icon::ShapeEllipse,
            ShapeKind::Polygon => Icon::ShapePolygon,
            ShapeKind::Star => Icon::ShapeStar,
            ShapeKind::Line => Icon::ShapeLine,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            ShapeKind::Rect => "M",
            ShapeKind::Ellipse => "L",
            ShapeKind::Line => "\\",
            _ => "",
        }
    }
}

/// Exact sizes typed in after a click (mm): width/height, or radius.
#[derive(Clone, Copy, Debug)]
pub struct ShapeDialog {
    pub kind: ShapeKind,
    pub center: P,
    pub a: f64,
    pub b: f64,
}

pub struct ShapeState {
    pub kind: ShapeKind,
    /// Rectangle corner radius (mm).
    pub corner_mm: f64,
    pub sides: usize,
    pub points: usize,
    /// A star's notches, as a share of its radius.
    pub inner: f64,
    pub drag: Option<P>,
    /// Shift and Option during the drag.
    pub mods: (bool, bool),
    pub dialog: Option<ShapeDialog>,
    /// The last typed size, offered next time (mm).
    pub last: (f64, f64),
}

impl Default for ShapeState {
    fn default() -> Self {
        ShapeState {
            kind: ShapeKind::Rect,
            corner_mm: 0.0,
            sides: 6,
            points: 5,
            inner: 0.5,
            drag: None,
            mods: (false, false),
            dialog: None,
            last: (20.0, 20.0),
        }
    }
}

impl ShapeState {
    pub fn cancel(&mut self) {
        self.drag = None;
        self.dialog = None;
    }

    /// The shape for a drag from `a` to `b` (design units).
    pub fn build(&self, a: P, b: P, shift: bool, alt: bool) -> BezPath {
        let up = -std::f64::consts::FRAC_PI_2;
        match self.kind {
            ShapeKind::Rect | ShapeKind::Ellipse => {
                let mut d = b - a;
                if shift {
                    let s = d.x.abs().max(d.y.abs());
                    d = P::new(s * d.x.signum(), s * d.y.signum());
                }
                let (p0, p1) = if alt { (a - d, a + d) } else { (a, a + d) };
                if self.kind == ShapeKind::Rect {
                    bezier::rect(p0, p1, self.corner_mm * 10.0)
                } else {
                    bezier::ellipse(p0, p1)
                }
            }
            ShapeKind::Polygon | ShapeKind::Star => {
                let r = (b - a).len();
                let rot = if shift {
                    up
                } else {
                    (b - a).y.atan2((b - a).x)
                };
                if self.kind == ShapeKind::Polygon {
                    bezier::polygon(a, r, self.sides, rot)
                } else {
                    bezier::star(a, r, r * self.inner, self.points, rot)
                }
            }
            ShapeKind::Line => {
                let b = if shift { bezier::constrain_45(a, b) } else { b };
                if alt {
                    bezier::line(a * 2.0 - b, b)
                } else {
                    bezier::line(a, b)
                }
            }
        }
    }

    /// The shape from a typed size, centered on `c`.
    pub fn build_exact(&self, d: &ShapeDialog) -> BezPath {
        let (a, b) = (d.a * 10.0, d.b * 10.0);
        let c = d.center;
        let up = -std::f64::consts::FRAC_PI_2;
        match d.kind {
            ShapeKind::Rect => bezier::rect(
                c - P::new(a / 2.0, b / 2.0),
                c + P::new(a / 2.0, b / 2.0),
                self.corner_mm * 10.0,
            ),
            ShapeKind::Ellipse => {
                bezier::ellipse(c - P::new(a / 2.0, b / 2.0), c + P::new(a / 2.0, b / 2.0))
            }
            ShapeKind::Polygon => bezier::polygon(c, a, self.sides, up),
            ShapeKind::Star => bezier::star(c, a, a * self.inner, self.points, up),
            ShapeKind::Line => {
                let t = d.b.to_radians();
                let half = P::new(t.cos(), -t.sin()) * (a / 2.0);
                bezier::line(c - half, c + half)
            }
        }
    }
}

fn describe(kind: ShapeKind, path: &BezPath, s: &ShapeState) -> String {
    let b = bezier::bounds(path);
    match kind {
        ShapeKind::Rect | ShapeKind::Ellipse => crate::editor::units::fmt_size(b.width(), b.height()),
        ShapeKind::Polygon => trn!(
            "{size} across · {n} side",
            "{size} across · {n} sides",
            n = s.sides,
            size = crate::editor::units::fmt(b.width())
        ),
        ShapeKind::Star => trn!(
            "{size} across · {n} point",
            "{size} across · {n} points",
            n = s.points,
            size = crate::editor::units::fmt(b.width())
        ),
        ShapeKind::Line => {
            let Some([p0, p1, ..]) = path.first().map(|sp| sp.anchors.as_slice()) else {
                return String::new();
            };
            let d = p1.p - p0.p;
            format!(
                "{} · {:.0}°",
                crate::editor::units::fmt(d.len()),
                (-d.y.atan2(d.x).to_degrees()).round() + 0.0
            )
        }
    }
}

const ACCENT: Color32 = Color32::from_rgb(40, 140, 255);

impl ShapeState {
    /// Drop the shape being dragged out, nothing drawn.
    pub fn call_off(&mut self) {
        self.drag = None;
    }
}

impl Workspace {
    /// The Shape tools on the canvas `rect`: the shape being dragged out
    /// drawn into `overlay`.
    pub fn shapes(&mut self, ed: &mut Editor, input: &CanvasInput, rect: Rect, overlay: &mut Overlay) {
        self.want_cursor(Glyph::Cross(Some(self.shapes.kind.icon())));
        let (shift, alt) = (input.mods.shift, input.mods.alt);
        self.snap_targets(ed, None, false);
        if input.drag_started_by(Button::Primary)
            && let Some(at) = input.press_origin
        {
            self.shapes.drag =
                Some(self.snap_point(self.view.to_design(rect, at), None, false, &[]));
        }
        // Before pressing: where the shape would start.
        if self.shapes.drag.is_none()
            && let Some(h) = input.hover_pos()
        {
            self.snap_point(self.view.to_design(rect, h), None, false, &[]);
        }
        if let Some(a) = self.shapes.drag {
            if let Some(pos) = input.interact_pointer_pos().or(input.hover_pos()) {
                // Shift and Option as they were while the button was down: they
                // are often let go in the same instant as the mouse.
                let (shift, alt) = if input.drag_stopped() {
                    self.shapes.mods
                } else {
                    self.shapes.mods = (shift, alt);
                    (shift, alt)
                };
                // Lines, polygons and stars leave their start at an angle: rays
                // from it guide them; boxes just line up.
                let from = matches!(
                    self.shapes.kind,
                    ShapeKind::Line | ShapeKind::Polygon | ShapeKind::Star
                )
                .then_some(a);
                let b = self.snap_point(self.view.to_design(rect, pos), from, false, &[a]);
                let path = self.shapes.build(a, b, shift, alt);
                let to = |p: P| self.view.to_screen(rect, p);
                for sp in &path {
                    for (i, j) in sp.segments() {
                        let pts: Vec<Pos2> = bezier::sample(&sp.cubic(i, j), 24)
                            .into_iter()
                            .map(to)
                            .collect();
                        overlay.add(Shape::line(pts, Stroke::new(1.5, ACCENT)));
                    }
                }
                overlay.label(pos + Vec2::new(14.0, 14.0), describe(self.shapes.kind, &path, &self.shapes));
                if input.drag_stopped() {
                    self.shapes.drag = None;
                    let big = (to(b) - to(a)).length() > 4.0;
                    if big {
                        self.add_shape(ed, &path);
                    }
                }
                self.repaint = true;
            } else if input.drag_stopped() || !input.dragged_by(Button::Primary) {
                self.shapes.drag = None;
            }
        }
        if input.clicked()
            && let Some(at) = input.interact_pointer_pos()
        {
            // A click: type the size.
            let (a, b) = match self.shapes.kind {
                ShapeKind::Polygon | ShapeKind::Star => (self.shapes.last.0 / 2.0, 0.0),
                ShapeKind::Line => (self.shapes.last.0, 0.0),
                _ => self.shapes.last,
            };
            self.shapes.dialog = Some(ShapeDialog {
                kind: self.shapes.kind,
                center: self.snap_point(self.view.to_design(rect, at), None, false, &[]),
                a,
                b,
            });
        }
        self.hint(tr(
            "Drag to draw · Option: from the center · Shift: square, circle, upright or 45° · arrow keys while dragging: sides or points · click to type a size",
        ));
    }

    /// Up/Down while dragging a polygon or star: `step` more (or fewer)
    /// sides or points. True if it was taken (the window counts the keys).
    pub fn shape_step(&mut self, step: i32) -> bool {
        if self.tool != Tool::Shape || self.shapes.drag.is_none() {
            return false;
        }
        let s = &mut self.shapes;
        match s.kind {
            ShapeKind::Polygon => s.sides = (s.sides as i32 + step).clamp(3, 24) as usize,
            ShapeKind::Star => s.points = (s.points as i32 + step).clamp(3, 24) as usize,
            _ => {}
        }
        step != 0
    }

    /// Add a drawn shape as a new object and select it.
    pub fn add_shape(&mut self, ed: &mut Editor, path: &BezPath) {
        let closed = path.first().is_some_and(|sp| sp.closed);
        let kind = if closed { Kind::Fill } else { Kind::Run };
        let color = ed.new_shape_color();
        let what = describe(self.shapes.kind, path, &self.shapes);
        let shape = self.shapes.kind;
        let inner = self.shapes.inner;
        let mut idx = 0;
        match self.edit(ed, |d| {
            idx = match shape {
                ShapeKind::Star => d.add_radial_shape(path, color, Some(inner))?,
                ShapeKind::Polygon => d.add_radial_shape(path, color, None)?,
                _ => d.add_drawing_path(path, color, kind)?,
            };
            Ok(())
        }) {
            Ok(()) => {
                ed.set_selection(&[idx]);
                self.status = match shape {
                    ShapeKind::Rect => tr!("Drew a rectangle ({what}).", what = what),
                    ShapeKind::Ellipse => tr!("Drew an ellipse ({what}).", what = what),
                    ShapeKind::Polygon => tr!("Drew a polygon ({what}).", what = what),
                    ShapeKind::Star => tr!("Drew a star ({what}).", what = what),
                    ShapeKind::Line => tr!("Drew a line ({what}).", what = what),
                };
            }
            Err(e) => self.status = tr!("Couldn't add the shape: {error}", error = format!("{e:#}")),
        }
    }

    /// The Shape tools' bar: which shape, and its settings.
    pub fn shape_bar(&self) -> Bar {
        use crate::editor::bars::{IconOption, Item, Number, Unit};
        let s = &self.shapes;
        let mut items = vec![Item::Icons {
            id: "kind",
            options: KINDS
                .iter()
                .map(|k| {
                    let name = tr(k.name());
                    let tip = if k.key().is_empty() {
                        name.to_string()
                    } else {
                        format!("{} ({})", name, k.key())
                    };
                    IconOption { icon: k.icon(), name: name.into(), tip: Some(tip) }
                })
                .collect(),
            chosen: KINDS.iter().position(|&k| k == s.kind).unwrap_or(0),
        }];
        let number = |id, label: &str, value, range, speed, unit| {
            Item::Number(Number::new(id, label, value, range, speed, unit))
        };
        match s.kind {
            ShapeKind::Rect => {
                items.push(number("corners", tr("Corners"), s.corner_mm, (0.0, 50.0), 0.1, Unit::Length))
            }
            ShapeKind::Polygon => {
                items.push(number("sides", tr("Sides"), s.sides as f64, (3.0, 24.0), 1.0, Unit::Count))
            }
            ShapeKind::Star => {
                items.push(number(
                    "points",
                    trc("star", "Points"),
                    s.points as f64,
                    (3.0, 24.0),
                    1.0,
                    Unit::Count,
                ));
                items.push(number("inner", tr("Inner"), s.inner * 100.0, (10.0, 95.0), 1.0, Unit::Percent));
            }
            _ => {}
        }
        Bar { id: "shape", items }
    }

    pub fn set_shape_option(&mut self, change: &Change) {
        let s = &mut self.shapes;
        match *change {
            Change::Choose("kind", k) => {
                if let Some(&kind) = KINDS.get(k) {
                    s.kind = kind;
                }
            }
            Change::Set("corners", v) if v.is_finite() => s.corner_mm = v.clamp(0.0, 50.0),
            Change::Set("sides", v) if v.is_finite() => s.sides = (v.round() as i64).clamp(3, 24) as usize,
            Change::Set("points", v) if v.is_finite() => s.points = (v.round() as i64).clamp(3, 24) as usize,
            Change::Set("inner", v) if v.is_finite() => s.inner = (v / 100.0).clamp(0.10, 0.95),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_exact_line_uses_degrees_not_tens_of_degrees() {
        let s = ShapeState::default();
        let d = ShapeDialog {
            kind: ShapeKind::Line,
            center: P::new(50.0, 50.0),
            a: 20.0, // 20 mm = 200 units
            b: 90.0, // 90 degrees (vertical)
        };
        let path = s.build_exact(&d);
        let a = &path[0].anchors;
        let delta = a[1].p - a[0].p;
        assert!(delta.x.abs() < 1e-6, "90° line should be vertical, got {delta:?}");
        assert!((delta.y + 200.0).abs() < 1e-6, "length should be 200 units upward, got {delta:?}");
    }
}
