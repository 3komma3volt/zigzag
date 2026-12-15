//! Every icon the editor draws, as the inside of a 24×24 SVG: one JSON
//! object, name → markup, in the stroke color `currentColor`.

use epaint::emath::{Pos2, Rect, Vec2};
use epaint::{Color32, Shape};
use std::fmt::Write;
use zigzag::editor::icon::{self, Icon};
use zigzag::editor::overlay::{Mark, Overlay};
use zigzag::params::Kind;

const SIDE: f32 = 24.0;

fn n(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn paint(c: Color32) -> Option<String> {
    if c.a() == 0 {
        return None;
    }
    Some(if c.a() == 255 { String::new() } else { format!(" opacity=\"{}\"", n(c.a() as f32 / 255.0)) })
}

fn attrs(fill: Color32, stroke_w: f32, stroke_c: Color32) -> String {
    let mut a = String::new();
    match paint(fill) {
        Some(o) => write!(a, " fill=\"currentColor\"{}", o.replace("opacity", "fill-opacity")).unwrap(),
        None => a.push_str(" fill=\"none\""),
    }
    if stroke_w > 0.0
        && let Some(o) = paint(stroke_c)
    {
        write!(a, " stroke=\"currentColor\" stroke-width=\"{}\"{}", n(stroke_w), o.replace("opacity", "stroke-opacity")).unwrap();
    }
    a
}

fn points(pts: &[Pos2], closed: bool) -> String {
    let mut d = String::new();
    for (i, p) in pts.iter().enumerate() {
        write!(d, "{}{} {}", if i == 0 { "M" } else { "L" }, n(p.x), n(p.y)).unwrap();
    }
    if closed {
        d.push('Z');
    }
    d
}

fn svg(shape: &Shape, out: &mut String) {
    match shape {
        Shape::Noop => {}
        Shape::Vec(v) => v.iter().for_each(|s| svg(s, out)),
        Shape::LineSegment { points: [a, b], stroke } => write!(
            out,
            "<path d=\"M{} {}L{} {}\"{}/>",
            n(a.x), n(a.y), n(b.x), n(b.y),
            attrs(Color32::TRANSPARENT, stroke.width, stroke.color)
        )
        .unwrap(),
        Shape::Path(p) => {
            let c = match &p.stroke.color {
                epaint::ColorMode::Solid(c) => *c,
                _ => Color32::BLACK,
            };
            write!(out, "<path d=\"{}\"{}/>", points(&p.points, p.closed), attrs(p.fill, p.stroke.width, c)).unwrap()
        }
        Shape::Circle(c) => write!(
            out,
            "<circle cx=\"{}\" cy=\"{}\" r=\"{}\"{}/>",
            n(c.center.x), n(c.center.y), n(c.radius),
            attrs(c.fill, c.stroke.width, c.stroke.color)
        )
        .unwrap(),
        Shape::Ellipse(e) => write!(
            out,
            "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\"{}/>",
            n(e.center.x), n(e.center.y), n(e.radius.x), n(e.radius.y),
            attrs(e.fill, e.stroke.width, e.stroke.color)
        )
        .unwrap(),
        Shape::Rect(r) => write!(
            out,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\"{}/>",
            n(r.rect.min.x), n(r.rect.min.y), n(r.rect.width()), n(r.rect.height()),
            n(r.corner_radius.nw as f32),
            attrs(r.fill, r.stroke.width, r.stroke.color)
        )
        .unwrap(),
        Shape::QuadraticBezier(q) => {
            let [a, b, c] = q.points;
            write!(
                out,
                "<path d=\"M{} {}Q{} {} {} {}{}\"{}/>",
                n(a.x), n(a.y), n(b.x), n(b.y), n(c.x), n(c.y),
                if q.closed { "Z" } else { "" },
                attrs(q.fill, q.stroke.width, match &q.stroke.color { epaint::ColorMode::Solid(c) => *c, _ => Color32::BLACK })
            )
            .unwrap()
        }
        Shape::CubicBezier(q) => {
            let [a, b, c, d] = q.points;
            write!(
                out,
                "<path d=\"M{} {}C{} {} {} {} {} {}{}\"{}/>",
                n(a.x), n(a.y), n(b.x), n(b.y), n(c.x), n(c.y), n(d.x), n(d.y),
                if q.closed { "Z" } else { "" },
                attrs(q.fill, q.stroke.width, match &q.stroke.color { epaint::ColorMode::Solid(c) => *c, _ => Color32::BLACK })
            )
            .unwrap()
        }
        other => eprintln!("not drawn: {other:?}"),
    }
}

fn markup(o: Overlay) -> String {
    let mut out = String::new();
    for m in o.marks {
        if let Mark::Shape(s) = m {
            svg(&s, &mut out);
        }
    }
    out
}

fn main() {
    let src = std::fs::read_to_string(std::env::args().nth(1).expect("path to src/editor/icon.rs")).unwrap();
    let r = Rect::from_min_size(Pos2::ZERO, Vec2::splat(SIDE));
    // (Many pixels to the point: lines keep the places they're drawn at.)
    let ppp = 64.0;
    let mut entries = Vec::new();
    for line in src.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('"') else { continue };
        let Some((name, after)) = rest.split_once('"') else { continue };
        if !after.trim_start().starts_with("=> Icon::") {
            continue;
        }
        let Some(icon) = Icon::named(name) else { continue };
        let mut o = Overlay::default();
        icon::draw(&mut o, r, icon, Color32::BLACK, ppp);
        entries.push((name.to_string(), markup(o)));
    }
    for k in [
        Kind::Fill, Kind::Satin, Kind::Run, Kind::Skip, Kind::Contour, Kind::Blanket, Kind::Couching, Kind::Applique,
        Kind::Manual, Kind::Meander, Kind::Ripple, Kind::Cross, Kind::Tartan, Kind::Motif, Kind::Photo,
    ] {
        let mut o = Overlay::default();
        icon::draw_kind(&mut o, r, k, Color32::BLACK, ppp);
        entries.push((format!("kind-{}", k.name()), markup(o)));
    }
    let mut json = String::from("{\n");
    for (i, (name, m)) in entries.iter().enumerate() {
        let sep = if i + 1 < entries.len() { "," } else { "" };
        writeln!(json, "  \"{name}\": \"{}\"{sep}", m.replace('\\', "\\\\").replace('"', "\\\"")).unwrap();
    }
    json.push('}');
    println!("{json}");
}
