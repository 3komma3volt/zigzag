//! What's drawn under and over the work on the canvas that isn't a tool's:
//! the grid, its labels, and the needle points.

use super::overlay::{Look, Mark, Overlay};
use super::view::View;
use crate::design::Design;
use crate::geom::P;
use crate::svg::{Geometry, Shape};
use epaint::emath::{Align2, Pos2, Rect, Vec2};
use epaint::{Color32, Stroke};

/// The grid at this zoom, in design units: its minor step and its
/// labelled major step, at nice steps of the current unit (see
/// [`crate::editor::units::Unit::grid`]).
pub fn grid_steps(view: &View) -> (f64, f64) {
    let u = crate::editor::units::current();
    let (minor, major) = u.grid(view.scale as f64);
    (u.to_units(minor), u.to_units(major))
}

/// Grid lines every minor step, stronger every major one (in the current
/// unit, from the hoop's center). Their labels go on top of the design
/// ([`draw_grid_labels`]).
pub fn draw_grid(overlay: &mut Overlay, rect: Rect, view: &View) {
    let (step, major) = grid_steps(view);
    let minor_c = Color32::from_black_alpha(22);
    let major_c = Color32::from_black_alpha(50);
    for (v, s, horizontal) in grid_lines(rect, view, step) {
        let c = if on_step(v, major) { major_c } else { minor_c };
        let ends = if horizontal {
            [Pos2::new(rect.left(), s), Pos2::new(rect.right(), s)]
        } else {
            [Pos2::new(s, rect.top()), Pos2::new(s, rect.bottom())]
        };
        overlay.line_segment(ends, Stroke::new(1.0, c));
    }
}

/// The major grid lines' values along the canvas's top and left edges,
/// and the unit in the corner where they meet.
pub fn draw_grid_labels(overlay: &mut Overlay, rect: Rect, view: &View, look: &Look) {
    let u = crate::editor::units::current();
    let major = grid_steps(view).1;
    let mut tag = |at: Pos2, text: String| {
        overlay.marks.push(Mark::Label {
            at,
            anchor: Align2::LEFT_TOP,
            text,
            size: 10.0,
            color: look.secondary,
            fill: look.toolbar.gamma_multiply(0.85),
            pad: Vec2::new(6.0, 2.0),
            radius: 3.0,
            keep_in: None,
        });
    };
    for (v, s, horizontal) in grid_lines(rect, view, major) {
        if horizontal && s > rect.top() + 18.0 {
            tag(Pos2::new(rect.left() + 2.0, s + 2.0), u.number(u.amount(v)));
        } else if !horizontal && s > rect.left() + 24.0 {
            tag(Pos2::new(s + 2.0, rect.top() + 2.0), u.number(u.amount(v)));
        }
    }
    tag(
        rect.left_top() + Vec2::new(2.0, 2.0),
        u.suffix().to_string(),
    );
}

/// Is `v` a whole number of `step`s?
fn on_step(v: f64, step: f64) -> bool {
    let k = v / step;
    (k - k.round()).abs() < 1e-6
}

/// The grid lines `step` apart across `rect`: (design value, screen
/// coordinate, horizontal). Counted from zero, so they fall on whole steps.
pub fn grid_lines(rect: Rect, view: &View, step: f64) -> Vec<(f64, f32, bool)> {
    if !step.is_finite() || step <= 0.0 || !view.scale.is_finite() || view.scale <= 0.0 {
        return Vec::new();
    }
    let a = view.to_design(rect, rect.left_top());
    let b = view.to_design(rect, rect.right_bottom());
    if !a.x.is_finite() || !a.y.is_finite() || !b.x.is_finite() || !b.y.is_finite() {
        return Vec::new();
    }
    const MAX_LINES: i64 = 2000;
    let mut out = Vec::new();
    let kx0 = (a.x / step).floor();
    let kx1 = (b.x / step).floor();
    if kx0.is_finite() && kx1.is_finite() && kx1 - kx0 <= MAX_LINES as f64 {
        for k in (kx0 as i64)..=(kx1 as i64) {
            let x = k as f64 * step;
            out.push((x, view.to_screen(rect, P::new(x, 0.0)).x, false));
        }
    }
    let ky0 = (a.y / step).floor();
    let ky1 = (b.y / step).floor();
    if ky0.is_finite() && ky1.is_finite() && ky1 - ky0 <= MAX_LINES as f64 {
        for k in (ky0 as i64)..=(ky1 as i64) {
            let y = k as f64 * step;
            out.push((y, view.to_screen(rect, P::new(0.0, y)).y, true));
        }
    }
    out
}

/// Needle penetration points (only drawn when zoomed in enough to see them).
pub fn draw_points(overlay: &mut Overlay, rect: Rect, view: &View, d: &Design, limit: usize) {
    let r = (view.scale * 0.12).clamp(1.0, 2.5);
    let cull = rect.expand(4.0);
    let vis_min = view.to_design(rect, cull.min);
    let vis_max = view.to_design(rect, cull.max);
    let mut left = limit;
    for blk in &d.blocks {
        let c = Color32::from_rgb(
            255 - blk.color[0] / 2,
            255 - blk.color[1] / 2,
            255 - blk.color[2] / 2,
        );
        for run in &blk.runs {
            let take = run.pts.len().min(left);
            for &p in &run.pts[..take] {
                if p.x >= vis_min.x && p.x <= vis_max.x && p.y >= vis_min.y && p.y <= vis_max.y {
                    let s = view.to_screen(rect, p);
                    if cull.contains(s) {
                        overlay.circle_filled(s, r, c);
                    }
                }
            }
            left = left.saturating_sub(run.pts.len());
            if left == 0 {
                return;
            }
        }
    }
}

/// Outline of a shape's source geometry, for selection highlighting.
pub fn draw_outline(
    overlay: &mut Overlay,
    rect: Rect,
    clip: Rect,
    view: &View,
    shape: &Shape,
    stroke: Stroke,
) {
    let mut kept: Vec<Pos2> = Vec::new();
    let mut dashes: Vec<epaint::Shape> = Vec::new();
    let mut emit = |pts: &[P], closed: bool| {
        // A traced outline packs many points into each pixel on screen:
        // project and decimate in one pass without intermediate allocations.
        kept.clear();
        for &dp in pts {
            let p = view.to_screen(rect, dp);
            if kept.last().is_none_or(|l: &Pos2| l.distance(p) >= 0.75) {
                kept.push(p);
            }
        }
        if closed && let Some(&f) = kept.first() {
            kept.push(f);
        }
        dashes.clear();
        super::stitches::dashed_within(&mut dashes, &kept, clip, stroke, 6.0, 4.0);
        overlay.extend(dashes.drain(..));
    };
    match &shape.geometry {
        Geometry::Fill { rings, .. } => {
            for r in rings {
                emit(r, true);
            }
        }
        Geometry::Stroke { lines, .. } => {
            for (l, c) in lines {
                emit(l, *c);
            }
        }
    }
}

/// For a selected satin: its two rails and a few stitch directions, so you can
/// see how the column was laid out (especially for automatic satins).
pub fn draw_rails(overlay: &mut Overlay, rect: Rect, view: &View, info: &crate::editor::SatinInfo) {
    let accent = Color32::from_rgb(200, 120, 255);
    for (a, b) in &info.rails {
        for rail in [a, b] {
            let pts: Vec<Pos2> = rail.iter().map(|&p| view.to_screen(rect, p)).collect();
            overlay.add(epaint::Shape::line(pts, Stroke::new(1.5, accent)));
        }
    }
    let rung = Stroke::new(1.0, accent.gamma_multiply(0.6));
    for &(a, b) in &info.rungs {
        overlay.line_segment([view.to_screen(rect, a), view.to_screen(rect, b)], rung);
    }
}
