use crate::document::{Document, SavedTrace};
use crate::geom::{P, translation};
use fixture::add;

#[path = "../document/trace_fixture.rs"]
mod fixture;

#[test]
fn agents_recolor_and_convert_a_trace() {
    use crate::editor::{Editor, workspace::Workspace};
    let mut d = Document::empty();
    add(&mut d, None);
    let mut ed = Editor::new(d);
    ed.names = ed.doc.object_names();
    let mut ws = Workspace::default();
    let args = serde_json::json!({"object":ed.names[0],"color":"#6789ab"});
    assert!(ws.tool_set_object(&mut ed, &args).is_ok());
    assert_eq!(ed.doc.shapes[0].color, [0x67, 0x89, 0xab]);
    assert!(ed.doc.trace_id(0).is_some());
    let args = serde_json::json!({"object":ed.names[0]});
    assert!(ws.tool_convert_trace(&mut ed, &args).is_ok());
    assert!(ed.doc.trace_id(0).is_none());
    assert_eq!(ed.doc.shapes[0].color, [0x67, 0x89, 0xab]);
    assert!(ws.tool_convert_trace(&mut ed, &args).is_err(), "it isn't one now");
    let args = serde_json::json!({"object":ed.names[0],"kind":"satin"});
    assert!(ws.tool_set_object(&mut ed, &args).is_ok());
}

#[test]
fn a_live_trace_has_no_direction_line_to_drag() {
    use crate::editor::{Editor, tool::Tool, workspace::Workspace};
    use epaint::emath::Rect;
    let mut d = Document::empty();
    add(&mut d, None);
    let id = d.trace_id(0).unwrap().to_owned();
    let mut ed = Editor::new(d);
    let mut ws = Workspace::default();
    let rect = Rect::from_min_max([0., 0.].into(), [800., 600.].into());
    for live in [true, false] {
        if !live {
            ed.doc.convert_trace(&id).unwrap();
        }
        ed.set_selection(&[0]);
        ws.tool = Tool::Select;
        assert_eq!(ws.angle_indicator(&ed, rect, 0).is_none(), live);
        for tool in [Tool::Direct, Tool::Angle] {
            ws.tool = tool;
            assert_eq!(ws.has_editable_path(&mut ed), !live);
            assert_eq!(ws.editable_path(&mut ed).is_none(), live);
        }
    }
}

#[test]
fn fix_issues_passes_a_trace_by() {
    use crate::editor::{Editor, workspace::Workspace};
    use crate::params::Kind;
    let narrow = r##"<svg xmlns="http://www.w3.org/2000/svg" width="2mm" height="30mm" viewBox="0 0 2 30"><path id="n" fill="#336699" d="M0 0H1.2V30H0Z"/></svg>"##;
    let mut d = Document::empty();
    d.add_svg(narrow, Default::default()).unwrap();
    d.transform(&[0], translation(P::new(100., 0.))).unwrap();
    let added = d.add_svg(narrow, Default::default()).unwrap();
    for s in &mut d.shapes {
        s.params.kind = Some(Kind::Fill);
    }
    let saved = SavedTrace {
        original: "data:image/png;base64,YQ==".into(),
        mask: None,
        settings: "v=1".into(),
    };
    d.keep_trace(&added, saved, None).unwrap();
    let mut ed = Editor::new(d);
    ed.names = ed.doc.object_names();
    let mut ws = Workspace::default();
    ws.plan_now(&mut ed);
    assert_eq!(ed.issues.len(), 2, "{:?}", ed.issues);
    let live = ed.issues.iter().find(|i| ed.doc.trace_id(i.shape.unwrap()).is_some()).unwrap().clone();
    assert!(ws.fix_options(&ed, &live).is_empty());
    assert_eq!(ws.fix_issues(&mut ed).made.len(), 1);
    for (i, s) in ed.doc.shapes.iter().enumerate() {
        let want = if ed.doc.trace_id(i).is_some() { Kind::Fill } else { Kind::Satin };
        assert_eq!(s.params.kind, Some(want));
    }
}

#[test]
fn agent_edits_cannot_change_or_silently_delete_sibling_paths() {
    use crate::editor::{Editor, workspace::Workspace};
    let mut d = Document::empty();
    add(&mut d, None);
    let mut ed = Editor::new(d);
    ed.names = ed.doc.object_names();
    let mut ws = Workspace::default();
    let before = ed.doc.to_svg().unwrap();
    let args = serde_json::json!({"object":ed.names[0],"kind":"satin"});
    assert!(ws.tool_set_object(&mut ed, &args).is_err());
    // A path's thread and its stitches at once: neither.
    let both = serde_json::json!({"object":ed.names[0],"color":"#6789ab","angle_deg":20});
    assert!(ws.tool_set_object(&mut ed, &both).is_err());
    assert!(ws.tool_delete_object(&mut ed, &args).is_err());
    assert_eq!(ed.doc.to_svg().unwrap(), before);
    assert!(ed.undo.is_empty());
    let names = ed.names.clone();
    let args = serde_json::json!({"objects":names});
    assert!(ws.tool_delete_object(&mut ed, &args).is_ok());
    assert!(ed.doc.shapes.is_empty());
    assert_eq!(ed.deleted_names, names);
}

#[test]
fn layer_flags_survive_while_per_path_edits_are_ignored() {
    use crate::editor::{Editor, History};
    let mut d = Document::empty();
    add(&mut d, None);
    let id = d.trace_id(0).unwrap().to_owned();
    let mut ed = Editor::new(d);
    let mut snap = None;
    ed.note_in_place_snap(&mut snap);
    let angle = ed.doc.shapes[0].params.angle;
    ed.doc.shapes[0].params.angle = Some(33.);
    assert!(!ed.finish_in_place(&mut snap, false, true, false).0);
    assert_eq!(ed.doc.shapes[0].params.angle, angle);
    for s in &mut ed.doc.shapes {
        s.params.lock = Some(true);
        s.params.hide = Some(true);
    }
    assert!(ed.finish_in_place(&mut snap, false, true, false).0);
    assert!(
        ed.doc
            .shapes
            .iter()
            .all(|s| s.params.locked() && s.params.hidden())
    );
    assert!(ed.step(History::Undo));
    assert!(
        ed.doc
            .shapes
            .iter()
            .all(|s| !s.params.locked() && !s.params.hidden())
    );
    assert!(ed.step(History::Redo));
    add(&mut ed.doc, Some(&id));
    assert!(
        ed.doc
            .shapes
            .iter()
            .all(|s| s.params.locked() && s.params.hidden())
    );
}
