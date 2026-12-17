//! A hand-written one-page PDF: lines, filled areas and Helvetica text,
//! in millimetres from the top-left corner (y down).

use crate::geom::{Polyline, P};
use std::fmt::Write as _;

pub enum Align {
    Left,
    Center,
    Right,
}

pub enum Mark {
    /// Open or closed line.
    Line { pts: Vec<P>, closed: bool, width_mm: f64, rgb: [u8; 3], dash_mm: Option<f64> },
    /// Filled area (even-odd rule).
    Fill { rings: Vec<Polyline>, rgb: [u8; 3] },
    /// Horizontal Helvetica text; `at` is the baseline.
    Text { at: P, size_pt: f64, align: Align, text: String },
}

/// One page; coordinates in mm from the top-left corner, y down.
pub struct Sheet {
    pub width_mm: f64,
    pub height_mm: f64,
    pub marks: Vec<Mark>,
}

const PT: f64 = 72.0 / 25.4;

/// A colour as PDF operands: each channel 0–1.
fn color(rgb: [u8; 3]) -> String {
    let [r, g, b] = rgb.map(|c| c as f64 / 255.0);
    format!("{r:.3} {g:.3} {b:.3}")
}

/// Helvetica's advance widths (thousandths of its size) for ' '..='~'.
const ASCII_WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // ' '..'/'
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, // '0'..'?'
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, // '@'..'O'
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, // 'P'..'_'
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, // '`'..'o'
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, // 'p'..'~'
];

/// Helvetica's advance width in thousandths of an em. Reserve a full em
/// for each character that will be drawn with a fallback font.
fn char_width(c: char) -> u16 {
    let base = |s: &str| char_width(s.chars().next().unwrap_or('?'));
    match c {
        ' '..='~' => ASCII_WIDTHS[c as usize - 32],
        '\u{a0}' => 278,
        '\u{b7}' => 278,
        '\u{b0}' => 400,
        '\u{d7}' | '\u{f7}' => 584,
        'À'..='Å' | 'Ý' | 'Þ' => base("A"),
        'Æ' => 1000,
        'Ç' | 'Ð' | 'Ñ' | 'Ù'..='Ü' => base("C"),
        'È'..='Ë' => base("E"),
        'Ì'..='Ï' => base("I"),
        'Ò'..='Ö' | 'Ø' => base("O"),
        'ß' | 'ø' => 611,
        'à'..='å' | 'è'..='ë' | 'ð' | 'ñ' | 'ò'..='ö' | 'ù'..='ü' | 'þ' => base("a"),
        'æ' => 889,
        'ç' | 'ý' | 'ÿ' => base("c"),
        'ì'..='ï' => base("i"),
        _ if c > '\u{ff}' => 1000,
        _ => base("?"),
    }
}

/// Text width in mm, from Helvetica's own widths.
pub fn text_width_mm(text: &str, size_pt: f64) -> f64 {
    text.chars().map(|c| char_width(c) as f64).sum::<f64>() / 1000.0 * size_pt / PT
}

/// Shape the whole label together, preserving kerning, ligatures and
/// bidirectional runs. Convert to outlines so the printer needs no fonts.
fn outlines(text: &str, size_pt: f64) -> Option<Vec<Polyline>> {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><text id="label" font-family="Arial, DejaVu Sans, Liberation Sans, sans-serif" font-size="100" xml:space="preserve">{}</text></svg>"#,
        crate::document::xml_escape(text),
    );
    let options = usvg::Options { fontdb: crate::svg::fontdb(), ..Default::default() };
    let tree = usvg::Tree::from_str(&svg, &options).ok()?;
    let usvg::Node::Text(label) = tree.node_by_id("label")? else { return None };
    if label.layouted().iter().flat_map(|s| &s.positioned_glyphs).any(|g| g.id.0 == 0) {
        return None;
    }
    let mut rings = Vec::new();
    crate::svg::collect_glyphs(label.flattened(), &mut rings, &mut None);
    let mut bounds = crate::geom::Bounds::empty();
    for &p in rings.iter().flatten() {
        bounds.add(p);
    }
    if rings.is_empty() || bounds.width() <= 0.0 {
        return None;
    }
    // Respect the space budget used by the sheet layout.
    let scale = (size_pt / (100.0 * crate::svg::PX_TO_UNITS * PT))
        .min(text_width_mm(text, size_pt) / bounds.width());
    for p in rings.iter_mut().flatten() {
        *p = P::new((p.x - bounds.min.x) * scale, p.y * scale);
    }
    Some(rings)
}

fn latin(c: char) -> bool {
    matches!(c, ' '..='~' | '\u{a0}'..='\u{ff}')
}

/// A string literal in the Latin-1 subset of WinAnsi.
fn literal(text: &str) -> String {
    let mut s = String::from("(");
    for c in text.chars() {
        match c {
            '(' | ')' | '\\' => {
                s.push('\\');
                s.push(c);
            }
            ' '..='~' => s.push(c),
            '\u{a0}'..='\u{ff}' => {
                let _ = write!(s, "\\{:03o}", c as u32);
            }
            _ => s.push('?'),
        }
    }
    s + ")"
}

/// Where a text set at `at` with `align` starts on the left (mm).
pub fn text_left_mm(at: P, size_pt: f64, align: &Align, text: &str) -> f64 {
    let w = text_width_mm(text, size_pt);
    match align {
        Align::Left => at.x,
        Align::Center => at.x - w / 2.0,
        Align::Right => at.x - w,
    }
}

pub fn write(sheet: &Sheet) -> Vec<u8> {
    let h = sheet.height_mm;
    let pt = |p: &P| format!("{:.2} {:.2}", p.x * PT, (h - p.y) * PT);
    let path = |pts: &[P], closed: bool| {
        let mut s = String::new();
        for (i, p) in pts.iter().enumerate() {
            let _ = writeln!(s, "{} {}", pt(p), if i == 0 { "m" } else { "l" });
        }
        if closed {
            s.push_str("h\n");
        }
        s
    };
    // Round joins: the sharp turns of a narrow satin would each print a
    // spike, up to ten times the line's width.
    let mut c = String::from("1 j\n");
    for m in &sheet.marks {
        match m {
            Mark::Line { pts, closed, width_mm, rgb, dash_mm } => {
                let dash = dash_mm.map_or("[]".to_string(), |d| format!("[{:.2}]", d * PT));
                let _ = writeln!(c, "{:.2} w {dash} 0 d {} RG", width_mm * PT, color(*rgb));
                c += &path(pts, *closed);
                c.push_str("S\n");
            }
            Mark::Fill { rings, rgb } => {
                let _ = writeln!(c, "{} rg", color(*rgb));
                for r in rings {
                    c += &path(r, true);
                }
                c.push_str("f*\n");
            }
            Mark::Text { at, size_pt, align, text } => {
                let x = text_left_mm(*at, *size_pt, align, text);
                if text.chars().all(latin) {
                    let _ = writeln!(c, "0 g BT /F1 {size_pt:.2} Tf {} Td {} Tj ET", pt(&P::new(x, at.y)), literal(text));
                    continue;
                }
                // Preserve the exact title for search and copy, including
                // on machines without a font covering the requested script.
                c.push_str("/Span << /ActualText <FEFF");
                for unit in text.encode_utf16() {
                    let _ = write!(c, "{unit:04X}");
                }
                c.push_str("> >> BDC\n");
                if let Some(mut rings) = outlines(text, *size_pt) {
                    let width = rings.iter().flatten().map(|p| p.x).fold(0.0, f64::max);
                    let left = match align {
                        Align::Left => at.x,
                        Align::Center => at.x - width / 2.0,
                        Align::Right => at.x - width,
                    };
                    let origin = P::new(left, at.y);
                    let _ = writeln!(c, "0 g BT /F1 {size_pt:.2} Tf 3 Tr {} Td (.) Tj 0 Tr ET", pt(&origin));
                    for ring in &mut rings {
                        ring.iter_mut().for_each(|p| *p = *p + origin);
                        c += &path(ring, true);
                    }
                    c.push_str("f\n");
                } else {
                    let mut visible = String::new();
                    for ch in text.chars() {
                        if latin(ch) {
                            visible.push(ch);
                        } else {
                            let _ = write!(visible, "[U+{:04X}]", ch as u32);
                        }
                    }
                    let size = size_pt * text_width_mm(text, 1.0) / text_width_mm(&visible, 1.0);
                    let _ = writeln!(c, "0 g BT /F1 {size:.2} Tf {} Td {} Tj ET", pt(&P::new(x, at.y)), literal(&visible));
                }
                c.push_str("EMC\n");
            }
        }
    }
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
            sheet.width_mm * PT,
            h * PT
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
        format!("<< /Length {} >>\nstream\n{c}endstream", c.len()),
    ];
    // Only ASCII in `out` (text escapes to octal), so bytes and chars agree.
    let mut out = String::from("%PDF-1.4\n");
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        let _ = write!(out, "{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let xref = out.len();
    let _ = write!(out, "xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
    for o in offs {
        let _ = writeln!(out, "{o:010} 00000 n ");
    }
    let _ = write!(out, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1);
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_sheet(w: f64, h: f64, a: P, b: P) -> Sheet {
        Sheet {
            width_mm: w,
            height_mm: h,
            marks: vec![Mark::Line { pts: vec![a, b], closed: false, width_mm: 0.3, rgb: [0, 0, 0], dash_mm: None }],
        }
    }
    fn a4() -> Sheet {
        line_sheet(210.0, 297.0, P::new(10.0, 10.0), P::new(20.0, 10.0))
    }
    fn text(b: &[u8]) -> String {
        b.iter().map(|&c| c as char).collect()
    }

    #[test]
    fn starts_and_ends_like_a_pdf() {
        let b = write(&a4());
        assert!(b.starts_with(b"%PDF-1.4"));
        assert!(b.ends_with(b"%%EOF\n"));
    }

    #[test]
    fn xref_offsets_point_at_their_objects() {
        let s = text(&write(&a4()));
        let sx = s.rfind("startxref\n").unwrap();
        let off: usize = s[sx + 10..].lines().next().unwrap().parse().unwrap();
        assert!(s[off..].starts_with("xref"));
        let entries: Vec<&str> = s[off..].lines().skip(3).take_while(|l| l.len() == 19).collect();
        assert_eq!(entries.len(), 5);
        for (i, e) in entries.iter().enumerate() {
            let o: usize = e[..10].parse().unwrap();
            assert!(s[o..].starts_with(&format!("{} 0 obj", i + 1)));
        }
    }

    #[test]
    fn media_box_is_the_paper_in_points() {
        assert!(text(&write(&a4())).contains("/MediaBox [0 0 595.28 841.89]"));
        let l = line_sheet(297.0, 210.0, P::new(0.0, 0.0), P::new(1.0, 1.0));
        assert!(text(&write(&l)).contains("/MediaBox [0 0 841.89 595.28]"));
    }

    #[test]
    fn text_is_escaped_and_latin1() {
        let sh = Sheet {
            width_mm: 210.0,
            height_mm: 297.0,
            marks: vec![Mark::Text { at: P::new(10.0, 10.0), size_pt: 10.0, align: Align::Left, text: "Camisa (Zo\u{eb})\\1".into() }],
        };
        let s = text(&write(&sh));
        assert!(s.contains(r"(Camisa \(Zo\353\)\\1)"));
        assert!(s.contains("/Encoding /WinAnsiEncoding"));
    }

    #[test]
    fn non_latin_titles_keep_the_original_text_and_printable_marks() {
        let mut sh = a4();
        sh.marks.push(Mark::Text {
            at: P::new(105.0, 15.0), size_pt: 10.0, align: Align::Center, text: "図案 & <>".into(),
        });
        let s = text(&write(&sh));
        assert!(s.contains("/ActualText <FEFF56F36848002000260020003C003E>"));
        assert!(s.contains("3 Tr") || s.contains("[U+56F3][U+6848]"));
        assert!(!s.contains("??"));
    }

    /// Accented letters use the base width, and outlined characters
    /// have room for a full em.
    #[test]
    fn text_widths_are_helvetica() {
        let mm = |em: f64| em * 10.0 / PT;
        assert!((text_width_mm("Il", 10.0) - mm(0.5)).abs() < 1e-9);
        assert_eq!(text_width_mm("é", 10.0), text_width_mm("e", 10.0));
        assert_eq!(text_width_mm("Ç", 10.0), text_width_mm("C", 10.0));
        assert_eq!(text_width_mm("\u{2713}", 10.0), mm(1.0));
        let t = "badge \u{b7} 46 \u{d7} 45 mm";
        let left = text_left_mm(P::new(100.0, 0.0), 9.0, &Align::Center, t);
        assert!((left + text_width_mm(t, 9.0) / 2.0 - 100.0).abs() < 1e-9);
        // Lowercase runs narrower than the old half-a-size-per-letter guess.
        let foot = "Print at actual size (100%). Check the scale on the rulers.";
        assert!(text_width_mm(foot, 9.0) < foot.chars().count() as f64 * 0.5 * 9.0 / PT);
    }

    /// A narrow satin turns back on itself at every stitch: mitred, each
    /// turn would print as a spike.
    #[test]
    fn lines_are_joined_round() {
        let s = text(&write(&line_sheet(210.0, 297.0, P::new(0.0, 0.0), P::new(10.0, 0.0))));
        let (join, draw) = (s.find("\n1 j\n").expect("a round join"), s.find(" RG").unwrap());
        assert!(join < draw, "{s}");
    }

    #[test]
    fn colors_are_rgb() {
        let sh = Sheet {
            width_mm: 210.0,
            height_mm: 297.0,
            marks: vec![
                Mark::Line { pts: vec![P::new(0.0, 0.0), P::new(1.0, 1.0)], closed: false, width_mm: 0.3, rgb: [255, 0, 51], dash_mm: None },
                Mark::Fill { rings: vec![vec![P::new(0.0, 0.0), P::new(1.0, 0.0), P::new(0.0, 1.0)]], rgb: [217, 217, 217] },
            ],
        };
        let s = text(&write(&sh));
        assert!(s.contains("1.000 0.000 0.200 RG"), "{s}");
        assert!(s.contains("0.851 0.851 0.851 rg"), "{s}");
    }

    #[test]
    fn y_is_flipped() {
        let s = text(&write(&a4()));
        assert!(s.contains("28.35 813.54 m"));
        assert!(s.contains("56.69 813.54 l"));
    }
}
