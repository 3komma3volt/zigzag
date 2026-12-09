//! Small line icons in the spirit of SF Symbols, painted with egui so they
//! stay crisp at any scale and take the current text color. Drawn by the
//! core (`zigzag::editor::icon::draw`), so every window has the same ones.

use eframe::egui::{Color32, Painter, Pos2, Rect, Vec2};

pub use zigzag::editor::icon::{COMMENT_STROKE, Icon, Rows, line_width};

/// Paint `icon` in `r`, in color `c`.
pub fn paint(p: &Painter, r: Rect, icon: Icon, c: Color32) {
    let mut o = zigzag::editor::overlay::Overlay::default();
    zigzag::editor::icon::draw(&mut o, r, icon, c, p.pixels_per_point());
    crate::canvas::paint_overlay(p, o);
}

/// The dots a floating bar is dragged by: two columns of three (`upright`)
/// or three columns of two, centered on `at`.
pub fn grip_dots(p: &Painter, at: Pos2, upright: bool, c: Color32) {
    let (cols, rows) = if upright { (2, 3) } else { (3, 2) };
    let gap = 5.0;
    for i in 0..cols {
        for j in 0..rows {
            let o = Vec2::new(
                (i as f32 - (cols - 1) as f32 / 2.0) * gap,
                (j as f32 - (rows - 1) as f32 / 2.0) * gap,
            );
            p.circle_filled(at + o, 1.4, c);
        }
    }
}
