//! Non-sewing guides. Projection and clipping adapted from VectorCraft's
//! crates/doc/src/guides.rs (MIT OR Apache-2.0). Keep the actual pivot,
//! since rotating around the point of creation differs from rotating
//! around the point nearest the hoop center.

use crate::geom::{P, cross};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide {
    pub origin: P,
    /// Degrees clockwise from horizontal in the drawing's y-down space.
    pub angle: f64,
}

impl Guide {
    pub(super) fn parse(value: &str) -> Option<Self> {
        let mut fields = value.split(',');
        let mut number = || fields.next()?.parse::<f64>().ok().filter(|x| x.is_finite());
        let origin = P::new(number()?, number()?);
        let angle = number()?;
        (fields.next().is_none() && origin.len() < 1e9).then_some(Self { origin, angle })
    }

    pub fn direction(self) -> P {
        match self.angle.rem_euclid(180.) {
            0. => P::new(1., 0.),
            90. => P::new(0., 1.),
            a => {
                let (s, c) = a.to_radians().sin_cos();
                P::new(c, s)
            }
        }
    }

    pub fn offset(self, p: P) -> f64 {
        (p - self.origin).dot(self.direction().perp())
    }

    pub fn cross(self, other: Self) -> Option<P> {
        let d = self.direction();
        let n = other.direction();
        let det = cross(d, n);
        (det.abs() > 1e-9).then(|| self.origin + d * (cross(other.origin - self.origin, n) / det))
    }

    pub fn clipped(self, min: P, max: P) -> Option<[P; 2]> {
        let (p, d) = (self.origin, self.direction());
        let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
        for (v, s, a, b) in [(p.x, d.x, min.x, max.x), (p.y, d.y, min.y, max.y)] {
            if s.abs() < 1e-12 {
                if v < a || v > b {
                    return None;
                }
            } else {
                let (u, w) = ((a - v) / s, (b - v) / s);
                lo = lo.max(u.min(w));
                hi = hi.min(u.max(w));
            }
        }
        (lo <= hi).then(|| [p + d * lo, p + d * hi])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    #[test]
    fn guides_stay_with_off_center_artwork_when_reopened() {
        let mut doc = Document::empty();
        let center = P::new(300., -100.);
        let square = crate::bezier::polygon(center, 50., 4, 0.);
        doc.add_radial_shape(&square, [0, 0, 0], None).unwrap();
        doc.settings.guides.push(Guide {
            origin: center,
            angle: 90.,
        });
        let reopened = Document::from_svg(&doc.to_svg().unwrap(), "again", None).unwrap();
        let at = crate::svg::shapes_bounds(&reopened.shapes).center();
        assert!(reopened.settings.guides[0].origin.dist(at) < 0.5);
    }

    #[test]
    fn guide_geometry_survives_save_without_changing_stitches() {
        let mut d = Document::empty();
        let before = d.settings.clone();
        let a = Guide {
            origin: P::new(3., 5.),
            angle: 45.,
        };
        let b = Guide {
            origin: P::new(7., 2.),
            angle: 90.,
        };
        assert!(a.cross(b).unwrap().dist(P::new(7., 9.)) < 1e-6);
        assert!(a.cross(a).is_none());
        assert!(b.clipped(P::default(), P::new(6., 20.)).is_none());
        d.settings.guides = vec![a, b];
        assert!(before.same_for_plan(&d.settings));
        let back = Document::from_svg(&d.to_svg().unwrap(), "test", None).unwrap();
        assert_eq!(back.settings.guides, [a, b]);
        assert!(back.shapes.is_empty());
        assert!(Guide::parse("NaN,0,90").is_none());
    }
}
