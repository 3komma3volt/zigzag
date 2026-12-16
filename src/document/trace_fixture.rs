//! Live trace shared by the document and editor tests.
use crate::document::{Document, SavedTrace};

pub const ART: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><path id="a" fill="#ff0000" d="M0 0H20V20H0Z"/><path id="b" fill="#00aa00" d="M20 0H40V20H20Z"/></svg>"##;
pub fn add(d: &mut Document, replace: Option<&str>) -> Vec<usize> {
    let added = d.add_svg(ART, Default::default()).unwrap();
    d.keep_trace(
        &added,
        SavedTrace {
            original: "data:image/png;base64,YQ==".into(),
            mask: Some("data:image/png;base64,Yg==".into()),
            settings: "v=1".into(),
        },
        replace,
    )
    .unwrap()
}
