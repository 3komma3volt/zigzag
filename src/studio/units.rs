//! Units (View › Units): see `zigzag::editor::units`. What's here are the
//! number fields that show and take lengths in them (egui's). Units: the unit positions, sizes, distances and the grid
//! are shown and typed in. The document is always in design units (0.1 mm);
//! this is display only. Stitch settings (spacing, density, pull
//! compensation) stay in millimetres, as embroidery software keeps them.
//!
//! Typed values can carry their own unit and simple arithmetic, as
//! VectorCraft's fields do (https://github.com/storytold/vectorcraft,
//! `crates/doc/src/units.rs`): `5 mm`, `1/4 in`, `10+5`, `3cm*2`. A
//! decimal comma reads as a point does (`2,5` is 2.5), as it's typed
//! where that's how numbers are written.

use eframe::egui;
use std::ops::RangeInclusive;

pub use zigzag::editor::units::*;

/// A field for a length kept in millimetres, shown and typed in the
/// current unit (a typed unit or sum works too).
pub fn drag_mm(value: &mut f64, range: RangeInclusive<f64>, speed: f64) -> egui::DragValue<'_> {
    drag_mm_bare(value, range, speed).suffix(format!(" {}", current().suffix()))
}

/// `v` to so many decimals, as a field has it: never "-0.0", which a hair
/// under nothing would be.
fn plain(v: f64, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    match s.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| matches!(c, '0' | '.')) => rest.to_string(),
        _ => s,
    }
}

/// What a field for `mm` says, without its unit.
pub fn field_text(mm: f64) -> String {
    let u = current();
    plain(mm / u.mm(), u.decimals())
}

/// [`drag_mm`] without its unit shown.
pub fn drag_mm_bare(
    value: &mut f64,
    range: RangeInclusive<f64>,
    speed: f64,
) -> egui::DragValue<'_> {
    let u = current();
    let k = 1.0 / u.mm();
    egui::DragValue::from_get_set(move |set| {
        if let Some(x) = set {
            *value = x / k;
        }
        *value * k
    })
    .range(range.start() * k..=range.end() * k)
    .speed(speed * k)
    .fixed_decimals(u.decimals())
    // (Only as it's shown: what it's dragged from is all of it.)
    .custom_formatter(move |v, _| plain(v, u.decimals()))
    .custom_parser(move |s| u.parse(s))
}

/// [`drag_mm`] in a panel: without its unit (it's the one the status bar
/// says) where there's less room (see `theme::drops_units`).
pub fn field_mm<'a>(
    ui: &egui::Ui,
    value: &'a mut f64,
    range: RangeInclusive<f64>,
    speed: f64,
) -> egui::DragValue<'a> {
    // (A suffix can't be taken off again: it's added to the one before.)
    if crate::theme::drops_units(ui) {
        drag_mm_bare(value, range, speed)
    } else {
        drag_mm(value, range, speed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn conversions_and_readouts() {
        assert_eq!(Unit::Mm.fmt(125.0), "12.5 mm");
        assert_eq!(Unit::Cm.fmt(125.0), "1.25 cm");
        assert_eq!(Unit::In.fmt(254.0), "1 in");
        assert_eq!(Unit::In.fmt(127.0), "0.5 in");
        assert_eq!(Unit::Px.fmt(254.0), "96 px");
        assert_eq!(Unit::Pt.fmt(254.0), "72 pt");
        assert_eq!(Unit::Mm.fmt(-0.01), "0 mm");
        assert!(close(Unit::In.to_units(1.0), 254.0));
        // A px is an SVG pixel: the same size the import reads it at.
        assert!(close(Unit::Px.to_units(1.0), zigzag::svg::PX_TO_UNITS));
    }

    #[test]
    fn typed_values() {
        assert!(close(Unit::Mm.parse("12").unwrap(), 12.0));
        assert!(close(Unit::Mm.parse("1 in").unwrap(), 25.4));
        assert!(close(Unit::In.parse("1/4").unwrap(), 0.25));
        assert!(close(Unit::Mm.parse("1/4 in").unwrap(), 6.35));
        assert!(close(Unit::In.parse("25.4mm").unwrap(), 1.0));
        assert!(close(Unit::Mm.parse("10+5").unwrap(), 15.0));
        assert!(close(Unit::Mm.parse("3cm*2").unwrap(), 60.0));
        assert!(close(Unit::Mm.parse("2 in - 1 cm").unwrap(), 40.8));
        assert!(close(Unit::Mm.parse("-5").unwrap(), -5.0));
        assert!(close(Unit::Mm.parse("10*-2").unwrap(), -20.0));
        assert!(close(Unit::Cm.parse("2 Inches").unwrap(), 5.08));
        assert!(close(Unit::Mm.parse("1\"").unwrap(), 25.4));
        assert_eq!(Unit::Mm.parse("abc"), None);
        assert_eq!(Unit::Mm.parse("5 furlongs"), None);
        assert_eq!(Unit::Mm.parse("1/0"), None);
    }

    #[test]
    fn a_decimal_comma_is_a_decimal_point() {
        assert!(close(Unit::Mm.parse("2,5").unwrap(), 2.5));
        assert!(close(Unit::Mm.parse("2,5 cm").unwrap(), 25.0));
        assert!(close(Unit::Cm.parse("-0,25").unwrap(), -0.25));
        assert!(close(Unit::Mm.parse("1,5+2,5").unwrap(), 4.0));
        assert!(close(Unit::Mm.parse("3,5cm*2").unwrap(), 70.0));
        assert!(close(Unit::In.parse("1/2,5").unwrap(), 0.4));
        assert!(close(Unit::Mm.parse(",5").unwrap(), 0.5));
        // Points as before; one decimal mark, not two.
        assert!(close(Unit::Mm.parse("2.5").unwrap(), 2.5));
        assert_eq!(Unit::Mm.parse("1,000.5"), None);
        // (In English, "1,000" is a thousand: not read as 1.)
        assert_eq!(Unit::Mm.parse("1,000"), None);
        assert_eq!(Unit::Mm.parse("1,25"), Some(1.25));
        assert_eq!(Unit::Mm.parse("2,5,1"), None);
        assert_eq!(Unit::Mm.parse(","), None);
    }

    #[test]
    fn grid_steps_suit_the_unit() {
        // 8 screen points a mm: 1 mm lines, labels every 10 mm.
        assert_eq!(Unit::Mm.grid(8.0), (1.0, 10.0));
        // Zoomed out: 5 mm lines, labels every 50.
        assert_eq!(Unit::Mm.grid(2.0), (5.0, 50.0));
        // Inches go in halves: an eighth at 8 pt/mm, labels each half inch.
        let (minor, major) = Unit::In.grid(8.0);
        assert_eq!((minor, major), (0.0625, 0.5));
        for u in Unit::ALL {
            for scale in [0.5, 2.0, 8.0, 30.0, 120.0] {
                let (m, big) = u.grid(scale);
                let k = big / m;
                assert!((k - k.round()).abs() < 1e-9, "{u:?} {scale}: {m} {big}");
            }
        }
    }

    #[test]
    fn names() {
        assert_eq!(Unit::named("MM"), Some(Unit::Mm));
        assert_eq!(Unit::named("inches"), Some(Unit::In));
        assert_eq!(Unit::named("inch"), Some(Unit::In));
        assert_eq!(Unit::named("Pixels"), Some(Unit::Px));
        assert_eq!(Unit::named("pixel"), Some(Unit::Px));
        assert_eq!(Unit::named("ft"), None);
    }
}

#[cfg(test)]
mod field_tests {
    use super::*;

    #[test]
    fn a_field_never_says_minus_nothing() {
        for (v, decimals, want) in [
            (-0.0, 1, "0.0"),
            (-0.04, 1, "0.0"),
            (-0.06, 1, "-0.1"),
            (0.04, 1, "0.0"),
            (-0.0004, 3, "0.000"),
            (-0.4, 0, "0"),
            (-10.0, 1, "-10.0"),
            (-100.0, 0, "-100"),
            (84.0, 1, "84.0"),
        ] {
            assert_eq!(plain(v, decimals), want, "{v}");
        }
    }
}
