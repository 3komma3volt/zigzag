//! The canvas's view of the design: which point is at its center, and
//! how close in it is. Screen positions are in points, the window's or
//! the view's own, as `emath` (egui's math, no UI) has them.

use crate::geom::P;
use epaint::emath::{Pos2, Rect, Vec2};

/// Maps design units (0.1 mm, y down) to screen points.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Design point (units) shown at the canvas center.
    pub center: P,
    /// Screen points per millimetre.
    pub scale: f32,
}

impl Default for View {
    fn default() -> Self {
        View {
            center: P::default(),
            scale: 8.0,
        }
    }
}

impl View {
    pub fn to_screen(self, rect: Rect, p: P) -> Pos2 {
        let d = (p - self.center) * (self.scale as f64 / 10.0);
        rect.center() + Vec2::new(d.x as f32, d.y as f32)
    }
    pub fn to_design(self, rect: Rect, s: Pos2) -> P {
        let scale = if self.scale.is_finite() && self.scale > 0.0 {
            self.scale as f64
        } else {
            1.0
        };
        let d = s - rect.center();
        self.center + P::new(d.x as f64, d.y as f64) * (10.0 / scale)
    }
    /// Zoom by `factor`, keeping the design point under `anchor` fixed.
    pub fn zoom_at(&mut self, rect: Rect, anchor: Pos2, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let before = self.to_design(rect, anchor);
        self.scale = (self.scale * factor).clamp(1.0, 120.0);
        let after = self.to_design(rect, anchor);
        self.center = self.center + (before - after);
    }
    /// Scale by `factor` about the canvas center (the interface changing
    /// size under a design that isn't to).
    pub fn rescale(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        self.scale = (self.scale * factor).clamp(1.0, 120.0);
    }
    /// Fit a box of `w_mm` × `h_mm` centered at `c` into `rect`.
    pub fn fit(&mut self, rect: Rect, c: P, w_mm: f64, h_mm: f64) {
        self.center = c;
        let s = (rect.width() as f64 / (w_mm * 1.15)).min(rect.height() as f64 / (h_mm * 1.15));
        self.scale = (s as f32).clamp(1.0, 120.0);
    }
}

