//! What a tool draws over the canvas (points, handles, guides, the path
//! being drawn, labels), recorded rather than drawn: the window that
//! shows the canvas draws it however it draws (the studio hands the shapes
//! to egui's painter; a native app draws them with `editor::render`).
//!
//! The shapes are epaint's (egui's drawing layer: no windows or widgets).
//! Text is kept as words, laid out when drawn, as only the window has the
//! fonts.

use epaint::emath::{Align2, Pos2, Rect, Vec2};
use epaint::{Color32, CornerRadius, Shape, Stroke, StrokeKind};

/// A line round a loop. egui draws a closed line's corners as miters of
/// any length: where a traced outline turns back on itself in a hair-thin
/// tip, a spike across the canvas. An open line's sharp corners it cuts
/// off, so a loop with one is drawn as an open line that ends where it
/// began, halfway along its longest side.
pub fn loop_line(mut pts: Vec<Pos2>, stroke: Stroke) -> Shape {
    let n = pts.len();
    let side = |k: usize| pts[(k + 1) % n] - pts[k];
    if (0..n).all(|k| side(k).dot(side((k + 1) % n)) >= 0.0) {
        return Shape::closed_line(pts, stroke);
    }
    let longest = (0..n)
        .max_by(|&a, &b| side(a).length_sq().total_cmp(&side(b).length_sq()))
        .unwrap_or(0);
    let middle = pts[longest] + side(longest) * 0.5;
    pts.rotate_left((longest + 1) % n);
    pts.insert(0, middle);
    pts.push(middle);
    Shape::line(pts, stroke)
}

/// One thing drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Shape(Shape),
    /// Words in a filled box: `anchor` says which corner (or side) of the
    /// box is at `at`.
    Label {
        at: Pos2,
        anchor: Align2,
        text: String,
        /// Its font's size, points.
        size: f32,
        color: Color32,
        fill: Color32,
        /// Room round the words, in all (both sides together).
        pad: Vec2,
        radius: f32,
        /// Kept inside this (on the canvas, say), moved in if it would
        /// stick out.
        keep_in: Option<Rect>,
    },
}

/// What's drawn over the canvas this frame, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overlay {
    pub marks: Vec<Mark>,
}

impl Overlay {
    /// The shapes to draw, labels laid out by `layout` (words, font size,
    /// color → the laid-out words): the one place a label becomes shapes,
    /// for every window that draws the overlay.
    pub fn into_shapes(
        self,
        mut layout: impl FnMut(String, f32, Color32) -> std::sync::Arc<epaint::Galley>,
    ) -> Vec<Shape> {
        let mut out = Vec::with_capacity(self.marks.len());
        for mark in self.marks {
            match mark {
                Mark::Shape(s) => out.push(s),
                Mark::Label { at, anchor, text, size, color, fill, pad, radius, keep_in } => {
                    let galley = layout(text, size, color);
                    let mut bg = anchor.anchor_size(at, galley.size() + pad);
                    if let Some(k) = keep_in {
                        let x = bg.min.x.min(k.right() - bg.width()).max(k.left());
                        let y = bg.min.y.min(k.bottom() - bg.height()).max(k.top());
                        bg = bg.translate(Pos2::new(x, y) - bg.min);
                    }
                    if fill != Color32::TRANSPARENT {
                        out.push(Shape::rect_filled(bg, radius, fill));
                    }
                    out.push(Shape::galley(bg.min + pad / 2.0, galley, color));
                }
            }
        }
        out
    }

    pub fn add(&mut self, shape: impl Into<Shape>) {
        self.marks.push(Mark::Shape(shape.into()));
    }

    pub fn extend(&mut self, shapes: impl IntoIterator<Item = Shape>) {
        self.marks.extend(shapes.into_iter().map(Mark::Shape));
    }

    pub fn line_segment(&mut self, points: [Pos2; 2], stroke: impl Into<Stroke>) {
        self.add(Shape::line_segment(points, stroke));
    }

    pub fn circle(&mut self, center: Pos2, radius: f32, fill: impl Into<Color32>, stroke: impl Into<Stroke>) {
        self.add(Shape::circle_filled(center, radius, fill));
        self.add(Shape::circle_stroke(center, radius, stroke));
    }

    pub fn circle_filled(&mut self, center: Pos2, radius: f32, fill: impl Into<Color32>) {
        self.add(Shape::circle_filled(center, radius, fill));
    }

    pub fn circle_stroke(&mut self, center: Pos2, radius: f32, stroke: impl Into<Stroke>) {
        self.add(Shape::circle_stroke(center, radius, stroke));
    }

    pub fn rect_filled(&mut self, rect: Rect, radius: impl Into<CornerRadius>, fill: impl Into<Color32>) {
        self.add(Shape::rect_filled(rect, radius, fill));
    }

    pub fn rect_stroke(
        &mut self,
        rect: Rect,
        radius: impl Into<CornerRadius>,
        stroke: impl Into<Stroke>,
        kind: StrokeKind,
    ) {
        self.add(Shape::rect_stroke(rect, radius, stroke, kind));
    }

    /// An arrow from `origin` along `vec`, its head a quarter as long
    /// (as egui's painter draws one).
    pub fn arrow(&mut self, origin: Pos2, vec: Vec2, stroke: impl Into<Stroke>) {
        let stroke = stroke.into();
        let rot = epaint::emath::Rot2::from_angle(std::f32::consts::TAU / 10.0);
        let tip_length = vec.length() / 4.0;
        let tip = origin + vec;
        let dir = vec.normalized();
        self.line_segment([origin, tip], stroke);
        self.line_segment([tip, tip - tip_length * (rot * dir)], stroke);
        self.line_segment([tip, tip - tip_length * (rot.inverse() * dir)], stroke);
    }

    /// Words alone, no box: `anchor` says which corner of them is at `at`.
    pub fn text(&mut self, at: Pos2, anchor: Align2, text: String, size: f32, color: Color32) {
        self.marks.push(Mark::Label {
            at,
            anchor,
            text,
            size,
            color,
            fill: Color32::TRANSPARENT,
            pad: Vec2::ZERO,
            radius: 0.0,
            keep_in: None,
        });
    }

    /// White words on a dark box, its top-left corner at `at` (a reading
    /// beside the pointer: a length, an angle).
    pub fn label(&mut self, at: Pos2, text: String) {
        self.marks.push(Mark::Label {
            at,
            anchor: Align2::LEFT_TOP,
            text,
            size: 12.0,
            color: Color32::WHITE,
            fill: Color32::from_black_alpha(190),
            pad: Vec2::new(10.0, 6.0),
            radius: 4.0,
            keep_in: None,
        });
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }
}

/// The few things of the window's look that the tools draw in, told by
/// the window each frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The canvas around the design.
    pub desk: Color32,
    /// What's picked or active.
    pub accent: Color32,
    /// Something wrong, or the end of a thread.
    pub error: Color32,
    /// Words that say less (a grid's labels).
    pub secondary: Color32,
    /// The bars' background.
    pub toolbar: Color32,
    /// Physical pixels per point on the screen the canvas is on.
    pub pixels_per_point: f32,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            desk: Color32::from_gray(232),
            accent: Color32::from_rgb(10, 132, 255),
            error: Color32::from_rgb(255, 59, 48),
            secondary: Color32::from_gray(110),
            toolbar: Color32::from_gray(246),
            pixels_per_point: 1.0,
        }
    }
}
