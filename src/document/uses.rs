//! `<use>`: an element drawn again somewhere else (Inkscape's clones,
//! Illustrator's symbols). What one draws has no element of its own, so it
//! couldn't be moved, recolored or copied, and with one in the selection
//! nothing else could either. Opened, each becomes a group holding a copy
//! of what it draws, where and as it draws it.

use super::carry::{Source, css_of};
use super::edit::{fmt_matrix, parse_transform};
use super::{DRAWABLE, NON_RENDERED, apply_edits, xml_escape};
use crate::geom::{Affine, IDENTITY, affine_mul, translation, P};
use roxmltree::Node;
use std::ops::Range;

/// How deep clones of clones go, how many there may be, and how much text
/// they may come to: past any of these, the file is left as it was.
const DEEPEST: usize = 24;
const MOST: usize = 50_000;
const LONGEST: usize = 64 << 20;

struct Writer<'x, 'a, 'i> {
    xml: &'x str,
    from: Source<'x, 'a, 'i>,
    /// Ids taken, and the last number given to a group made here.
    ids: super::CopyIds,
    next: usize,
    /// What a symbol fits in when its `<use>` doesn't say.
    view: (f64, f64),
    made: usize,
    length: usize,
    too_much: bool,
}

fn is(n: Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}

fn href<'a>(n: Node<'a, '_>) -> Option<&'a str> {
    n.attributes()
        .find(|a| a.name() == "href")
        .and_then(|a| a.value().trim().strip_prefix('#'))
}

/// A length in user units. Percentages use the enclosing viewport's
/// width for x and width, its height for y and height.
fn length(n: Node, name: &str, relative_to: Option<f64>) -> Option<Option<f64>> {
    let Some(v) = n.attribute(name) else {
        return Some(None);
    };
    use svgtypes::LengthUnit as U;
    let l: svgtypes::Length = v.trim().parse().ok()?;
    let k = match l.unit {
        U::None | U::Px => 1.0,
        U::In => 96.0,
        U::Cm => 96.0 / 2.54,
        U::Mm => 96.0 / 25.4,
        U::Pt => 96.0 / 72.0,
        U::Pc => 16.0,
        U::Percent => relative_to? / 100.0,
        _ => return None,
    };
    Some(Some(l.number * k))
}

/// Nested SVGs establish their own user coordinates. Position and scale
/// stay on the enclosing elements and are applied by the SVG importer.
fn enclosing_view(n: Node, root: Node, page: (f64, f64)) -> Option<(f64, f64)> {
    let parents: Vec<_> = n.ancestors()
        .take_while(|&a| a != root)
        .filter(|&a| is(a, "svg"))
        .collect();
    parents.into_iter().rev().try_fold(page, |(w, h), svg| {
        if let Some(v) = svg.attribute("viewBox") {
            let v = v.parse::<svgtypes::ViewBox>().ok()?;
            Some((v.w, v.h))
        } else {
            Some((length(svg, "width", Some(w))?.unwrap_or(w),
                length(svg, "height", Some(h))?.unwrap_or(h)))
        }
    })
}

/// How a symbol's `viewBox` goes in a `w` × `h` box.
fn fitted(symbol: Node, w: f64, h: f64) -> Option<Affine> {
    let Some(v) = symbol.attribute("viewBox") else {
        return Some(IDENTITY);
    };
    let v: svgtypes::ViewBox = v.parse().ok()?;
    if v.w <= 0.0 || v.h <= 0.0 || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let fit: svgtypes::AspectRatio = symbol
        .attribute("preserveAspectRatio")
        .and_then(|a| a.parse().ok())
        .unwrap_or_default();
    use svgtypes::Align as A;
    let (mut sx, mut sy) = (w / v.w, h / v.h);
    if fit.align != A::None {
        let s = if fit.slice { sx.max(sy) } else { sx.min(sy) };
        (sx, sy) = (s, s);
    }
    let (ax, ay) = match fit.align {
        A::None | A::XMinYMin => (0.0, 0.0),
        A::XMidYMin => (0.5, 0.0),
        A::XMaxYMin => (1.0, 0.0),
        A::XMinYMid => (0.0, 0.5),
        A::XMidYMid => (0.5, 0.5),
        A::XMaxYMid => (1.0, 0.5),
        A::XMinYMax => (0.0, 1.0),
        A::XMidYMax => (0.5, 1.0),
        A::XMaxYMax => (1.0, 1.0),
    };
    Some([
        sx,
        0.0,
        0.0,
        sy,
        (w - v.w * sx) * ax - v.x * sx,
        (h - v.h * sy) * ay - v.y * sy,
    ])
}

impl<'a, 'i> Writer<'_, 'a, 'i> {
    /// `id`, as a copy of what has it: its name and settings, a number on.
    fn fresh(&mut self, id: &str) -> String {
        let base = id.rsplit_once("_#").map_or(id, |(b, _)| b);
        self.ids.fresh(base)
    }

    /// The edits that make `n`, copied, an element of its own; None when
    /// something in it is drawn by a `<use>` that can't be written out.
    fn copy_edits(
        &mut self,
        n: Node<'a, 'i>,
        path: &mut Vec<Node<'a, 'i>>,
        viewport: Option<(f64, f64)>,
        edits: &mut Vec<(Range<usize>, String)>,
    ) -> Option<()> {
        if self.too_much {
            return None;
        }
        if is(n, "use") {
            edits.push((n.range(), self.written(n, path, true, viewport)?));
            return Some(());
        }
        // (Pictures are kept apart, by the ids they have.)
        if is(n, "image") || is(n, "svg") {
            return None;
        }
        // The wrapper is a group, so percentages left on its children
        // would be relative to the page. Resolve them in the symbol's own
        // units, before its fitted transform is applied.
        if let Some((w, h)) = viewport {
            for a in n.attributes().filter(|a| a.namespace().is_none() && a.value().contains('%')) {
                let basis = match a.name() {
                    "x" | "x1" | "x2" | "cx" | "dx" | "rx" | "width" => w,
                    "y" | "y1" | "y2" | "cy" | "dy" | "ry" | "height" => h,
                    "r" | "stroke-width" | "stroke-dashoffset" => w.hypot(h) / 2f64.sqrt(),
                    _ => continue,
                };
                let v = length(n, a.name(), Some(basis))??;
                edits.push((a.range_value(), v.to_string()));
            }
        }
        self.from.style_edits(n, edits);
        if let Some(a) = n.attributes().find(|a| a.name() == "id") {
            edits.push((a.range_value(), xml_escape(&self.fresh(a.value()))));
        }
        for c in n.children().filter(Node::is_element) {
            self.copy_edits(c, path, viewport, edits)?;
        }
        Some(())
    }

    fn copied(
        &mut self,
        n: Node<'a, 'i>,
        path: &mut Vec<Node<'a, 'i>>,
        viewport: Option<(f64, f64)>,
    ) -> Option<String> {
        let mut edits = Vec::new();
        self.copy_edits(n, path, viewport, &mut edits)?;
        let start = n.range().start;
        for (r, _) in &mut edits {
            *r = r.start - start..r.end - start;
        }
        Some(apply_edits(&self.xml[n.range()], edits))
    }

    /// The group that stands for the `<use>` `n` (`copy`: one within
    /// something another draws). `path`: the ones it's being written for.
    fn written(
        &mut self,
        n: Node<'a, 'i>,
        path: &mut Vec<Node<'a, 'i>>,
        copy: bool,
        viewport: Option<(f64, f64)>,
    ) -> Option<String> {
        let what = self.from.by_id(href(n)?)?;
        self.made += 1;
        if self.made > MOST || self.length > LONGEST {
            self.too_much = true;
        }
        if self.too_much
            || path.len() >= DEEPEST
            || path.contains(&what)
            || n.ancestors().any(|a| a == what)
        {
            return None;
        }
        let symbol = is(what, "symbol");
        if !symbol && !is(what, "g") && !is(what, "use") && !DRAWABLE.contains(&what.tag_name().name()) {
            return None;
        }
        let view = viewport.unwrap_or(self.view);
        let x = length(n, "x", Some(view.0))?.unwrap_or(0.0);
        let y = length(n, "y", Some(view.1))?.unwrap_or(0.0);
        let mut m = affine_mul(
            n.attribute("transform").map_or(IDENTITY, parse_transform),
            translation(P::new(x, y)),
        );
        path.push(what);
        let inner = if symbol {
            let w = length(n, "width", Some(view.0))?.unwrap_or(view.0);
            let h = length(n, "height", Some(view.1))?.unwrap_or(view.1);
            m = affine_mul(m, fitted(what, w, h)?);
            // Percentages in a symbol are of its viewBox, when it has one.
            let inside = what
                .attribute("viewBox")
                .and_then(|v| v.parse::<svgtypes::ViewBox>().ok())
                .map_or((w, h), |v| (v.w, v.h));
            let mut s = String::new();
            for c in what.children().filter(Node::is_element) {
                s.push_str(&self.copied(c, path, Some(inside))?);
            }
            s
        } else {
            self.copied(what, path, viewport)?
        };
        path.pop();
        // A prefix the file's elements have, its groups have too.
        let tag = &self.xml[n.range().start + 1..];
        let tag = &tag[..tag.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?];
        let g = format!("{}g", tag.strip_suffix("use")?);
        let mut out = format!("<{g}");
        // A prefix can be declared on <defs> or <symbol> itself. The
        // copied children no longer have that ancestor.
        for ns in what.namespaces() {
            if let Some(p) = ns.name()
                && p != "xml"
                && n.parent_element().and_then(|parent| parent.lookup_namespace_uri(Some(p))) != Some(ns.uri())
                && inner.contains(&format!("{p}:"))
            {
                out.push_str(&format!(" xmlns:{p}=\"{}\"", xml_escape(ns.uri())));
            }
        }
        let id = match n.attribute("id") {
            Some(id) if copy => self.fresh(id),
            Some(id) => id.to_string(),
            // One nobody named isn't a group anyone made.
            None => loop {
                self.next += 1;
                let id = format!("tl-added-{}", self.next);
                if self.ids.used.insert(id.clone()) {
                    break id;
                }
            },
        };
        out.push_str(&format!(" id=\"{}\"", xml_escape(&id)));
        let style = self
            .from
            .style(n)
            .or_else(|| n.attribute("style").map(str::to_string));
        if let Some(style) = style {
            out.push_str(&format!(" style=\"{}\"", xml_escape(&style)));
        }
        for a in n.attributes() {
            if a.namespace().is_some()
                || matches!(
                    a.name(),
                    "id" | "style" | "class" | "x" | "y" | "width" | "height" | "href" | "transform"
                )
            {
                continue;
            }
            out.push_str(&format!(" {}=\"{}\"", a.name(), xml_escape(a.value())));
        }
        // What the symbol itself says, for what's in it.
        let inner = if symbol {
            let said: String = what
                .attributes()
                .filter(|a| {
                    a.namespace().is_none()
                        && !matches!(
                            a.name(),
                            "id" | "class" | "viewBox" | "preserveAspectRatio" | "x" | "y"
                                | "width" | "height" | "refX" | "refY" | "style" | "overflow"
                        )
                })
                .map(|a| format!(" {}=\"{}\"", a.name(), xml_escape(a.value())))
                .chain(
                    self.from
                        .style(what)
                        .or_else(|| what.attribute("style").map(str::to_string))
                        .map(|s| format!(" style=\"{}\"", xml_escape(&s))),
                )
                .collect();
            if said.is_empty() {
                inner
            } else {
                self.next += 1;
                format!("<{g} id=\"tl-added-s{}\"{said}>{inner}</{g}>", self.next)
            }
        } else {
            inner
        };
        if m != IDENTITY {
            out.push_str(&format!(" transform=\"{}\"", fmt_matrix(m)));
        }
        out.push_str(&format!(">{inner}</{g}>"));
        self.length += inner.len();
        Some(out)
    }
}

/// `xml` with what each `<use>` draws written in its place; None when
/// there's nothing to write (or it would come to too much).
pub(super) fn written_out(xml: &str) -> Option<String> {
    if !xml.contains("<use") && !xml.contains(":use") {
        return None;
    }
    let doc = crate::svg::parse_xml(xml).ok()?;
    let css = css_of(&doc);
    let root = doc.root_element();
    let view = root
        .attribute("viewBox")
        .and_then(|v| v.parse::<svgtypes::ViewBox>().ok())
        .map(|v| (v.w, v.h))
        .or_else(|| Some((length(root, "width", None)??, length(root, "height", None)??)))
        .unwrap_or((100.0, 100.0));
    let mut w = Writer {
        xml,
        from: Source::new(xml, &doc, &css),
        ids: super::CopyIds {
            used: doc
                .descendants()
                .filter_map(|n| n.attribute("id").map(str::to_string))
                .collect(),
            ..Default::default()
        },
        next: super::highest_numbered_id(xml),
        view,
        made: 0,
        length: 0,
        too_much: false,
    };
    let mut edits = Vec::new();
    for n in doc.descendants().filter(|n| is(*n, "use")) {
        if n.ancestors().any(|a| {
            a.is_element() && (NON_RENDERED.contains(&a.tag_name().name()) || a != n && is(a, "use"))
        }) {
            continue;
        }
        if let Some(local) = enclosing_view(n, root, view)
            && let Some(g) = w.written(n, &mut Vec::new(), false, Some(local))
        {
            edits.push((n.range(), g));
        }
        if w.too_much {
            return None;
        }
    }
    if edits.is_empty() {
        return None;
    }
    if css.is_empty() {
        return Some(apply_edits(xml, edits));
    }
    // Match selectors against the new tree, but only adjust the copies.
    // The replacements are disjoint and in document order.
    let mut shift = 0isize;
    let mut ranges = Vec::with_capacity(edits.len());
    for (r, s) in &edits {
        let start = r.start.checked_add_signed(shift)?;
        ranges.push(start..start + s.len());
        shift += s.len() as isize - r.len() as isize;
    }
    let out = apply_edits(xml, edits);
    let expanded = crate::svg::parse_xml(&out).ok()?;
    let mut ranges = ranges.into_iter().peekable();
    let mut fixes = Vec::new();
    for n in expanded.descendants().filter(Node::is_element) {
        let at = n.range().start;
        while ranges.peek().is_some_and(|r| r.end <= at) {
            ranges.next();
        }
        if ranges.peek().is_some_and(|r| r.contains(&at)) {
            w.from.protect_copy(&out, n, &mut fixes)?;
        }
    }
    drop(expanded);
    Some(if fixes.is_empty() { out } else { apply_edits(&out, fixes) })
}

#[test]
fn nested_symbol_uses_the_local_viewport() {
    use super::Document;
    for viewport in [r#"width="25%" height="25%""#, r#"width="50" height="50" viewBox="0 0 25 25""#] {
        let shape = |length: &str| {
            let xml = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">
                <defs><symbol id="dot" viewBox="0 0 10 10"><rect width="100%" height="100%"/></symbol></defs>
                <svg x="5" y="5" {viewport}><use href="#dot" x="{length}" width="{length}" height="{length}"/></svg></svg>"##);
            Document::from_svg(&xml, "nested", None).unwrap()
        };
        let (a, b) = (shape("50%"), shape("12.5"));
        let bounds = |d: &Document| {
            let artwork = crate::svg::shapes_bounds(&d.shapes);
            let sewn = d.plan().bounds();
            (artwork.min, artwork.max, sewn.min, sewn.max)
        };
        assert_eq!(bounds(&a), bounds(&b));
    }
}
