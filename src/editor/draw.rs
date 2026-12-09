//! Small drawings the tools share, recorded into an [`Overlay`].

use super::overlay::Overlay;
use epaint::emath::{Pos2, Vec2};
use epaint::{Color32, Shape, Stroke};

/// A connection's green (the thread's way from one object to the next).
pub const ROUTE_RGB: [u8; 3] = [40, 220, 150];

/// How long a line's arrowhead is (points; its two sides half as wide).
pub const LINE_ARROW: f32 = 13.0;

/// A line with an arrowhead at its end: the way a fill's rows run. Over
/// a dark edge, as a connection is: it lies over any thread colour.
pub fn draw_line_arrow(overlay: &mut Overlay, on: &[Pos2], stroke: Stroke) {
    let [.., before, end] = on else {
        return;
    };
    let d = (*end - *before).normalized() * LINE_ARROW;
    let side = Vec2::new(-d.y, d.x) * 0.5;
    let head = vec![*end - d + side, *end, *end - d - side];
    let edge = Stroke::new(stroke.width + 1.6, Color32::from_rgba_unmultiplied(0, 0, 0, 130));
    for pen in [edge, stroke] {
        overlay.add(Shape::line(on.to_vec(), pen));
        overlay.add(Shape::line(head.clone(), pen));
    }
}

/// A connection: the routes' green over a dark edge (it lies over any
/// thread colour), with a dot at each end, where the thread leaves one
/// object and begins the next.
pub fn draw_route(overlay: &mut Overlay, pts: &[Pos2]) {
    let [r, g, b] = ROUTE_RGB;
    let green = Color32::from_rgb(r, g, b);
    let edge = Color32::from_rgba_unmultiplied(0, 0, 0, 150);
    overlay.add(Shape::line(pts.to_vec(), Stroke::new(3.0, edge)));
    overlay.extend(Shape::dashed_line(pts, Stroke::new(1.5, green), 6.0, 3.0));
    for q in [pts.first(), pts.last()].into_iter().flatten() {
        overlay.circle_filled(*q, 4.0, edge);
        overlay.circle_filled(*q, 3.0, green);
    }
}

/// An icon's line weight in a box `side` points across: a whole number of
/// screen pixels, so that every line of every icon is as heavy as the next
/// (a line a fraction of a pixel wide is drawn soft, and looks thinner).
pub fn line_width(side: f32, pixels_per_point: f32) -> f32 {
    if !pixels_per_point.is_finite() || pixels_per_point <= 0.0 {
        return (side / 11.5).clamp(1.1, 1.8);
    }
    // (11.5: the tool strip's, the toolbar's and the panels' icons, ~15–17
    // points, all come out the same, at 1× and on a Retina screen.)
    ((side / 11.5).clamp(1.1, 1.8) * pixels_per_point).round().max(1.0) / pixels_per_point
}
