//! View › Density Map: where thread piles up. The thread over each square
//! millimetre is weighed as Issues weighs it ([`ThreadDensity`]: each
//! stitch's length shared among the squares it crosses), and the squares
//! with too much are tinted over the design, yellow from [`THICK`] (about
//! three layers, which still sews) to red past the person's Thickest thread
//! (Settings › Checks; [`PILED`] as usual), where Issues says the thread
//! piles up: stiff, hard on needles, and puckered on thin cloth.

use crate::canvas::View;
use eframe::egui::{self, Color32, Rect};
use zigzag::checks::{PILED, THICK, ThreadDensity};
use zigzag::design::Design;
use zigzag::geom::P;

pub struct DensityMap {
    thread: ThreadDensity,
    /// Where it's yellow from, and red past (mm of thread a square
    /// millimetre): red where Issues says it piles up.
    thick: f64,
    piled: f64,
}

impl DensityMap {
    /// `piled`: the person's Thickest thread. (Set under the usual yellow,
    /// yellow starts at three fifths of it, as the usual does.)
    pub fn of(d: &Design, piled: f64) -> DensityMap {
        DensityMap {
            thread: ThreadDensity::of(d),
            thick: THICK.min(piled * THICK / PILED),
            piled,
        }
    }

    /// Where it's yellow from and red past.
    pub fn bands(&self) -> (f64, f64) {
        (self.thick, self.piled)
    }

    /// The most thread over any square millimetre, mm of it.
    pub fn peak(&self) -> f64 {
        self.thread.peak()
    }

    /// Samples with thread, those thick (yellow and red)
    /// and those piled up (red).
    pub fn counts(&self) -> (usize, usize, usize) {
        let (all, thick) = self.thread.over(self.thick);
        (all, thick, self.thread.over(self.piled).1)
    }

    pub fn draw(&self, painter: &egui::Painter, rect: Rect, view: &View) {
        let lo = view.to_design(rect, rect.min);
        let hi = view.to_design(rect, rect.max);
        let side = self.thread.square();
        // A dense area can cover hundreds of thousands of pixels.
        // Merge equal neighbors and submit the overlay as one mesh.
        let mut mesh = egui::epaint::Mesh::default();
        let mut last: Option<(Rect, Color32)> = None;
        for (corner, mm) in self.thread.within(lo, hi) {
            if mm <= self.thick {
                continue;
            }
            let t = ((mm - self.thick) / (self.piled - self.thick)).clamp(0.0, 1.0) as f32;
            let c = Color32::from_rgba_unmultiplied(
                255,
                (210.0 * (1.0 - t)) as u8 + 20,
                20,
                (90.0 + 90.0 * t) as u8,
            );
            let a = view.to_screen(rect, corner);
            let b = view.to_screen(rect, corner + P::new(side, side));
            let r = Rect::from_two_pos(a, b);
            if !r.intersects(rect) {
                continue;
            }
            if let Some((prev, color)) = &mut last
                && *color == c && prev.top() == r.top() && prev.right() == r.left()
            {
                prev.max.x = r.right();
            } else if let Some((rect, color)) = last.replace((r, c)) {
                mesh.add_colored_rect(rect, color);
            }
        }
        if let Some((rect, color)) = last {
            mesh.add_colored_rect(rect, color);
            painter.add(egui::Shape::mesh(mesh));
        }
        if let Some((p, value)) = self.thread.peak_at() {
            let at = view.to_screen(rect, p);
            if rect.contains(at) {
                let r = (view.scale * 0.5).max(6.);
                painter.circle_stroke(at, r, egui::Stroke::new(4., Color32::BLACK));
                painter.circle_stroke(at, r, egui::Stroke::new(2., Color32::WHITE));
                let label = format!("{value:.1} mm/mm²");
                let text = painter.layout_no_wrap(label, egui::FontId::proportional(12.), Color32::WHITE);
                let pos = at + egui::vec2(r + 6., -text.size().y * 0.5);
                let size = text.size() + egui::vec2(6., 6.);
                let pos = (pos - egui::vec2(3.,3.)).min(rect.max - size).max(rect.min);
                let label = Rect::from_min_size(pos, size);
                painter.rect_filled(label, 3., Color32::from_black_alpha(205));
                painter.galley(label.min + egui::vec2(3.,3.), text, Color32::WHITE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zigzag::design::{Block, Run};

    fn grid(spacing: f64, passes: usize) -> Design {
        // A 10 × 10 mm area stitched in rows `spacing` apart, `passes` times over.
        let mut pts = Vec::new();
        for _ in 0..passes {
            let mut y = 0.0;
            while y <= 100.0 {
                let mut x = 0.0;
                while x <= 100.0 {
                    pts.push(P::new(x, y));
                    x += 30.0;
                }
                y += spacing;
            }
        }
        Design {
            blocks: vec![Block {
                color: [0; 3],
                runs: vec![Run {
                    pts,
                    trim_before: false,
                }],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn one_fill_is_fine_two_on_top_of_each_other_thick_and_four_piled_up() {
        // (Rows 0.3 mm apart, each with its long way back: 6.6 mm of
        // thread a square millimetre a layer.)
        let one = DensityMap::of(&grid(3.0, 1), PILED);
        assert!(one.peak() < THICK, "{}", one.peak());
        assert_eq!(one.counts().1, 0);
        let two = DensityMap::of(&grid(3.0, 2), PILED);
        let (all, thick, piled) = two.counts();
        assert!(thick > all / 2 && piled == 0, "{all} {thick} {piled}");
        let four = DensityMap::of(&grid(3.0, 4), PILED);
        let (all, _, piled) = four.counts();
        assert!(piled > all / 2, "{all} {piled}");
    }

    #[test]
    fn empty_and_outlier_designs_do_not_oom_or_panic() {
        let empty = DensityMap::of(&Design::default(), PILED);
        assert_eq!(empty.peak(), 0.0);
        assert_eq!(empty.counts(), (0, 0, 0));
        let outlier = Design {
            blocks: vec![Block {
                color: [0; 3],
                runs: vec![Run {
                    pts: vec![P::new(0.0, 0.0), P::new(1e6, 1e6)],
                    trim_before: false,
                }],
            }],
            ..Default::default()
        };
        let m = DensityMap::of(&outlier, PILED);
        assert!(m.peak().is_finite());
    }
}
