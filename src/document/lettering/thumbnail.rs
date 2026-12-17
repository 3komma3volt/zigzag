//! A word laid out by the lettering engine, shaded to suggest thread
//! without planning every stitch. Used for comparisons in a font list.
use super::{Document, TextSpec};
use crate::geom::FillRule;
use crate::params::Kind;
use crate::svg::{self, Geometry};
use resvg::tiny_skia as sk;

/// Flat letter shapes. The same mask supplies the thread simulation once
/// the font list settles, without having to lay out the word twice.
pub struct Thumbnail {
    pub size: [usize; 2],
    pixels: sk::Pixmap,
    color: [u8; 3],
    kind: Kind,
    scale: f32,
    pub width_mm: f64,
    pub height_mm: f64,
}

impl Thumbnail {
    /// The lettering in its thread color, in premultiplied RGBA.
    pub fn flat(&self) -> &[u8] {
        self.pixels.data()
    }

    /// A satin or fill impression, in straight-alpha RGBA.
    pub fn threaded(&self) -> Vec<u8> {
        shade(&self.pixels, self.color, self.kind, self.scale)
    }
}

/// Draw the shapes of a document containing just this lettering.
pub fn render(doc: &Document, spec: &TextSpec) -> Option<Thumbnail> {
    let bounds = svg::shapes_bounds(&doc.shapes);
    let (w, h) = (bounds.width(), bounds.height());
    if doc.shapes.is_empty() || !(w >= 0.0 && h >= 0.0) {
        return None;
    }
    // A single-line font's "I" or "-" is one straight stroke: no width, or
    // no height, yet drawn (the stroke has a width of its own).
    let (w, h) = (w.max(1.0), h.max(1.0));
    // Two device pixels per point, with hard limits for long words.
    let scale = (80.0 / (spec.size_mm * 10.0)).min(736.0 / w).min(112.0 / h);
    let mut pixels = sk::Pixmap::new((w * scale).ceil() as u32 + 8, (h * scale).ceil() as u32 + 8)?;
    let mut paint = sk::Paint::default();
    let [r, g, b] = spec.color;
    paint.set_color_rgba8(r, g, b, 255);
    let fabric = doc.settings.fabric();
    for shape in &doc.shapes {
        // Sewn along its line, not across it: the stitches of a run are
        // drawn one by one, a hair apart.
        let stitch = (spec.kind == Kind::Run)
            .then(|| (shape.params.run_len(&fabric) * 10.0 * scale) as f32)
            .filter(|len| *len > 4.0);
        let stroke = sk::Stroke {
            width: (scale as f32 * 3.5).clamp(1.5, 4.0),
            line_cap: if stitch.is_some() { sk::LineCap::Butt } else { sk::LineCap::Round },
            line_join: sk::LineJoin::Round,
            dash: stitch.and_then(|len| sk::StrokeDash::new(vec![len - 1.0, 1.0], 0.0)),
            ..Default::default()
        };
        let mut path = sk::PathBuilder::new();
        let mut contour = |line: &[crate::geom::P], close: bool| {
            for (i, p) in line.iter().enumerate() {
                let p = (*p - bounds.min) * scale;
                let (x, y) = (p.x as f32 + 4.0, p.y as f32 + 4.0);
                if i == 0 {
                    path.move_to(x, y);
                } else {
                    path.line_to(x, y);
                }
            }
            if close {
                path.close();
            }
        };
        match &shape.geometry {
            Geometry::Fill { rings, rule } => {
                for ring in rings {
                    contour(ring, true);
                }
                // Letters sewn along their outlines aren't covered.
                if matches!(spec.kind, Kind::Run | Kind::Blanket | Kind::Couching) {
                    let id = sk::Transform::identity();
                    pixels.stroke_path(&path.finish()?, &paint, &stroke, id, None);
                    continue;
                }
                let rule = if *rule == FillRule::EvenOdd {
                    sk::FillRule::EvenOdd
                } else {
                    sk::FillRule::Winding
                };
                pixels.fill_path(
                    &path.finish()?,
                    &paint,
                    rule,
                    sk::Transform::identity(),
                    None,
                );
            }
            Geometry::Stroke { lines, .. } => {
                // A single-line alphabet has no inside to fill.
                for (line, closed) in lines {
                    contour(line, *closed);
                }
                pixels.stroke_path(
                    &path.finish()?,
                    &paint,
                    &stroke,
                    sk::Transform::identity(),
                    None,
                );
            }
        }
    }
    if !pixels.pixels().iter().any(|p| p.alpha() > 0) {
        return None;
    }
    Some(Thumbnail {
        size: [pixels.width() as usize, pixels.height() as usize],
        pixels,
        color: spec.color,
        kind: spec.kind,
        scale: scale as f32,
        width_mm: w / 10.0,
        height_mm: h / 10.0,
    })
}

/// Approximate satin across each stroke's narrow direction. These ridges
/// are only lighting on the glyph mask, never needle points or counts.
fn shade(pixels: &sk::Pixmap, color: [u8; 3], kind: Kind, scale: f32) -> Vec<u8> {
    let w = pixels.width() as usize;
    let h = pixels.height() as usize;
    let mask = pixels.pixels();
    let mut rgba = vec![0u8; w * h * 4];
    let pitch = (scale * 4.0).clamp(3.4, 5.0);
    let light: Vec<_> = (0..w + h)
        .map(|i| 0.31 * (std::f32::consts::TAU * i as f32 / pitch).cos())
        .collect();
    for (pos, p) in mask.iter().enumerate() {
        if p.alpha() == 0 {
            continue;
        }
        let (x, y) = (pos % w, pos / w);
        let mut tone = light[(x + y) * 181 / 256] + 0.88;
        if kind == Kind::Satin {
            let mut best = f32::INFINITY;
            // A two-pixel transparent border stops every ray at the edge.
            for (i, step) in [1, w, w - 1, w + 1].into_iter().enumerate() {
                let (mut a, mut b) = (0, 0);
                while a < 16 && mask[pos - (a + 1) * step].alpha() > 96 {
                    a += 1;
                }
                while b < 16 && mask[pos + (b + 1) * step].alpha() > 96 {
                    b += 1;
                }
                let span = (a + b + 1) as f32;
                let length = if i < 2 {
                    span
                } else {
                    span * std::f32::consts::SQRT_2
                };
                if length < best {
                    best = length;
                    let t = (a as f32 + 0.5) / span;
                    let stripe = [y, x, (x + y) * 181 / 256, (w + y - x) * 181 / 256][i];
                    tone =
                        0.56 + 2.04 * t * (1.0 - t) + light[stripe] + [0.05, -0.02, 0.10, -0.09][i];
                }
            }
        }
        for (k, v) in color.into_iter().enumerate() {
            let c = v as f32;
            rgba[4 * pos + k] =
                (c * tone.min(1.0) + (255.0 - c) * (tone - 1.0).max(0.0) * 0.7) as u8;
        }
        rgba[4 * pos + 3] = p.alpha();
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_is_drawn_around_the_letters_and_satin_covers_them() {
        if std::env::var_os("ZIGZAG_FONT_DIR").is_some() {
            return;
        }
        let covered = |kind| {
            let spec = TextSpec { text: "Hello".into(), font: "Bebas Neue".into(), kind, ..TextSpec::default() };
            let mut doc = Document::empty();
            doc.add_lettering(&spec, (0.0, 0.0)).unwrap();
            let t = render(&doc, &spec).unwrap();
            t.flat().chunks_exact(4).filter(|p| p[3] > 128).count()
        };
        let (run, satin, fill) = (covered(Kind::Run), covered(Kind::Satin), covered(Kind::Fill));
        assert_eq!(satin, fill);
        assert!(run > 0 && run * 4 < satin * 3, "{run} {satin}");
    }

    #[test]
    fn a_word_of_one_straight_stroke_is_drawn_and_sewn() {
        if std::env::var_os("ZIGZAG_FONT_DIR").is_some() {
            return;
        }
        for font in ["Hershey Sans", "EMS Readability"] {
            for text in ["I", "l", "-"] {
                for kind in [Kind::Run, Kind::Satin] {
                    let spec = TextSpec {
                        text: text.into(),
                        font: font.into(),
                        bold: false,
                        kind,
                        ..TextSpec::default()
                    };
                    let mut doc = Document::empty();
                    let i = doc.add_lettering(&spec, (0.0, 0.0)).unwrap();
                    let c = svg::shapes_bounds(&doc.shapes).center();
                    assert!(c.x.abs() < 1.0 && c.y.abs() < 1.0, "{font} {text:?} {c:?}");
                    let t = render(&doc, &spec).expect("drawn");
                    assert!(t.threaded().chunks_exact(4).any(|p| p[3] > 0));
                    assert!(doc.plan().stitch_count() > 1, "{font} {text:?} {kind:?}");
                    // Retyped, moved, saved and opened again.
                    doc.set_lettering(i, &TextSpec { text: "-".into(), ..spec.clone() }).unwrap();
                    let saved = doc.to_svg().unwrap();
                    assert!(!saved.contains("stroke-width:0.0123"), "{saved}");
                    assert_eq!(Document::from_svg(&saved, "t", None).unwrap().shapes.len(), 1);
                }
            }
        }
        assert!(render(&Document::empty(), &TextSpec::default()).is_none());
        // Artwork added with such a word keeps its own look, id or none.
        for (attrs, kept) in [(r#"id="w""#, None), ("", None), (r##"stroke="#ff0000" stroke-width="2""##, Some("#ff0000"))] {
            let art = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="40mm" viewBox="0 0 80 40"><text {attrs} x="4" y="28" font-family="Hershey Sans" font-size="21" fill="#0000ff">I</text></svg>"##
            );
            let mut doc = Document::empty();
            assert_eq!(doc.add_svg(&art, Default::default()).unwrap().len(), 1, "{attrs}");
            let saved = doc.to_svg().unwrap();
            assert_eq!(saved.contains("stroke="), kept.is_some(), "{saved}");
            assert!(kept.is_none_or(|c| saved.contains(c)), "{saved}");
        }
    }
}
