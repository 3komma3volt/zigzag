//! What's selected, and the groups entered to select inside them
//! (Illustrator's isolation mode).
//!
//! An object is selected by its uid, which an edit that reorders the
//! objects doesn't change: the primary one (`Editor::selected`), and the
//! rest (`Editor::multi`). Reference images are selected by their ids
//! (`Editor::images`); which images there are is the window's to say.

use super::{Editor, SelMemo};
use crate::svg::Shape;

/// Stable object identity. Stitch-only tools continue to ask for shape indices;
/// layout tools carry both kinds without inventing stitch shapes for images.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectionId {
    Shape(usize),
    Image(String),
}

/// Whether the objects at `members` are one thing drawn: a single object,
/// or a shape and its outline (one element of the artwork, sewn as two).
/// A group holding only that is "a group of one".
pub fn one_thing(shapes: &[Shape], members: &[usize]) -> bool {
    match members {
        [] | [_] => true,
        [first, rest @ ..] => {
            let id = &shapes[*first].id;
            !id.is_empty() && rest.iter().all(|&i| shapes[i].id == *id)
        }
    }
}

impl Editor {
    /// The primary selected object, as an index.
    pub fn sel_index(&self) -> Option<usize> {
        self.selected
            .and_then(|uid| self.doc.shapes.iter().position(|s| s.uid == uid))
    }

    /// Make object `i` the primary selection (none: no primary), and the
    /// images not selected.
    pub fn select_index(&mut self, i: Option<usize>) {
        self.images.clear();
        self.selected = i.and_then(|i| self.doc.shapes.get(i)).map(|s| s.uid);
    }

    /// Select the objects `indices`, the first of them primary.
    pub fn set_selection(&mut self, indices: &[usize]) {
        self.select_index(indices.first().copied());
        self.multi = indices
            .iter()
            .skip(1)
            .filter_map(|&i| self.doc.shapes.get(i))
            .map(|s| s.uid)
            .collect();
    }

    /// Select the objects with these uids (those still there).
    pub fn restore_selection(&mut self, uids: &[usize]) {
        self.images.clear();
        self.selected = uids.first().copied();
        self.multi.clear();
        self.multi.extend(uids.iter().skip(1).copied());
        self.prune_selected_shapes();
    }

    /// Preserve the order of the selection when some objects disappeared.
    pub(super) fn prune_selected_shapes(&mut self) {
        if !self.multi.is_empty() {
            let live: std::collections::HashSet<_> =
                self.doc.shapes.iter().map(|s| s.uid).collect();
            self.multi.retain(|uid| live.contains(uid));
        }
        if self.sel_index().is_none() {
            self.selected = (!self.multi.is_empty()).then(|| self.multi.remove(0));
        }
    }

    /// Shift-click: add or remove an object from the selection (the
    /// images selected stay so).
    pub fn toggle_selected(&mut self, i: usize) {
        let mut sel = self.sel_indices();
        if let Some(k) = sel.iter().position(|&j| j == i) {
            sel.remove(k);
        } else {
            sel.push(i);
        }
        let images = std::mem::take(&mut self.images);
        self.set_selection(&sel);
        self.images = images;
    }

    /// Whether `m` is still the selection as it is (see [`SelMemo`]).
    pub fn sel_memo_valid(&self, m: &SelMemo) -> bool {
        m.selected == self.selected
            && m.shapes_len == self.doc.shapes.len()
            && m.doc_rev == self.doc.rev()
            && m.multi == self.multi
            && m.pairs
                .iter()
                .all(|&(i, uid)| self.doc.shapes.get(i).is_some_and(|s| s.uid == uid))
    }

    /// Whether any object is selected (images aside), without listing
    /// them when it needn't.
    pub fn has_selected_objects(&self) -> bool {
        if let Some(m) = self.sel_memo.borrow().as_ref()
            && self.sel_memo_valid(m)
        {
            return !m.indices.is_empty();
        }
        if self.sel_index().is_some() {
            return true;
        }
        if self.multi.is_empty() {
            return false;
        }
        !self.sel_indices().is_empty()
    }

    /// Every selected object (primary first, then the rest), as indices.
    pub fn sel_indices(&self) -> Vec<usize> {
        if let Some(m) = self.sel_memo.borrow().as_ref()
            && self.sel_memo_valid(m)
        {
            return m.indices.clone();
        }
        let mut out: Vec<usize> = self.sel_index().into_iter().collect();
        if !self.multi.is_empty() {
            // One pass over the objects (a Select All of a traced design is
            // hundreds of them), not one per selected object.
            let at: std::collections::HashMap<usize, usize> = self
                .doc
                .shapes
                .iter()
                .enumerate()
                .map(|(i, s)| (s.uid, i))
                .collect();
            let mut seen: std::collections::HashSet<usize> = out.iter().copied().collect();
            for uid in &self.multi {
                if let Some(&i) = at.get(uid)
                    && seen.insert(i)
                {
                    out.push(i);
                }
            }
        }
        self.doc.expand_traces(&mut out);
        let pairs: Vec<(usize, usize)> =
            out.iter().map(|&i| (i, self.doc.shapes[i].uid)).collect();
        *self.sel_memo.borrow_mut() = Some(SelMemo {
            selected: self.selected,
            multi: self.multi.clone(),
            shapes_len: self.doc.shapes.len(),
            doc_rev: self.doc.rev(),
            pairs,
            indices: out.clone(),
            bounds: None,
        });
        out
    }

    /// Objects in group `g`, in sewing order.
    pub fn group_members(&self, g: &str) -> Vec<usize> {
        (0..self.doc.shapes.len())
            .filter(|&i| self.doc.shapes[i].groups.iter().any(|x| x == g))
            .collect()
    }

    /// The objects of group `g` sewn one after another with object `i`
    /// among them: all of the group, unless other objects are sewn between
    /// its own. Then it's listed in Layers as a group for each such run,
    /// and a run is what a click selects, as it's what the list shows: a
    /// background sewn first doesn't take with it waves sewn last, for
    /// having been added to the design together.
    pub fn group_run(&self, g: &str, i: usize) -> Vec<usize> {
        let shapes = &self.doc.shapes;
        let within = |j: usize| shapes[j].groups.iter().any(|x| x == g);
        if i >= shapes.len() || !within(i) {
            return Vec::new();
        }
        let (mut lo, mut hi) = (i, i);
        while lo > 0 && within(lo - 1) {
            lo -= 1;
        }
        while hi + 1 < shapes.len() && within(hi + 1) {
            hi += 1;
        }
        (lo..=hi).collect()
    }

    /// The entered group, if any.
    pub fn scope(&self) -> Option<&str> {
        self.isolated.last().map(String::as_str)
    }

    /// Whether object `i` is inside the entered group (always, if none).
    pub fn in_scope(&self, i: usize) -> bool {
        match self.scope() {
            None => i < self.doc.shapes.len(),
            Some(g) => self
                .doc
                .shapes
                .get(i)
                .is_some_and(|s| s.groups.iter().any(|x| x == g)),
        }
    }

    /// The names of the selected objects (the first few dozen), as an
    /// agent is told them.
    pub fn selected_names(&self) -> Vec<String> {
        self.sel_indices()
            .iter()
            .filter_map(|&i| self.names.get(i).cloned())
            .take(40)
            .collect()
    }

    /// The group object `i` shows in, in Layers: the innermost it's in that
    /// isn't a group of one (which is listed as its object).
    pub fn shown_group(&self, i: usize) -> Option<String> {
        self.doc
            .shapes
            .get(i)?
            .groups
            .iter()
            .rev()
            .find(|g| !one_thing(&self.doc.shapes, &self.group_members(g)))
            .cloned()
    }

    /// Readable name for a group id.
    pub fn group_label(&self, g: &str) -> String {
        if let Some(name) = self.doc.group_name(g) {
            return name.to_string();
        }
        let words = crate::svg::name_words(g);
        if words.is_empty() {
            "Group".into()
        } else {
            words.join(" ")
        }
    }

    /// The group a click on object `i` selects: its outermost group inside
    /// the entered group (or at the top level). None: the object stands alone.
    pub fn click_group(&self, i: usize) -> Option<String> {
        let groups = &self.doc.shapes.get(i)?.groups;
        let start = match self.scope() {
            None => 0,
            Some(g) => groups.iter().position(|x| x == g)? + 1,
        };
        // A group of one (Illustrator often wraps each object, and names it
        // with stitch settings) is just the object.
        groups[start..]
            .iter()
            .find(|g| !one_thing(&self.doc.shapes, &self.group_members(g)))
            .cloned()
    }

    /// [`Editor::click_group`] for each of `idx`, the groups looked through
    /// once for them all (a Select All is hundreds of objects, asked about
    /// whenever the menus are brought up to date).
    pub fn click_groups(&self, idx: &[usize]) -> Vec<Option<String>> {
        let shapes = &self.doc.shapes;
        // Each group: its first member's id, how many members, and whether
        // they're one thing (see `one_thing`).
        let mut seen: std::collections::HashMap<&str, (&str, usize, bool)> = Default::default();
        for s in shapes {
            for g in &s.groups {
                let e = seen.entry(g.as_str()).or_insert((s.id.as_str(), 0, true));
                e.1 += 1;
                if e.1 > 1 && (e.0.is_empty() || e.0 != s.id) {
                    e.2 = false;
                }
            }
        }
        let scope = self.scope();
        idx.iter()
            .map(|&i| {
                let groups = &shapes.get(i)?.groups;
                let start = match scope {
                    None => 0,
                    Some(g) => groups.iter().position(|x| x == g)? + 1,
                };
                groups[start..]
                    .iter()
                    .find(|g| seen.get(g.as_str()).is_some_and(|e| !e.2))
                    .cloned()
            })
            .collect()
    }

    /// Select object `i` the way a click does: its whole group (the run of
    /// it that `i` is sewn in: see `group_run`), unless `direct`
    /// (⌘-click). `add` (Shift) adds to or removes from the selection.
    /// Clicking outside the entered group leaves it: true if it did.
    pub fn click_select(&mut self, i: usize, add: bool, direct: bool) -> bool {
        if !self.free(i) {
            return false;
        }
        let left = !self.in_scope(i) && self.exit_isolation();
        let pick = if !direct
            && let Some(g) = self.click_group(i)
            && !self.doc.traces.contains(&g)
        {
            let mut run = self.group_run(&g, i);
            run.retain(|&j| self.free(j));
            run
        } else if let Some(id) = self.doc.trace_id(i) {
            self.doc.trace_members(id)
        } else {
            vec![i]
        };
        if !add {
            self.set_selection(&pick);
            return left;
        }
        let mut sel = self.sel_indices();
        let selected: std::collections::HashSet<_> = sel.iter().copied().collect();
        if pick.iter().all(|j| selected.contains(j)) {
            let remove: std::collections::HashSet<_> = pick.into_iter().collect();
            sel.retain(|j| !remove.contains(j));
        } else {
            sel.extend(pick.into_iter().filter(|j| !selected.contains(j)));
        }
        let images = std::mem::take(&mut self.images);
        self.set_selection(&sel);
        self.images = images;
        left
    }

    /// Go one level into object `i`'s group (leaving the entered ones
    /// first, if it's outside them): the group entered, if it has one.
    /// (Selecting the piece clicked is the caller's: see `click_select`.)
    pub fn enter_group(&mut self, i: usize) -> Option<String> {
        if !self.in_scope(i) {
            self.exit_isolation();
        }
        let g = self.click_group(i)?;
        if self.doc.traces.contains(&g) { return None; }
        self.isolated.push(g.clone());
        Some(g)
    }

    /// Leave the innermost entered group, selecting it: the group left.
    pub fn exit_group(&mut self) -> Option<String> {
        let g = self.isolated.pop()?;
        let mut members = self.group_members(&g);
        members.retain(|&i| self.free(i));
        self.set_selection(&members);
        Some(g)
    }

    /// Leave every entered group: true if any was.
    pub fn exit_isolation(&mut self) -> bool {
        let any = !self.isolated.is_empty();
        self.isolated.clear();
        any
    }

    /// Drop entered groups that no longer exist (deleted, undone) and leave
    /// isolation when the selection moved outside it (e.g. from the Objects
    /// panel): true if it was left altogether.
    pub fn tidy_isolation(&mut self) -> bool {
        if self.isolated.is_empty() {
            return false;
        }
        if let Some(k) = self
            .isolated
            .iter()
            .position(|g| !self.doc.shapes.iter().any(|s| s.groups.contains(g)))
        {
            self.isolated.truncate(k);
        }
        if self.sel_indices().iter().any(|&i| !self.in_scope(i)) {
            return self.exit_isolation();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use crate::document::Document;
    use crate::editor::Editor;

    /// Two squares in a group "pair", and a circle on its own.
    fn editor() -> Editor {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="30mm" viewBox="0 0 60 30">
            <g id="pair"><rect id="a" x="2" y="2" width="10" height="10" fill="#c03030"/><rect id="b" x="16" y="2" width="10" height="10" fill="#3030c0"/></g>
            <circle id="c" cx="45" cy="15" r="8" fill="#30c030"/></svg>"##;
        Editor::new(Document::from_svg(svg, "t", None).unwrap())
    }

    fn named(e: &Editor, id: &str) -> usize {
        e.doc.shapes.iter().position(|s| s.id == id).unwrap()
    }

    #[test]
    fn a_selection_follows_its_objects_by_uid() {
        let mut e = editor();
        let (a, c) = (named(&e, "a"), named(&e, "c"));
        e.set_selection(&[c, a]);
        assert_eq!(e.sel_indices(), [c, a]);
        assert_eq!(e.sel_index(), Some(c));
        // Reordered: the same objects are selected where they are now.
        e.doc.shapes.reverse();
        let (a, c) = (named(&e, "a"), named(&e, "c"));
        assert_eq!(e.sel_indices(), [c, a]);
        e.toggle_selected(a);
        assert_eq!(e.sel_indices(), [c]);
    }

    #[test]
    fn shift_box_keeps_the_primary_without_duplicates_or_hidden_objects() {
        use crate::editor::{input::CanvasInput, overlay::Overlay, workspace::Workspace};
        use crate::geom::P;
        let mut e = editor();
        let (a, b, c) = (named(&e, "a"), named(&e, "b"), named(&e, "c"));
        e.doc.shapes[b].params.hide = Some(true);
        e.set_selection(&[c]);
        let mut ws = Workspace::default();
        let rect = epaint::emath::Rect::EVERYTHING;
        let mut input = CanvasInput::idle(rect);
        input.drag_stopped = true;
        for (shift, want) in [(true, [c, a]), (false, [a, c])] {
            ws.marquee = Some((P::new(500.0, 500.0), P::new(-500.0, -500.0)));
            ws.canvas_tools(
                &mut e,
                &input,
                &mut Overlay::default(),
                rect,
                1.0,
                shift,
                false,
                false,
            );
            assert_eq!(e.sel_indices(), want);
            assert_eq!(e.multi.len(), 1);
        }
    }

    #[test]
    fn group_click_and_exit_leave_protected_members_alone() {
        for hidden in [false, true] {
            let mut e = editor();
            let (a, b, c) = (named(&e, "a"), named(&e, "b"), named(&e, "c"));
            e.doc.shapes[a].params.hide = Some(hidden);
            e.doc.shapes[a].params.lock = Some(!hidden);
            e.set_selection(&[c]);
            e.click_select(b, true, false);
            assert_eq!(e.sel_indices(), [c, b]);
            e.click_select(b, true, false);
            assert_eq!(e.sel_indices(), [c]);
            e.enter_group(b);
            e.exit_group();
            assert_eq!(e.sel_indices(), [b]);
            crate::editor::workspace::Workspace::default().delete_selection(&mut e);
            assert_eq!(e.doc.shapes.len(), 2);
            assert!(e.doc.shapes.iter().any(|s| s.id == "a"));
        }
    }

    #[test]
    fn a_click_takes_the_group_and_entering_it_takes_one_piece() {
        let mut e = editor();
        let (a, b) = (named(&e, "a"), named(&e, "b"));
        assert!(!e.click_select(a, false, false));
        assert_eq!(e.sel_indices(), [a, b]);
        assert_eq!(e.enter_group(a).as_deref(), Some("pair"));
        assert!(!e.click_select(a, false, false));
        assert_eq!(e.sel_indices(), [a]);
        // A click outside the group leaves it.
        let c = named(&e, "c");
        assert!(e.click_select(c, false, false));
        assert_eq!(e.scope(), None);
        assert_eq!(e.exit_group(), None);
    }
}
