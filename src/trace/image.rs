//! Operations on the decoded source, before quantization or photo sampling.
use super::{Image, Raster, TraceOptions, Traced, run, to_svg};
use anyhow::{Result, ensure};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "gui-gl", derive(serde::Serialize, serde::Deserialize))]
pub struct ImageEdits {
    /// Left, top, right and bottom in source pixels. Right and bottom are exclusive.
    pub crop: Option<[u32; 4]>,
    pub hue: f64,
    pub saturation: f64,
    pub brightness: f64,
}

impl Image {
    /// The mask covers the original, including any part outside the crop.
    /// It can only reduce the source's opacity.
    pub fn edited(&self, edits: ImageEdits, mask: Option<&[u8]>) -> Result<Self> {
        let (w, h) = self.size();
        let [left, top, right, bottom] = edits.crop.unwrap_or([0, 0, w, h]);
        ensure!(
            left < right && right <= w && top < bottom && bottom <= h,
            "Invalid crop"
        );
        ensure!(
            mask.is_none_or(|m| m.len() == self.rgba().len() / 4),
            "Invalid mask size"
        );
        let sat = 1.0 + (edits.saturation / 100.).clamp(-1., 1.);
        let bright = (edits.brightness / 100.).clamp(-1., 1.);
        let raster = Raster::from_fn(right - left, bottom - top, |x, y| {
            let (x, y) = (x + left, y + top);
            let [r, g, b, a] = self.raster.pixel(x, y);
            let a = mask.map_or(a, |m| {
                ((a as u16 * m[(y * w + x) as usize] as u16 + 127) / 255) as u8
            });
            if edits.hue == 0. && sat == 1. && bright == 0. {
                return [r, g, b, a];
            }
            let [h, s, v] = crate::recolor::to_hsb([r, g, b].map(|c| f64::from(c) / 255.));
            let value = if bright > 0. {
                v + (1. - v) * bright
            } else {
                v * (1. + bright)
            };
            let rgb = crate::recolor::from_hsb([h + edits.hue, (s * sat).min(1.), value]);
            let [r, g, b] = rgb.map(|c| (c * 255.).round() as u8);
            [r, g, b, a]
        });
        Ok(Self { raster })
    }

    pub fn png(&self) -> Vec<u8> {
        self.raster.encode_png()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineDrawing {
    /// Ink darker than this level is traced.
    pub threshold: u8,
    /// None for running stitch.
    pub satin_mm: Option<f64>,
}

/// Thin ink becomes a centerline. Broad ink is outlined, never filled.
pub fn trace_lines(image: &Image, opts: &TraceOptions, mut drawing: LineDrawing) -> Result<Traced> {
    let (w, _) = image.size();
    ensure!(
        opts.width_mm.is_finite() && opts.width_mm > 0.,
        "Invalid drawing width"
    );
    if let Some(width) = &mut drawing.satin_mm {
        ensure!(width.is_finite(), "Invalid satin width");
        *width = width.clamp(0.5, 5.);
    }
    let mm = opts.width_mm / f64::from(w);
    let mut params = vectorcraft_trace::preset("Outline").expect("built-in outline preset");
    params.threshold = drawing.threshold;
    params.paths = opts.detail;
    params.noise = (opts.speckle_mm / mm).powi(2).round().clamp(0., 1e6) as u32;
    params.stroke_width = (opts.line_width_mm / mm).max(1.);
    let result = run(&image.raster, &params)?;
    let traced = to_svg(
        &result,
        &image.raster,
        mm,
        &opts.threads,
        (&opts.palette, opts.palette_reach),
        false,
        false,
        false,
        opts.sewing_order,
        opts.speckle_mm,
        "Line drawing",
        Some(drawing),
    );
    ensure!(
        traced.lines > 0,
        "No lines found. Raise the threshold or reduce Ignore specks."
    );
    Ok(traced)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{document::Document, params::Kind};

    #[test]
    fn crop_color_and_mask_use_original_coordinates_and_alpha() {
        let image = Image {
            raster: Raster::from_fn(3, 2, |_, _| [255, 0, 0, 128]),
        };
        let edit = ImageEdits {
            crop: Some([1, 1, 3, 2]),
            hue: 120.,
            brightness: -50.,
            ..Default::default()
        };
        let out = image
            .edited(edit, Some(&[255, 255, 255, 255, 0, 128]))
            .unwrap();
        assert_eq!(out.size(), (2, 1));
        assert_eq!(out.rgba(), &[0, 128, 0, 0, 0, 128, 0, 64]);
        let gray = image
            .edited(
                ImageEdits {
                    saturation: -100.,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        assert_eq!(&gray.rgba()[..4], &[255, 255, 255, 128]);
        assert_eq!(
            image.edited(Default::default(), None).unwrap().rgba(),
            image.rgba()
        );
        assert!(image.edited(edit, Some(&[])).is_err());
        assert!(
            image
                .edited(
                    ImageEdits {
                        crop: Some([1, 0, 1, 1]),
                        ..edit
                    },
                    None
                )
                .is_err()
        );
    }

    #[test]
    fn pale_ink_and_a_solid_block_sew_as_lines_only() {
        let image = Image {
            raster: Raster::from_fn(200, 100, |x, y| {
                if (48..51).contains(&y) && (10..120).contains(&x)
                    || x > 140 && x < 190 && y > 20 && y < 80
                {
                    [180, 180, 180, 255]
                } else {
                    [255; 4]
                }
            }),
        };
        let opts = TraceOptions {
            line_width_mm: 2.,
            ..Default::default()
        };
        assert!(
            trace_lines(
                &image,
                &opts,
                LineDrawing {
                    threshold: 128,
                    satin_mm: None
                }
            )
            .is_err()
        );
        for (satin_mm, kind) in [(None, Kind::Run), (Some(1.5), Kind::Satin)] {
            let t = trace_lines(
                &image,
                &opts,
                LineDrawing {
                    threshold: 200,
                    satin_mm,
                },
            )
            .unwrap();
            assert_eq!((t.shapes, t.lines), (0, 2));
            let doc = Document::from_svg(&t.svg, "ink", None).unwrap();
            let d = Document::from_svg(&doc.to_svg().unwrap(), "again", None).unwrap();
            assert_eq!(d.shapes.len(), 2);
            assert!(
                d.shapes
                    .iter()
                    .all(|s| s.params.kind == Some(kind) && s.params.width == satin_mm)
            );
            assert!(d.plan().stitch_count() > 0);
        }
    }
}
