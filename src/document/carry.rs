//! What an element's look rests on outside itself: the stylesheet's rules,
//! what the groups it's in say, the gradients it refers to, the namespaces
//! its attributes are in. An element copied into another document takes
//! them with it (see `Document::copy`): left behind, it came out black, or
//! not at all, or the document couldn't be read with it in.

use super::{apply_edits, xml_escape};
use roxmltree::{Node, NodeId};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

/// What an element takes from the groups it's in when it doesn't say
/// itself, and what each is when nothing says. (A font's "" is left to the
/// reader.)
const INHERITED: [(&str, &str); 27] = [
    ("fill", "#000000"),
    ("fill-opacity", "1"),
    ("stroke", "none"),
    ("stroke-opacity", "1"),
    ("stroke-width", "1"),
    ("stroke-linecap", "butt"),
    ("stroke-linejoin", "miter"),
    ("stroke-miterlimit", "4"),
    ("stroke-dasharray", "none"),
    ("stroke-dashoffset", "0"),
    ("fill-rule", "nonzero"),
    ("color", "#000000"),
    ("visibility", "visible"),
    ("paint-order", "normal"),
    ("marker-start", "none"),
    ("marker-mid", "none"),
    ("marker-end", "none"),
    ("font-family", ""),
    ("font-size", ""),
    ("font-weight", "normal"),
    ("font-style", "normal"),
    ("font-stretch", "normal"),
    ("font-variant", "normal"),
    ("text-anchor", "start"),
    ("letter-spacing", "normal"),
    ("word-spacing", "normal"),
    ("writing-mode", "lr-tb"),
];

type Edits = Vec<(Range<usize>, String)>;

/// A node as the stylesheet's selectors are matched on it (as usvg does).
struct Matched<'a, 'i>(Node<'a, 'i>);

impl simplecss::Element for Matched<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.0.parent_element().map(Matched)
    }
    fn prev_sibling_element(&self) -> Option<Self> {
        self.0.prev_sibling_element().map(Matched)
    }
    fn has_local_name(&self, name: &str) -> bool {
        self.0.tag_name().name() == name
    }
    fn attribute_matches(&self, name: &str, op: simplecss::AttributeOperator) -> bool {
        self.0.attribute(name).is_some_and(|v| op.matches(v))
    }
    fn pseudo_class_matches(&self, class: simplecss::PseudoClass) -> bool {
        matches!(class, simplecss::PseudoClass::FirstChild) && self.prev_sibling_element().is_none()
    }
}

/// The text of a document's `<style>` elements.
pub(super) fn css_of(doc: &roxmltree::Document) -> Arc<str> {
    doc.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "style")
        .flat_map(|n| n.children().filter_map(|c| c.text()))
        .collect::<Vec<_>>()
        .join("\n")
        .into()
}

/// A document's elements, read for what they'd lose by leaving it.
pub(super) struct Source<'x, 'a, 'i> {
    xml: &'x str,
    by_id: HashMap<&'a str, Node<'a, 'i>>,
    sheet: simplecss::StyleSheet<'x>,
    css: &'x Arc<str>,
    inherited: HashMap<NodeId, Arc<BTreeMap<&'static str, String>>>,
    defs: HashMap<String, Arc<Def>>,
}

/// Something an element refers to by id: a gradient, a pattern, a clip.
#[derive(Debug)]
pub(super) struct Def {
    pub id: String,
    /// As it stands in its document, and as it's taken elsewhere.
    raw: String,
    pub xml: String,
    /// The stylesheet `raw` is read with.
    css: Arc<str>,
    id_range: Range<usize>,
    pub namespaces: Vec<(String, String)>,
}

impl Def {
    /// Whether a document that has `there` by this id, and the stylesheet
    /// `css`, has this already.
    fn is(&self, there: &str, css: &str) -> bool {
        there == self.xml || (there == self.raw && css == self.css.as_ref())
    }

    /// Its XML, under the id it has where it's pasted.
    pub fn named(&self, id: &str) -> String {
        let mut x = self.xml.clone();
        x.replace_range(self.id_range.clone(), &xml_escape(id));
        x
    }
}

/// An element's look as its own.
pub(super) struct Carried {
    pub xml: String,
    pub id_range: Range<usize>,
    /// What it takes from the groups it's in.
    pub inherits: Arc<BTreeMap<&'static str, String>>,
    pub namespaces: Vec<(String, String)>,
    pub defs: Vec<Arc<Def>>,
}

/// `name: value` pairs of a `style` attribute.
fn declarations(style: &str) -> Vec<(String, String)> {
    simplecss::DeclarationTokenizer::from(style)
        .map(|d| {
            let important = if d.important { " !important" } else { "" };
            (d.name.to_string(), format!("{}{important}", d.value))
        })
        .collect()
}

impl<'x, 'a, 'i> Source<'x, 'a, 'i> {
    pub fn new(xml: &'x str, doc: &'a roxmltree::Document<'i>, css: &'x Arc<str>) -> Self {
        Source {
            xml,
            by_id: super::elements_by_id(doc),
            sheet: simplecss::StyleSheet::parse(css),
            css,
            inherited: HashMap::new(),
            defs: HashMap::new(),
        }
    }

    pub fn by_id(&self, id: &str) -> Option<Node<'a, 'i>> {
        self.by_id.get(id).copied()
    }

    /// A matching definition can be reused only if its references still
    /// mean the same thing. Walk back from each conflicting ID through
    /// its users, including chains of aliases, at most once per ID.
    pub fn defs_to_copy<'d>(
        &self,
        defs: impl Iterator<Item = &'d Arc<Def>>,
    ) -> Vec<&'d Arc<Def>> {
        let mut seen = HashSet::new();
        let mut users: HashMap<String, Vec<&str>> = HashMap::new();
        let mut pending = Vec::new();
        let mut distinct = Vec::new();
        for d in defs {
            if !seen.insert(&d.id) {
                continue;
            }
            distinct.push(d);
            match self.by_id(&d.id) {
                Some(n) if d.is(&self.xml[n.range()], self.css) => {
                    for target in refs(&d.xml) {
                        users.entry(target).or_default().push(&d.id);
                    }
                }
                Some(_) => pending.push(d.id.as_str()),
                None => {}
            }
        }
        let mut conflicts = HashSet::new();
        while let Some(id) = pending.pop() {
            if conflicts.insert(id) && let Some(more) = users.remove(id) {
                pending.extend(more);
            }
        }
        distinct.retain(|d| conflicts.contains(d.id.as_str()) || self.by_id(&d.id).is_none());
        distinct
    }

    /// The `style` that says what the stylesheet says of `n` and what its
    /// own `style` does; None when the stylesheet says nothing of it.
    pub fn style(&self, n: Node) -> Option<String> {
        let mut said: Vec<(String, String, bool)> = Vec::new();
        for r in self.sheet.rules.iter().filter(|r| r.selector.matches(&Matched(n))) {
            for d in &r.declarations {
                if d.important || !said.iter().any(|s| s.2 && s.0 == d.name) {
                    said.retain(|s| s.0 != d.name);
                    said.push((d.name.to_string(), d.value.to_string(), d.important));
                }
            }
        }
        if said.is_empty() {
            return None;
        }
        for (name, value) in n.attribute("style").map(declarations).unwrap_or_default() {
            if !said.iter().any(|s| s.2 && s.0 == name) {
                said.retain(|s| s.0 != name);
                said.push((name, value, false));
            }
        }
        Some(
            said.iter()
                .map(|(k, v, _)| format!("{k}:{v}"))
                .collect::<Vec<_>>()
                .join(";"),
        )
    }

    /// The edits that write the stylesheet's say on `n` itself. (Its class
    /// goes: where it's put, the same name may mean something else.)
    pub fn style_edits(&self, n: Node, edits: &mut Edits) {
        if self.sheet.rules.is_empty() {
            return;
        }
        let plain = |name: &str| n.attributes().find(|a| a.namespace().is_none() && a.name() == name);
        if let Some(a) = plain("class") {
            edits.push((a.range(), String::new()));
        }
        self.write_style(n, edits);
    }

    /// Keep rules matched by id when ZigZag changes the element's id.
    /// Unlike a copy, the element stays in its document and keeps its class.
    pub fn keep_id_style(&self, n: Node, edits: &mut Edits) {
        if self.sheet.rules.iter().any(|r| {
            r.selector.specificity()[0] != 0 && r.selector.matches(&Matched(n))
        }) {
            self.write_style(n, edits);
        }
    }

    fn write_style(&self, n: Node, edits: &mut Edits) {
        let Some(style) = self.style(n) else { return };
        Self::set_style(self.xml, n, &style, edits);
    }

    /// On a copy the original stylesheet matches are already inline.
    /// A new match (e.g. g or g rect after expanding a use) must not
    /// override a presentation attribute or replace inherited paint.
    pub fn protect_copy(&self, xml: &str, n: Node, edits: &mut Edits) -> Option<()> {
        let mut protect = BTreeMap::new();
        let style = n.attribute("style").unwrap_or_default();
        for rule in self.sheet.rules.iter().filter(|r| r.selector.matches(&Matched(n))) {
            for d in &rule.declarations {
                let default = match d.name {
                    "display" => "inline",
                    "opacity" => "1",
                    "filter" | "mask" | "clip-path" => "none",
                    name if INHERITED.iter().any(|(k, _)| *k == name) => "inherit",
                    _ => continue,
                };
                // A newly matching important rule can win even over an
                // inline declaration. Keep the original use in that case.
                let inline = simplecss::DeclarationTokenizer::from(style)
                    .filter(|a| a.name == d.name)
                    .last();
                if d.important && inline.as_ref().is_none_or(|a| a.value != d.value) {
                    return None;
                }
                if inline.is_some() {
                    continue;
                }
                protect.insert(d.name, n.attribute(d.name).unwrap_or(default));
            }
        }
        if !protect.is_empty() {
            let mut pinned = String::new();
            for (name, value) in protect {
                pinned.push_str(&format!("{name}:{value};"));
            }
            pinned.push_str(style);
            Self::set_style(xml, n, &pinned, edits);
        }
        Some(())
    }

    fn set_style(xml: &str, n: Node, style: &str, edits: &mut Edits) {
        let style = xml_escape(style).replace('\'', "&apos;");
        match n.attributes().find(|a| a.namespace().is_none() && a.name() == "style") {
            Some(a) => edits.push((a.range_value(), style)),
            None => {
                let at = n.range().start;
                let name = xml[at + 1..]
                    .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                    .unwrap_or(0);
                let at = at + 1 + name;
                edits.push((at..at, format!(" style=\"{style}\"")));
            }
        }
    }

    /// What's inside `n` takes from `n` and the groups it's in.
    pub fn inherited(&mut self, n: Option<Node>) -> Arc<BTreeMap<&'static str, String>> {
        let Some(n) = n.filter(Node::is_element) else {
            return Arc::default();
        };
        if let Some(had) = self.inherited.get(&n.id()) {
            return had.clone();
        }
        let from = self.inherited(n.parent_element());
        let style = self.style(n).or_else(|| n.attribute("style").map(str::to_string));
        let decls = style.as_deref().map(declarations).unwrap_or_default();
        let mut own: Vec<(&'static str, String)> = Vec::new();
        for (name, _) in INHERITED {
            let said = decls
                .iter()
                .rev()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.trim_end_matches("!important").trim())
                .or_else(|| n.attribute(name));
            if let Some(v) = said.filter(|v| *v != "inherit") {
                own.push((name, v.to_string()));
            }
        }
        let all = if own.is_empty() {
            from
        } else {
            let mut m = (*from).clone();
            m.extend(own);
            Arc::new(m)
        };
        self.inherited.insert(n.id(), all.clone());
        all
    }

    /// The prefixes used in `xml`, part of `n`, and what they stand for.
    fn namespaces(n: Node, xml: &str) -> Vec<(String, String)> {
        n.namespaces()
            .filter_map(|s| Some((s.name()?, s.uri())))
            .filter(|(p, _)| *p != "xml" && xml.contains(&format!("{p}:")))
            .map(|(p, u)| (p.to_string(), u.to_string()))
            .collect()
    }

    /// The text from `start` to the end of `n`, the looks its elements get
    /// from the stylesheet written on them, and where `n`'s id is in it.
    fn own_text(&self, start: usize, n: Node<'a, 'i>) -> Option<(String, Range<usize>)> {
        let r = n.range();
        let id = n.attributes().find(|a| a.name() == "id")?.range_value();
        let mut edits = Edits::new();
        if !self.sheet.rules.is_empty() {
            let before = n.prev_sibling_element().filter(|p| p.range().start >= start);
            for e in before.into_iter().chain([n]).flat_map(|e| e.descendants()) {
                if e.is_element() {
                    self.style_edits(e, &mut edits);
                }
            }
        }
        let shift: isize = edits
            .iter()
            .filter(|(e, _)| e.end <= id.start)
            .map(|(e, s)| s.len() as isize - e.len() as isize)
            .sum();
        let at = |v: usize| (v as isize + shift) as usize - start;
        let id = at(id.start)..at(id.end);
        for (e, _) in &mut edits {
            *e = e.start - start..e.end - start;
        }
        Some((apply_edits(&self.xml[start..r.end], edits), id))
    }

    /// Element `n` (from `start`, where what comes just before it goes
    /// with it), and what it needs of this document to look as it does.
    pub fn carry(&mut self, start: usize, n: Node<'a, 'i>) -> Option<Carried> {
        let (xml, id_range) = self.own_text(start, n)?;
        let inherits = self.inherited(n.parent_element());
        let mut defs: Vec<Arc<Def>> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut look: Vec<String> = refs(&xml);
        look.extend(inherits.values().flat_map(|v| refs(v)));
        while let Some(id) = look.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            let Some(d) = self.by_id(&id) else { continue };
            // (Inside what's copied, or round it: not something apart.)
            if d.range().start >= start && d.range().end <= n.range().end
                || d.range().start <= start && d.range().end >= n.range().end
            {
                continue;
            }
            let def = match self.defs.get(&id) {
                Some(had) => had.clone(),
                None => {
                    let Some((xml, id_range)) = self.own_text(d.range().start, d) else {
                        continue;
                    };
                    let def = Arc::new(Def {
                        namespaces: Self::namespaces(d, &xml),
                        raw: self.xml[d.range()].to_string(),
                        css: self.css.clone(),
                        id: id.clone(),
                        xml,
                        id_range,
                    });
                    self.defs.insert(id, def.clone());
                    def
                }
            };
            look.extend(refs(&def.xml));
            defs.push(def);
        }
        Some(Carried {
            namespaces: Self::namespaces(n, &xml),
            xml,
            id_range,
            inherits,
            defs,
        })
    }
}

/// Each `#id` in `text` that refers to an element (`url(#id)`,
/// `href="#id"`; not a color): where the id is.
fn ref_ranges(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    for (at, _) in text.match_indices('#') {
        let before = text[..at].trim_end_matches(['"', '\'']);
        let before = before
            .strip_suffix("&quot;")
            .or_else(|| before.strip_suffix("&apos;"))
            .unwrap_or(before)
            .trim_end();
        let quoted = text[..at].ends_with(['"', '\'']);
        let href = quoted && before.strip_suffix('=')
            .is_some_and(|s| s.trim_end().ends_with("href"));
        if !(before.ends_with("url(") || href) {
            continue;
        }
        let rest = &text[at + 1..];
        let len = rest
            .find([')', '"', '\'', '&', '<'])
            .unwrap_or(rest.len());
        let id = rest[..len].trim_end();
        if !id.is_empty() {
            out.push(at + 1..at + 1 + id.len());
        }
    }
    out
}

fn refs(text: &str) -> Vec<String> {
    ref_ranges(text).into_iter().map(|r| text[r].to_string()).collect()
}

/// `text` with what it refers to called by the names in `names`.
pub(super) fn rename_refs(text: &str, names: &HashMap<String, String>) -> String {
    let edits = ref_ranges(text)
        .into_iter()
        .filter_map(|r| Some((r.clone(), xml_escape(names.get(&text[r])?))))
        .collect();
    apply_edits(text, edits)
}

/// The attributes that make what took `from` from its groups look the same
/// where it would take `to`.
pub(super) fn inherited_attributes(
    from: &BTreeMap<&'static str, String>,
    to: &BTreeMap<&'static str, String>,
    names: &HashMap<String, String>,
) -> String {
    let mut out = String::new();
    for (name, unsaid) in INHERITED {
        let (was, now) = (from.get(name), to.get(name));
        if was == now && (names.is_empty() || was.is_none()) {
            continue;
        }
        let v = rename_refs(was.map_or(unsaid, String::as_str), names);
        if !v.is_empty() && Some(&v) != now {
            out.push_str(&format!(" {name}=\"{}\"", xml_escape(&v)));
        }
    }
    out
}

/// `xml` with the entities its doctype names written out where they're
/// used: Illustrator's older files keep each style in one
/// (`style="&st0;"`), and an element taken out of the file would be left
/// with a name that says nothing. The doctype stays. As it was when there
/// are none, or one holds elements.
pub(super) fn entities_written_out(xml: &str) -> Option<String> {
    let first = xml.find("<!ENTITY")?;
    let root = super::root_tag(xml)?;
    let body = root.as_ptr() as usize - xml.as_ptr() as usize;
    if first > body {
        return None;
    }
    let mut named: HashMap<&str, String> = HashMap::new();
    for decl in xml[..body].split("<!ENTITY").skip(1) {
        let mut d = decl.trim_start();
        if d.starts_with('%') {
            return None;
        }
        let name = &d[..d.find(char::is_whitespace)?];
        d = d[name.len()..].trim_start();
        let Some(q) = d.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            continue; // (In a file of its own: SYSTEM.)
        };
        let value = &d[1..1 + d[1..].find(q)?];
        if value.contains('<') {
            return None;
        }
        // (It may name ones before it.)
        let value = replaced(value, &named);
        if value.len() > 1 << 16 {
            return None;
        }
        // (The first of a name counts.)
        named.entry(name).or_insert_with(|| value.replace('"', "&quot;").replace('\'', "&apos;"));
    }
    let mut out = xml[..body].to_string();
    let mut rest = &xml[body..];
    while let Some(at) = rest.find('<') {
        // Not in a comment or CDATA, where an `&` is only an `&`.
        let skip = [("<!--", "-->"), ("<![CDATA[", "]]>")]
            .into_iter()
            .find(|(open, _)| rest[at..].starts_with(open))
            .and_then(|(_, close)| rest[at..].find(close).map(|e| at + e + close.len()));
        let end = skip.unwrap_or(at + 1);
        if skip.is_some() {
            out.push_str(&replaced(&rest[..at], &named));
            out.push_str(&rest[at..end]);
        } else {
            out.push_str(&replaced(&rest[..end], &named));
        }
        rest = &rest[end..];
        if out.len() > xml.len() * 4 + (64 << 20) {
            return None;
        }
    }
    out.push_str(&replaced(rest, &named));
    Some(out)
}

fn replaced(text: &str, named: &HashMap<&str, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match rest.find(';').and_then(|e| Some((e, named.get(&rest[1..e])?))) {
            Some((e, v)) => {
                out.push_str(v);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_definitions_share_one_stylesheet() {
        let xml = r#"<svg xmlns="http://www.w3.org/2000/svg">
            <style>stop { stop-color: red }</style>
            <defs><linearGradient id="a"/><linearGradient id="b"/></defs>
            <rect id="r" fill="url(#a)" stroke="url(#b)"/>
        </svg>"#;
        let doc = crate::svg::parse_xml(xml).unwrap();
        let css = css_of(&doc);
        let mut source = Source::new(xml, &doc, &css);
        let n = source.by_id("r").unwrap();
        let defs = source.carry(n.range().start, n).unwrap().defs;
        assert_eq!(defs.len(), 2);
        assert!(Arc::ptr_eq(&defs[0].css, &defs[1].css));
    }
}
