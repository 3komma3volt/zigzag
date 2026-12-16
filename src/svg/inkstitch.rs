//! Ink/Stitch's stitch settings on an SVG's lines: how a line is sewn
//! (each node a needle point, a running stitch, a zigzag), its stitch
//! length and its passes, as Ink/Stitch writes them in its own attributes.
//!
//! They sit under ZigZag's own settings: what an element's id says wins,
//! since ZigZag writes its settings there when it saves (and leaves
//! Ink/Stitch's attributes as they were).

use crate::params::Params;
use std::collections::HashMap;

/// Ink/Stitch's namespace.
const NS: &str = "http://inkstitch.org/namespace";

/// Once a run setting has been cleared, the id contains the complete
/// ZigZag run settings. Missing values now mean the fabric defaults.
pub(crate) const RUN_DEFAULTS: &str = "data-zigzag-run-defaults";

pub(crate) fn needs_run_defaults(n: roxmltree::Node, current: &Params) -> bool {
    if n.has_attribute(RUN_DEFAULTS)
        || !(current.len.is_none() && n.has_attribute((NS, "running_stitch_length_mm"))
            || current.repeats.is_none() && n.has_attribute((NS, "repeats")))
    {
        return false;
    }
    let ink = stroke_params(|name| n.attribute((NS, name)));
    (current.len.is_none() && ink.len.is_some())
        || (current.repeats.is_none() && ink.repeats.is_some())
}

/// The settings Ink/Stitch gives each element's line, by element id: only
/// elements it says something about that ZigZag reads.
pub(super) fn stroke_settings(doc: &roxmltree::Document) -> HashMap<String, Params> {
    doc.descendants()
        .filter(|n| n.is_element())
        .filter_map(|n| {
            let id = n.attribute("id")?;
            if !n.attributes().any(|a| a.namespace() == Some(NS)) {
                return None;
            }
            let mut p = stroke_params(|name| n.attribute((NS, name)));
            if n.has_attribute(RUN_DEFAULTS) {
                p.len = None;
                p.repeats = None;
            }
            (p != Params::default()).then(|| (id.to_string(), p))
        })
        .collect()
}

/// One element's line settings, `attr` giving its Ink/Stitch attributes.
fn stroke_params<'a>(attr: impl Fn(&str) -> Option<&'a str>) -> Params {
    let yes = |name: &str| attr(name).is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
    let mut tokens: Vec<String> = Vec::new();
    // `manual_stitch="true"` is how Ink/Stitch before 3.0 said it.
    let method = attr("stroke_method").map(str::trim);
    let manual = method == Some("manual_stitch") || yes("manual_stitch");
    if manual {
        // Each node is a needle point: nothing else applies.
        tokens.push("manual".into());
    } else if !yes("satin_column") {
        match method {
            Some("running_stitch") => tokens.push("run".into()),
            // A zigzag the width of the line: ZigZag's satin along it.
            Some("zigzag_stitch") => tokens.push("satin".into()),
            _ => {}
        }
        if let Some(mm) = number(attr("running_stitch_length_mm")) {
            tokens.push(format!("l={mm}"));
        }
        // Ink/Stitch's passes: 1 there, 2 there and back, 3 a triple run.
        if let Some(n) = number(attr("repeats")) {
            tokens.push(format!("r={}", n.round()));
        }
    }
    Params::parse(&tokens.join(" "))
}

fn number(v: Option<&str>) -> Option<f64> {
    v?.trim().parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::Kind;

    fn settings(attrs: &str) -> Params {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="{NS}"><path id="p" d="M0 0 L10 0" {attrs}/></svg>"#
        );
        let doc = roxmltree::Document::parse(&svg).unwrap();
        stroke_settings(&doc).remove("p").unwrap_or_default()
    }

    #[test]
    fn manual_stitch_either_way_it_is_written() {
        assert_eq!(settings(r#"inkstitch:stroke_method="manual_stitch""#).kind, Some(Kind::Manual));
        assert_eq!(settings(r#"inkstitch:manual_stitch="True""#).kind, Some(Kind::Manual));
        // Its run length is for a running stitch: not a manual one's.
        let p = settings(
            r#"inkstitch:stroke_method="manual_stitch" inkstitch:running_stitch_length_mm="1.5""#,
        );
        assert_eq!(p.len, None);
    }

    #[test]
    fn a_running_stitch_keeps_its_length_and_passes() {
        let p = settings(
            r#"inkstitch:stroke_method="running_stitch" inkstitch:running_stitch_length_mm="4" inkstitch:repeats="3""#,
        );
        assert_eq!((p.kind, p.len, p.repeats), (Some(Kind::Run), Some(4.0), Some(3)));
        // A length alone leaves the stitch type to the line.
        let p = settings(r#"inkstitch:running_stitch_length_mm="1.5""#);
        assert_eq!((p.kind, p.len), (None, Some(1.5)));
    }

    #[test]
    fn other_namespaces_and_satin_columns_are_left_alone() {
        assert_eq!(settings(r#"stroke_method="manual_stitch""#), Params::default());
        assert_eq!(
            settings(r#"inkstitch:satin_column="true" inkstitch:stroke_method="running_stitch""#),
            Params::default()
        );
    }
}
