//! Where an issue is, on the canvas. Pointing at an issue in the list
//! lights up the stitches it's about (the stitch too short, the piece
//! between cuts, the needle points piled up, the squares of thick thread)
//! or, for one about a whole object, boxes the object. Clicking it brings
//! the worst place into view with the rest of the canvas dimmed and what's
//! wrong there said beside it; clicking again goes on to the next place.
//! It stays until the design or the selection changes, or Esc.
//!
//! That's a mode for going through a design's issues one at a time: the
//! arrows beside the place go on to the next place, then the next issue
//! (and back), each brought into view with the rest faded; and after a
//! fix it goes on with what's left.
//!
//! And from there it's put right: beside the place (and on the issue's
//! row) are its fixes; where the stitches themselves are wrong it's shown in the object's
//! stitches with the needle points at fault picked, to move or take out by
//! hand; and Ask, the agent asked about this one issue.

use crate::app::Studio;
use crate::canvas::StitchView;
use eframe::egui::{self, Color32, Painter, Rect, Stroke};
use zigzag::checks::{Fix, Issue, Level, Place, fix_for};
use zigzag::params::Kind;
use zigzag::editor::objects::shape_bounds;
use zigzag::geom::{Bounds, P};

/// The least the view is brought to when it shows a place, mm across: a
/// short piece or a needle-hole pile-up is a millimetre or less, and is
/// seen with the stitching round it, to tell where it is.
const LEAST_VIEW_MM: f64 = 10.0;
/// Room round a place in the view, as a share of its size.
const ROOM: f64 = 1.8;

/// An issue's places, found for the plan they were found in.
#[derive(Clone, Debug)]
pub struct Found {
    issue: Issue,
    replans: u64,
    /// (Shared: it's handed about each frame, and can be thousands.)
    places: std::sync::Arc<Vec<Place>>,
}

/// An issue that was clicked: shown while the document and the selection
/// are as they were then.
#[derive(Clone, Debug)]
pub struct Shown {
    found: Found,
    /// The place in view (clicked again: the next).
    pub index: usize,
    rev: u64,
    selection: Vec<usize>,
    /// Shown in its object's stitches, opened to edit (what's wrong is in
    /// the stitches themselves, and that's where it's put right).
    editing: bool,
}

/// What can be done about an issue, from its row or beside its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueAct {
    /// Shown on the canvas: its place lit, the rest faded.
    View,
    /// One of its fixes, alone.
    Fix(Fix),
    /// The agent asked about it.
    Ask,
    /// The next place it's found, or the next issue.
    Next,
    /// The one before.
    Prev,
    /// Put away.
    Close,
}

/// A fix, in a word or two, for its button.
pub(crate) fn fix_label(fix: Fix) -> String {
    use zigzag::i18n::tr;
    match fix {
        Fix::Kind(Kind::Run) => tr("Use Run").into(),
        Fix::Kind(Kind::Satin) => tr("Use Satin").into(),
        Fix::Kind(Kind::Fill) => tr("Use Fill").into(),
        Fix::Kind(_) => tr("Fix").into(),
        Fix::AutoSplit => tr("Split Stitches").into(),
        Fix::MinStitch => tr("Join Tiny Stitches").into(),
        Fix::ShortStitches => tr("Short Stitches").into(),
        Fix::RemoveOverlaps => tr("Remove Overlaps").into(),
        Fix::TrimBefore => tr("Cut Thread").into(),
        Fix::Center => tr("Center").into(),
        Fix::Turn => tr("Turn").into(),
        Fix::BiggerHoop => tr("Bigger Hoop").into(),
        Fix::FillHoles => tr("Fill Holes").into(),
        Fix::Scale(pct) => zigzag::tr!("{n}% Bigger", n = pct.saturating_sub(100)),
        Fix::Widen(_) => tr("Widen").into(),
        Fix::Remove => tr("Remove").into(),
        Fix::Connect => tr("Connect").into(),
        Fix::RemovePieces => tr("Remove Pieces").into(),
        Fix::ShrinkToFit => tr("Shrink to Fit").into(),
    }
}

/// A pill button: `text` in `fg` on `fill`, its capital letters' height
/// centered in it (a font's line has more room over its letters than
/// under, so centered as a line the words sit low). Padded by the Ui's
/// `button_padding`; greyed and not to be clicked when `on` is false.
pub(crate) fn pill(ui: &mut egui::Ui, text: &str, size: f32, fg: Color32, fill: Color32, on: bool) -> egui::Response {
    let font = egui::FontId::proportional(size);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font.clone(), fg);
    let pad = ui.spacing().button_padding;
    let mut want = galley.size() + 2.0 * pad;
    want.y = want.y.max(ui.spacing().interact_size.y);
    let sense = if on { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, r) = ui.allocate_exact_size(want, sense);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, text));
    if ui.is_rect_visible(rect) {
        let fill = match () {
            _ if !on => fill.gamma_multiply(0.5),
            _ if r.is_pointer_button_down_on() => fill.gamma_multiply(0.8),
            _ if r.hovered() => fill.gamma_multiply(0.9),
            _ => fill,
        };
        ui.painter().rect_filled(rect, rect.height() / 2.0, fill);
        // (How far the capitals' middle is from the line's.)
        let caps = ui.painter().layout_no_wrap("H".into(), font, fg);
        let up = caps.mesh_bounds.center().y - caps.rect.center().y;
        let at = rect.center() - galley.size() / 2.0 - egui::vec2(0.0, up);
        let ppp = ui.ctx().pixels_per_point();
        let at = egui::pos2(at.x, (at.y * ppp).round() / ppp);
        ui.painter().galley(at, galley, if on { fg } else { fg.gamma_multiply(0.6) });
    }
    r
}

/// What Auto-Fix All came to.
pub(crate) struct AutoFixed {
    /// The design with its fixes made.
    doc: zigzag::document::Document,
    made: usize,
    /// How many issues are left.
    left: usize,
    /// Fixes tried that changed nothing (not to be offered again).
    tried: Vec<Tried>,
    /// What the one fix said of itself (`FixJob::One`).
    said: String,
}

/// What's worked out off the window's thread.
#[derive(Clone)]
enum FixJob {
    /// Auto-Fix All: each issue's first fix.
    All,
    /// What needs no judgement; the agent is asked about the rest after.
    Sure,
    /// One issue's fix, chosen by the person: where the issue was in the
    /// list, while issues are being gone through.
    One(Issue, Fix, Option<usize>),
}

/// An issue to show once the design is planned with a fix just made:
/// the one that follows it, while issues are being gone through.
pub(crate) struct ShowNext {
    tab: u32,
    at: usize,
}

/// A fix tried on an issue that changed nothing: which design's (its tab),
/// the issue by its object and what it says, and the fix.
#[derive(Clone)]
pub(crate) struct Tried {
    pub(crate) tab: u32,
    /// The object's `uid` (its place in the list changes as others go).
    shape: Option<usize>,
    message: String,
    fix: Fix,
}

impl Tried {
    fn new(tab: u32, issue: &Issue, fix: Fix, shapes: &[zigzag::svg::Shape]) -> Tried {
        Tried { tab, shape: uid_of(issue, shapes), message: issue.message.clone(), fix }
    }
}

fn uid_of(issue: &Issue, shapes: &[zigzag::svg::Shape]) -> Option<usize> {
    issue.shape.and_then(|i| shapes.get(i)).map(|s| s.uid)
}

/// Whether `fix` was tried on `issue` in the design of `tab`.
fn was_tried(tried: &[Tried], tab: u32, issue: &Issue, fix: Fix, shapes: &[zigzag::svg::Shape]) -> bool {
    tried.iter().any(|t| {
        t.tab == tab && t.fix == fix && t.message == issue.message && t.shape == uid_of(issue, shapes)
    })
}

/// The fix shown in blue, and the one Auto-Fix All makes: only the fix
/// with no judgement in it ([`fix_for`]), while it's still offered
/// (`fixes`, less those tried). Never a choice in its place: a resize,
/// removing the object or its pieces, or the document's Connect stay a
/// person's to pick, and a fix that changed nothing doesn't turn into
/// the next one down.
pub(crate) fn automatic_fix(issue: &Issue, fixes: &[(Fix, String)]) -> Option<Fix> {
    let fix = fix_for(issue)?;
    (fixes.first()?.0 == fix).then_some(fix)
}

/// Auto-Fix All under way: see [`Studio::auto_fix_issues`].
pub(crate) struct AutoFixing {
    /// Whose design it is (its tab).
    tab: u32,
    /// The design as it was when it began: changed since, the fixes
    /// aren't made.
    before: zigzag::document::Document,
    job: FixJob,
    rx: std::sync::mpsc::Receiver<AutoFixed>,
}

/// Auto-Fix All, worked out on a design of its own (off the window's
/// thread): each issue's first fix made, planned again after each.
fn auto_fix_run(
    doc: zigzag::document::Document,
    limits: zigzag::limits::Limits,
    machines: zigzag::editor::machines::Machines,
    tab: u32,
    mut tried: Vec<Tried>,
    job: FixJob,
) -> AutoFixed {
    let mut ed = zigzag::editor::Editor::new(doc);
    ed.limits = limits;
    // (With the person's own machines: a bigger hoop is one of theirs.)
    let mut ws = zigzag::editor::workspace::Workspace::default();
    ws.machines = machines;
    ws.plan_now(&mut ed);
    // (Only what needs no judgement, as Fix Issues makes it for an agent.)
    match job {
        FixJob::Sure => {
            let made = ws.fix_issues(&mut ed).made.len();
            return AutoFixed { left: ed.issues.len(), doc: ed.doc, made, tried, said: String::new() };
        }
        FixJob::One(issue, fix, _) => {
            let t = Tried::new(tab, &issue, fix, &ed.doc.shapes);
            let made = ws.fix_issue_by_person(&mut ed, &issue, fix).made.len();
            if made == 0 {
                tried.push(t);
            }
            return AutoFixed { left: ed.issues.len(), doc: ed.doc, made, tried, said: ws.status.to_string() };
        }
        FixJob::All => {}
    }
    let mut made = 0;
    // (Each fix made once an object, or once the design: an issue that
    // comes back with other numbers is the same issue, and the same fix
    // again would only go on. A lip's highlight grown, then 25% bigger,
    // round after round, spread its pieces far out of the lip.)
    let mut done: Vec<(Option<usize>, Fix)> = Vec::new();
    // (No more fixes than could ever be wanted.)
    for _ in 0..200 {
        let next = ed.issues.iter().find_map(|i| {
            let uid = uid_of(i, &ed.doc.shapes);
            let mut fixes = ws.fix_options(&ed, i);
            fixes.retain(|f| !was_tried(&tried, tab, i, f.0, &ed.doc.shapes));
            automatic_fix(i, &fixes)
                .filter(|f| !done.contains(&(uid, *f)))
                .map(|f| (i.clone(), f))
        });
        let Some((issue, fix)) = next else {
            break;
        };
        let t = Tried::new(tab, &issue, fix, &ed.doc.shapes);
        done.push((t.shape, fix));
        if ws.fix_issue_with(&mut ed, &issue, fix).made.is_empty() {
            tried.push(t);
        } else {
            made += 1;
        }
    }
    ws.plan_now(&mut ed);
    AutoFixed { left: ed.issues.len(), doc: ed.doc, made, tried, said: String::new() }
}

fn same(a: &Issue, b: &Issue) -> bool {
    a.shape == b.shape && a.message == b.message
}

impl Studio {
    /// `issue`'s places in the current plan (found once for it).
    fn places_of(&mut self, issue: &Issue) -> Found {
        let replans = self.ed.replans;
        if let Some(f) = &self.dock_ui.issue_found
            && f.replans == replans
            && same(&f.issue, issue)
        {
            return f.clone();
        }
        let opt = self.ed.plan_options();
        let places = zigzag::checks::places(&self.ed.doc.shapes, &self.ed.design, &opt, self.ed.doc.settings.cloth, issue);
        let f = Found {
            issue: issue.clone(),
            replans,
            places: std::sync::Arc::new(places),
        };
        self.dock_ui.issue_found = Some(f.clone());
        f
    }

    /// The issue's object's box (units), when it has one.
    fn issue_object_bounds(&self, issue: &Issue) -> Option<Bounds> {
        let b = shape_bounds(self.ed.doc.shapes.get(issue.shape?)?);
        (!b.is_empty()).then_some(b)
    }

    /// An issue clicked in the list: select its object and bring its worst
    /// place into view (clicked again, the next place), or with no places,
    /// its object.
    pub(crate) fn show_issue(&mut self, issue: &Issue) {
        let found = self.places_of(issue);
        let index = match &self.dock_ui.issue_shown {
            Some(s) if same(&s.found.issue, issue) && !found.places.is_empty() => (s.index + 1) % found.places.len(),
            _ => 0,
        };
        self.show_issue_at(issue, index);
    }

    /// From the issue shown, on to its next place, or past its last to the
    /// next issue's first (`back`: the one before, from an issue's first
    /// place to the last of the issue before); round and round the list.
    pub(crate) fn step_issue(&mut self, back: bool) {
        let Some(shown) = self.dock_ui.issue_shown.clone() else {
            return;
        };
        let issues = self.ed.issues.clone();
        let Some(k) = issues.iter().position(|i| same(i, &shown.found.issue)) else {
            return;
        };
        let n = shown.found.places.len();
        if !back && shown.index + 1 < n {
            self.show_issue_at(&issues[k], shown.index + 1);
        } else if back && shown.index > 0 {
            self.show_issue_at(&issues[k], shown.index - 1);
        } else if !back {
            self.show_issue_at(&issues[(k + 1) % issues.len()], 0);
        } else {
            let to = &issues[(k + issues.len() - 1) % issues.len()];
            let last = self.places_of(to).places.len().saturating_sub(1);
            self.show_issue_at(to, last);
        }
    }

    /// `issue` shown at its place `index`.
    fn show_issue_at(&mut self, issue: &Issue, index: usize) {
        let found = self.places_of(issue);
        // The view it's best put right in: its object's stitches, opened
        // to edit with the needle points at fault picked, where it's the
        // stitches themselves that are wrong; or else the design as it is.
        let points = found.places.get(index).map(|p| p.points.clone()).filter(|p| !p.is_empty());
        let by_hand = points.filter(|_| self.issue_by_hand(issue)).zip(issue.shape);
        if by_hand.is_none() && self.ws.view_tools.stitch_edit.is_some() {
            self.leave_stitch_edit();
        }
        match (&by_hand, issue.shape) {
            (Some((points, i)), _) => {
                self.edit_stitches_at(*i, points);
            }
            (None, Some(i)) => self.set_selection(&[i]),
            _ => {}
        }
        // (Stitches are what's wrong: the Shapes view doesn't show them.)
        if self.ws.view_tools.stitch_view == StitchView::Shapes {
            self.set_stitch_view(StitchView::Lines);
        }
        let place = found.places.get(index).map(|p| p.bounds()).filter(|b| !b.is_empty());
        let fallback = issue.at.map(|p| Bounds { min: p, max: p });
        let canvas = self.ws.canvas_rect;
        if canvas.is_positive() {
            // (Where it's brought to is where the view stays: a fit still
            // to come, of a design just opened, doesn't undo it.)
            self.fit_pending = false;
            match place.or(fallback) {
                Some(b) => self.ws.view.fit(
                    canvas,
                    b.center(),
                    (b.width() / 10.0 * ROOM).max(LEAST_VIEW_MM),
                    (b.height() / 10.0 * ROOM).max(LEAST_VIEW_MM),
                ),
                None => {
                    if let Some(b) = self.issue_object_bounds(issue) {
                        let view = &mut self.ws.view;
                        let r = Rect::from_two_pos(view.to_screen(canvas, b.min), view.to_screen(canvas, b.max));
                        // (In sight, and big enough to make out: left be.)
                        let seen = canvas.contains_rect(r);
                        let big = r.width().max(r.height()) >= canvas.width().min(canvas.height()) * 0.15;
                        if !(seen && big) {
                            view.fit(
                                canvas,
                                b.center(),
                                (b.width() / 10.0).max(10.0),
                                (b.height() / 10.0).max(10.0),
                            );
                        }
                    }
                }
            }
        }
        self.dock_ui.issue_shown = Some(Shown {
            found,
            index,
            rev: self.ed.doc.rev(),
            selection: self.sel_indices(),
            editing: by_hand.is_some() && self.ws.view_tools.stitch_edit.is_some(),
        });
    }

    /// Out of Edit Stitches (what was edited is kept).
    fn leave_stitch_edit(&mut self) {
        self.before_tools();
        self.ws.exit_stitch_edit();
        self.after_ws();
    }

    /// The fixes `issue` is offered: those that would do something, less
    /// any tried on it that changed nothing.
    pub(crate) fn issue_fixes(&self, issue: &Issue) -> Vec<(Fix, String)> {
        // (Asked for each row, each frame: worked out once for a plan,
        // an issue list and what's been tried.)
        let key = (self.ed.replans, self.ed.doc.rev(), self.ed.issues.len(), self.dock_ui.fix_tried.len(), self.session.rec);
        let mut cache = self.dock_ui.fix_cache.borrow_mut();
        if cache.0 != key {
            *cache = (key, Default::default());
        }
        if let Some(fixes) = cache.1.get(&(issue.shape, issue.message.clone())) {
            return fixes.clone();
        }
        let fixes = self.issue_fixes_now(issue);
        cache.1.insert((issue.shape, issue.message.clone()), fixes.clone());
        fixes
    }

    fn issue_fixes_now(&self, issue: &Issue) -> Vec<(Fix, String)> {
        let mut fixes = self.ws.fix_options(&self.ed, issue);
        if !self.dock_ui.fix_tried.is_empty() {
            let tab = self.session.rec;
            fixes.retain(|f| !was_tried(&self.dock_ui.fix_tried, tab, issue, f.0, &self.ed.doc.shapes));
        }
        fixes
    }

    /// Whether any listed issue can be fixed automatically.
    pub(crate) fn can_auto_fix(&self) -> bool {
        self.dock_ui.auto_fixing.is_none() && self.ed.issues.iter().any(|i| automatic_fix(i, &self.issue_fixes(i)).is_some())
    }

    /// Auto-Fix All: every issue given its first fix (the one its row has
    /// in blue), one after another as the list changes, till none has one
    /// left that helps. Each fix plans the design again, so it's worked
    /// out on a thread of its own, on a copy of the design, the window
    /// carrying on meanwhile; [`Studio::auto_fix_done`] takes what comes
    /// of it, as one undo step.
    pub(crate) fn auto_fix_issues(&mut self) {
        self.fix_off_thread(FixJob::All);
    }

    /// What Fix Issues fixes by itself, worked out the same way, and the
    /// agent asked about what's left once it's made: for a design slow to
    /// plan, which would hold the window up.
    pub(crate) fn fix_then_ask(&mut self) {
        self.fix_off_thread(FixJob::Sure);
    }

    fn fix_off_thread(&mut self, job: FixJob) {
        if self.dock_ui.auto_fixing.is_some() {
            return;
        }
        if self.ws.view_tools.stitch_edit.is_some() {
            self.leave_stitch_edit();
        }
        // (One fix: its issue stays shown till it's made.)
        if !matches!(job, FixJob::One(..)) {
            self.dock_ui.issue_shown = None;
        }
        self.dock_ui.show_next = None;
        let tab = self.session.rec;
        let (doc, limits, machines) = (self.ed.doc.clone(), self.ed.limits, self.ws.machines.clone());
        let tried: Vec<Tried> = self.dock_ui.fix_tried.iter().filter(|t| t.tab == tab).cloned().collect();
        let before = doc.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let run = job.clone();
        std::thread::spawn(move || {
            let _ = tx.send(auto_fix_run(doc, limits, machines, tab, tried, run));
        });
        self.dock_ui.auto_fixing = Some(AutoFixing { tab, before, job, rx });
        self.ws.status = zigzag::i18n::tr("Fixing issues…").into();
    }

    /// Auto-Fix All, once it's worked out: the design as fixed takes the
    /// place of the one open (one undo step), unless that's been changed
    /// meanwhile: its shapes, or anything set on them or on the design.
    /// With another tab in front it waits for its own. (Each frame.)
    pub(crate) fn auto_fix_done(&mut self, ctx: &egui::Context) {
        self.show_next_issue();
        let Some(job) = &self.dock_ui.auto_fixing else {
            return;
        };
        if job.tab != self.session.rec {
            // (Its tab closed: nothing to make them in.)
            let front = self.tabs.active;
            if !self.tabs.list.iter().enumerate().any(|(i, t)| i != front && t.rec == job.tab) {
                self.dock_ui.auto_fixing = None;
            }
            return;
        }
        let rx = &job.rx;
        let done = match rx.try_recv() {
            Ok(d) => d,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.dock_ui.auto_fixing = None;
                // (Not left saying "Fixing issues…".)
                self.ws.status = zigzag::i18n::tr("Nothing Fix Issues can fix by itself.").into();
                return;
            }
        };
        let Some(job) = self.dock_ui.auto_fixing.take() else {
            return;
        };
        let same_design = self.ed.doc.rev() == job.before.rev()
            && zigzag::editor::history::docs_snap_eq(&self.ed.doc, &job.before);
        if !same_design {
            self.ws.status =
                zigzag::i18n::tr("The design was changed while its issues were being fixed, so the fixes weren't made.").into();
            return;
        }
        let tab = job.tab;
        self.dock_ui.fix_tried.retain(|t| t.tab != tab);
        self.dock_ui.fix_tried.extend(done.tried);
        if done.made > 0 {
            self.set_selection(&[]);
            let doc = done.doc;
            if self.structural(move |d| {
                *d = doc;
                Ok(())
            })
            .is_err()
            {
                return;
            }
        }
        match job.job {
            FixJob::All => {}
            FixJob::Sure => {
                // (Asked once the design as fixed is planned.)
                self.ask_after_fixes();
                return;
            }
            FixJob::One(issue, _, at) => {
                self.ws.status = done.said.into();
                match at {
                    // (On with what's left, from where this one was, once
                    // the design is planned with the fix.)
                    Some(at) if done.made > 0 => self.dock_ui.show_next = Some(ShowNext { tab, at }),
                    // (Nothing made: the issue as it was, with its other
                    // fixes.)
                    Some(_) => {
                        self.dock_ui.issue_shown = None;
                        if let Some(i) = self.ed.issues.clone().iter().find(|i| same(i, &issue)) {
                            self.show_issue_at(i, 0);
                        }
                    }
                    None => {}
                }
                return;
            }
        }
        self.ws.status = match (done.made, done.left) {
            (0, _) => zigzag::i18n::tr("Nothing Fix Issues can fix by itself.").into(),
            (n, 0) => zigzag::trn!("Fixed {n} issue.", "Fixed {n} issues.", n = n),
            (n, left) => zigzag::trn!(
                "Fixed {n} issue; {left} left that need a closer look.",
                "Fixed {n} issues; {left} left that need a closer look.",
                n = n,
                left = left
            ),
        };
    }

    /// The issue to go on with after a fix made off the window's thread,
    /// shown once the design is planned with it. (Each frame.)
    fn show_next_issue(&mut self) {
        let Some(next) = &self.dock_ui.show_next else {
            return;
        };
        if next.tab != self.session.rec {
            self.dock_ui.show_next = None;
            return;
        }
        if self.ed.planner.pending || self.ed.dirty {
            return;
        }
        let at = next.at;
        self.dock_ui.show_next = None;
        let left = self.ed.issues.clone();
        if let Some(i) = left.get(at.min(left.len().saturating_sub(1))) {
            self.show_issue_at(i, 0);
        }
    }

    /// Whether `issue` can be put right by hand in its object's stitches.
    pub(crate) fn issue_by_hand(&self, issue: &Issue) -> bool {
        zigzag::checks::by_hand(issue)
            && issue.shape.is_some_and(|i| self.ed.doc.stitches_editable(i).is_ok())
    }

    /// Do `act` about `issue`.
    pub(crate) fn issue_act(&mut self, ctx: &egui::Context, issue: &Issue, act: IssueAct) {
        match act {
            IssueAct::Fix(fix) => {
                // (While issues are being gone through: on with what's
                // left, from where this one was.)
                let at = self
                    .dock_ui
                    .issue_shown
                    .as_ref()
                    .and_then(|_| self.ed.issues.iter().position(|i| same(i, issue)));
                if self.dock_ui.issue_shown.as_ref().is_some_and(|s| s.editing) {
                    self.leave_stitch_edit();
                }
                // (Each fix plans the design again, twice or more: one
                // slow to plan has it worked out off the window's thread.)
                if self.ed.planner.slow && !self.ed.planner.pending && !self.ed.dirty {
                    self.fix_off_thread(FixJob::One(issue.clone(), fix, at));
                    return;
                }
                let tried = Tried::new(self.session.rec, issue, fix, &self.ed.doc.shapes);
                let made = !self.fix_issue_now(issue, fix).made.is_empty();
                // (One that did nothing here isn't offered for it again.)
                if !made {
                    self.dock_ui.fix_tried.push(tried);
                }
                if let Some(k) = at {
                    self.dock_ui.issue_shown = None;
                    let left = self.ed.issues.clone();
                    // (A fix taken back planned the design again: the
                    // issue is shown anew, with its other fixes.)
                    let next = if made {
                        left.get(k.min(left.len().saturating_sub(1)))
                    } else {
                        left.iter().find(|i| same(i, issue))
                    };
                    if let Some(next) = next {
                        self.show_issue_at(next, 0);
                    }
                }
            }
            IssueAct::Ask => self.ask_agent_about_issue(ctx, issue),
            IssueAct::View => self.show_issue(issue),
            IssueAct::Next => self.step_issue(false),
            IssueAct::Prev => self.step_issue(true),
            IssueAct::Close => self.close_issue(),
        }
    }

    fn close_issue(&mut self) {
        if self.dock_ui.issue_shown.take().is_some_and(|s| s.editing) && self.ws.view_tools.stitch_edit.is_some() {
            self.leave_stitch_edit();
        }
    }

    pub(crate) fn ignore_issues(&mut self, issues: &[Issue]) {
        // (Not while Auto-Fix All works on the design as it was: which are
        // ignored is part of the design, and it would drop its fixes.)
        if self.dock_ui.auto_fixing.is_some() {
            return;
        }
        // Ignoring refilters the list without changing the plan.
        if self.ed.ignore_issues(issues, true)
            && let Some(shown) = &self.dock_ui.issue_shown
            && self.ed.ignored.iter().any(|i| same(i, &shown.found.issue))
        {
            self.close_issue();
        }
    }

    /// List `issues` again (see [`Self::ignore_issues`]).
    pub(crate) fn restore_issues(&mut self, issues: &[Issue]) {
        if self.dock_ui.auto_fixing.is_none() {
            self.ed.ignore_issues(issues, false);
        }
    }

    /// The issue pointed at in the list this frame, lit up; or else the one
    /// last clicked (while nothing's changed since), lit up over the rest
    /// of the canvas dimmed, with what's wrong at the place in view.
    pub(crate) fn draw_issue_spot(&mut self, ctx: &egui::Context, painter: &Painter, rect: Rect) {
        let hovered = self.dock_ui.issue_hovered.take();
        if let Some(s) = &self.dock_ui.issue_shown
            && (s.rev != self.ed.doc.rev()
                || s.selection != self.sel_indices()
                || s.found.replans != self.ed.replans
                || ctx.input(|i| i.key_pressed(egui::Key::Escape)))
        {
            self.dock_ui.issue_shown = None;
        }
        let p = crate::theme::pal(ctx);
        let color = |level: Level| match level {
            Level::Error => p.error,
            Level::Warning => p.warning,
            Level::Info => p.accent,
        };
        // (Pointed at, it's the one shown: lit up, the view as it is.)
        if let Some(issue) = hovered
            && !self.dock_ui.issue_shown.as_ref().is_some_and(|s| same(&s.found.issue, &issue))
        {
            let found = self.places_of(&issue);
            self.paint_issue(painter, rect, &found, None, color(issue.level));
            return;
        }
        let Some(shown) = self.dock_ui.issue_shown.clone() else {
            return;
        };
        // Everything else faded back, so what's wrong is all that stands out.
        let i = &shown.found.issue;
        // (Not over stitches being edited: they dim the rest themselves.)
        let editing = self.ws.view_tools.stitch_edit.is_some();
        if !editing && (!shown.found.places.is_empty() || i.at.is_some() || i.shape.is_some()) {
            painter.rect_filled(rect, 0.0, p.desk.gamma_multiply(0.8));
        }
        self.paint_issue(painter, rect, &shown.found, Some(shown.index), color(shown.found.issue.level));
        self.issue_bar(ctx, rect, &shown);
    }

    /// How many places each listed issue has in this plan (one, for an
    /// issue with none of its own), counted once for it: the steps of
    /// going through them. Counting looks the whole design over for each
    /// issue, so it's done off the window's thread: `None` till it's in.
    fn issue_steps(&mut self) -> Option<Vec<usize>> {
        let now = (self.ed.replans, self.ed.issues.len());
        if let Some((r, n, steps)) = &self.dock_ui.issue_steps
            && (*r, *n) == now
        {
            return Some(steps.clone());
        }
        if let Some((r, n, rx)) = &self.dock_ui.issue_steps_job
            && (*r, *n) == now
        {
            return match rx.try_recv() {
                Ok(steps) => {
                    self.dock_ui.issue_steps_job = None;
                    self.dock_ui.issue_steps = Some((now.0, now.1, steps.clone()));
                    Some(steps)
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                // (It came to nothing: each counted as one place.)
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.dock_ui.issue_steps_job = None;
                    let steps = vec![1; now.1];
                    self.dock_ui.issue_steps = Some((now.0, now.1, steps.clone()));
                    Some(steps)
                }
            };
        }
        let opt = self.ed.plan_options();
        let (shapes, design, issues, cloth) =
            (self.ed.doc.shapes.clone(), self.ed.design.clone(), self.ed.issues.clone(), self.ed.doc.settings.cloth);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let steps: Vec<usize> =
                issues.iter().map(|i| zigzag::checks::places(&shapes, &design, &opt, cloth, i).len().max(1)).collect();
            let _ = tx.send(steps);
        });
        // (One for a plan since replaced is dropped with its receiver.)
        self.dock_ui.issue_steps_job = Some((now.0, now.1, rx));
        None
    }

    /// The bar of going through the issues, at the foot of the canvas
    /// (where it stays, whichever place is in view): back and on, which
    /// one this is of how many, whose and what's wrong there, and what
    /// can be done.
    fn issue_bar(&mut self, ctx: &egui::Context, rect: Rect, shown: &Shown) {
        let issue = &shown.found.issue;
        let places = &shown.found.places;
        let place = places.get(shown.index);
        // (Which one this is of how many, once they're counted.)
        let steps = self.issue_steps();
        if steps.is_none() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let steps = steps.unwrap_or_default();
        let k = self.ed.issues.iter().position(|i| same(i, issue)).filter(|k| *k <= steps.len());
        let total: usize = steps.iter().sum();
        let step = k.map(|k| steps[..k].iter().sum::<usize>() + shown.index + 1);
        let whose = match issue.shape {
            Some(i) => self.ed.names.get(i).cloned().unwrap_or_default(),
            None => zigzag::i18n::tr("Design").to_string(),
        };
        let what = match place {
            Some(pl) if !pl.label.is_empty() => zigzag::checks::display_message(&pl.label).into_owned(),
            _ => zigzag::checks::brief(&zigzag::checks::display_message(&issue.message)),
        };
        // (In its stitches: what to do with the points picked.)
        let what = if shown.editing {
            format!("{what} · {}", zigzag::i18n::tr("drag or delete the picked points"))
        } else {
            what
        };
        let label = match step {
            Some(n) if total > 1 => {
                format!("{} · {whose}: {what}", zigzag::tr!("{n} of {total}", n = n, total = total))
            }
            _ => format!("{whose}: {what}"),
        };
        let ignored = self.ed.ignored.iter().any(|i| same(i, issue));
        let fixes = if ignored { Vec::new() } else { self.issue_fixes(issue) };
        let ask = !ignored && fixes.is_empty() && self.can_ask_agent(ctx);
        let busy = self.agent.running() || self.dock_ui.auto_fixing.is_some();
        let agent = self.agent.kind.name();
        let p = crate::theme::pal(ctx);
        let mut act = None;
        egui::Area::new(egui::Id::unique("issue-bar"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(rect.center().x, rect.bottom() - 14.0))
            .constrain_to(rect.shrink(8.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_black_alpha(220))
                    .corner_radius(22.0)
                    .inner_margin(egui::Margin::symmetric(16, 9))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            ui.spacing_mut().button_padding = egui::vec2(12.0, 4.0);
                            // (Drawn here, not egui's button: its words sit a
                            // little low in a pill, the letters' own middle
                            // being above the line's; these are set a point up.)
                            let grey = Color32::from_white_alpha(40);
                            if !ignored && total > 1
                                && pill(ui, "‹", 12.0, Color32::WHITE, grey, true).on_hover_text(zigzag::i18n::tr("Previous")).clicked()
                            {
                                act = Some(IssueAct::Prev);
                            }
                            ui.label(egui::RichText::new(&label).size(12.5).color(Color32::WHITE));
                            // (Each way of fixing it, the usual one first.)
                            for (n, (fix, what)) in fixes.iter().enumerate() {
                                let fill = if n == 0 && automatic_fix(issue, &fixes).is_some() { p.accent } else { grey };
                                if pill(ui, &fix_label(*fix), 12.0, Color32::WHITE, fill, !busy).on_hover_text(what).clicked() {
                                    act = Some(IssueAct::Fix(*fix));
                                }
                            }
                            if ask
                                && ui
                                    .scope(|ui| pill(ui, &zigzag::tr!("Ask {agent}", agent = agent), 12.0, Color32::WHITE, grey, !busy))
                                    .inner
                                    .on_hover_text(zigzag::tr!("Ask {agent} to fix this in the design", agent = agent))
                                    .clicked()
                            {
                                act = Some(IssueAct::Ask);
                            }
                            if !ignored && total > 1
                                && pill(ui, "›", 12.0, Color32::WHITE, grey, true).on_hover_text(zigzag::i18n::tr("Next")).clicked()
                            {
                                act = Some(IssueAct::Next);
                            }
                            if ui
                                .add(egui::Button::new(egui::RichText::new("×").size(14.0).color(Color32::WHITE)).frame(false))
                                .on_hover_text(zigzag::i18n::tr("Close (Esc)"))
                                .clicked()
                            {
                                act = Some(IssueAct::Close);
                            }
                        });
                    });
            });
        if let Some(a) = act {
            self.issue_act(ctx, &issue.clone(), a);
        }
    }

    /// One issue's places on the canvas: each lit, the one in view (`at`)
    /// the most and said in words; with no places, its spot ringed or its
    /// object boxed.
    fn paint_issue(&self, painter: &Painter, rect: Rect, found: &Found, at: Option<usize>, color: Color32) {
        let view = self.ws.view;
        let s = |q: P| view.to_screen(rect, q);
        let halo = |w: f32| Stroke::new(w + 3.0, Color32::from_black_alpha(110));
        let places = &found.places;
        if places.is_empty() {
            if let Some(q) = found.issue.at {
                let r = (1.5 * view.scale).max(14.0);
                painter.circle_stroke(s(q), r, halo(2.0));
                painter.circle_stroke(s(q), r, Stroke::new(2.0, color));
            } else if let Some(b) = self.issue_object_bounds(&found.issue) {
                let r = Rect::from_two_pos(s(b.min), s(b.max)).expand(6.0);
                painter.rect_stroke(r, 4.0, halo(2.0), egui::StrokeKind::Middle);
                painter.rect_stroke(r, 4.0, Stroke::new(2.0, color), egui::StrokeKind::Middle);
            }
            return;
        }
        // (Only what's in the canvas: an issue can have thousands of places.)
        let seen = rect.expand(12.0);
        // (The others first, under the one in view.)
        let order = (0..places.len()).filter(|&n| Some(n) != at).chain(at);
        for n in order {
            let pl = &places[n];
            let main = at.is_none_or(|a| a == n);
            let (w, c) = if main { (3.5, color) } else { (2.0, color.gamma_multiply(0.6)) };
            for q in &pl.squares {
                let r = Rect::from_two_pos(s(q.min), s(q.max));
                // (A square smaller than a few points is drawn that big.)
                let r = Rect::from_center_size(r.center(), r.size().max(egui::vec2(6.0, 6.0)));
                if !seen.intersects(r) {
                    continue;
                }
                painter.rect_filled(r, 0.0, c.gamma_multiply(0.35));
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, c), egui::StrokeKind::Inside);
            }
            for line in &pl.lines {
                let mut b = Rect::NOTHING;
                line.iter().for_each(|&q| b.extend_with(s(q)));
                if !seen.intersects(b) {
                    continue;
                }
                let pts: Vec<_> = line.iter().map(|&q| s(q)).collect();
                painter.add(egui::Shape::line(pts.clone(), halo(w)));
                painter.add(egui::Shape::line(pts, Stroke::new(w, c)));
            }
            // (Needle points, when there's room to tell them apart.)
            if main && self.ws.view_tools.stitch_edit.is_none() {
                for q in pl.points.iter().map(|&q| s(q)).filter(|q| seen.contains(*q)) {
                    painter.circle(q, 3.5, Color32::WHITE, Stroke::new(2.0, color));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Vec2;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn harness() -> Harness<'static, Studio> {
        let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"));
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(Some(path), None));
        h.run_steps(3);
        h
    }

    fn issue(shape: Option<usize>, at: Option<P>) -> Issue {
        Issue {
            shape,
            level: Level::Warning,
            message: "Something about this object".into(),
            at,
        }
    }

    #[test]
    fn a_clicked_issue_brings_its_spot_into_view_and_shows_it_till_something_changes() {
        let mut h = harness();
        h.state_mut().fit_view();
        let s = h.state_mut();
        let b = shape_bounds(&s.ed.doc.shapes[0]);
        let spot = b.center();
        let wide = s.ws.view.scale;
        s.show_issue(&issue(Some(0), Some(spot)));
        // Near, the spot in the middle.
        assert!(s.ws.view.scale > wide, "zoomed in: {} from {wide}", s.ws.view.scale);
        assert!(s.ws.view.center.dist(spot) < 1e-6);
        assert_eq!(s.sel_indices(), vec![0]);
        assert!(s.dock_ui.issue_shown.is_some());
        h.run_steps(2);
        assert!(h.state().dock_ui.issue_shown.is_some(), "kept while nothing changes");
        // Another selection: it goes.
        h.state_mut().set_selection(&[]);
        h.run_steps(2);
        assert!(h.state().dock_ui.issue_shown.is_none());
    }

    #[test]
    fn an_issue_of_a_whole_object_frames_it_when_its_out_of_sight() {
        let mut h = harness();
        let s = h.state_mut();
        let b = shape_bounds(&s.ed.doc.shapes[0]);
        // Far off, zoomed in on nothing.
        s.ws.view.center = b.center() + P::new(5000.0, 5000.0);
        s.ws.view.scale = 40.0;
        s.show_issue(&issue(Some(0), None));
        let canvas = s.ws.canvas_rect;
        let r = Rect::from_two_pos(s.ws.view.to_screen(canvas, b.min), s.ws.view.to_screen(canvas, b.max));
        assert!(canvas.contains_rect(r), "{r:?} in {canvas:?}");
        // A whole-design issue with no spot moves nothing.
        let (c, k) = (s.ws.view.center, s.ws.view.scale);
        s.show_issue(&issue(None, None));
        assert_eq!((s.ws.view.center, s.ws.view.scale), (c, k));
    }

    #[test]
    fn each_click_goes_to_the_next_place_and_the_shapes_view_shows_stitches() {
        let mut h = harness();
        let s = h.state_mut();
        s.set_stitch_view(StitchView::Shapes);
        // Two places, found for this plan: the first in view, then the next.
        let i = issue(Some(0), Some(P::new(0.0, 0.0)));
        let place = |x: f64, label: &str| {
            let mut p = Place::default();
            p.lines = vec![vec![P::new(x, 0.0), P::new(x + 5.0, 0.0)]];
            p.label = label.into();
            p
        };
        s.dock_ui.issue_found = Some(Found {
            issue: i.clone(),
            replans: s.ed.replans,
            places: vec![place(0.0, "worst"), place(300.0, "next")].into(),
        });
        s.show_issue(&i);
        assert_eq!(s.ws.view_tools.stitch_view, StitchView::Lines);
        assert!(s.ws.view.center.dist(P::new(2.5, 0.0)) < 1e-6);
        s.show_issue(&i);
        assert_eq!(s.dock_ui.issue_shown.as_ref().unwrap().index, 1);
        assert!(s.ws.view.center.dist(P::new(302.5, 0.0)) < 1e-6);
        s.show_issue(&i);
        assert_eq!(s.dock_ui.issue_shown.as_ref().unwrap().index, 0, "round again");
        // Esc puts it away.
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(h.state().dock_ui.issue_shown.is_none());
    }

    #[test]
    fn one_issue_is_fixed_alone_as_one_undo_step() {
        let mut h = harness();
        // Moved off the hoop's middle: its sure fix is to center it.
        let all: Vec<usize> = (0..h.state().ed.doc.shapes.len()).collect();
        h.state_mut().run_tool("transform_objects", &serde_json::json!({ "objects": all, "move_by_mm": [60.0, 0.0] }));
        h.run_steps(3);
        h.state_mut().plan_now();
        let ctx = h.ctx.clone();
        let s = h.state_mut();
        let issue = s.ed.issues.iter().find(|i| s.ws.fix_of(&s.ed, i).is_some()).cloned().expect("an issue with a fix");
        let (undo, others) = (s.ed.undo.len(), s.ed.issues.len());
        let fix = s.ws.fix_options(&s.ed, &issue)[0].0;
        s.issue_act(&ctx, &issue, IssueAct::Fix(fix));
        let s = h.state_mut();
        s.plan_now();
        assert_eq!(s.ed.undo.len(), undo + 1);
        assert!(!s.ed.issues.iter().any(|i| same(i, &issue)), "fixed: {:?}", s.ed.issues);
        assert!(s.ed.issues.len() < others);
    }

    #[test]
    fn by_hand_goes_into_the_stitches_with_the_points_at_fault_picked() {
        let mut h = harness();
        let s = h.state_mut();
        s.plan_now();
        // (Two of its needle points on top, where it's edited.)
        s.set_selection(&[0]);
        let ctx = h.ctx.clone();
        let s = h.state_mut();
        s.ws.enter_stitch_edit(&mut s.ed);
        let path = s.ws.stitch_edit_path(&mut s.ed).flatten().expect("its stitches as a path");
        let a = &path[0].anchors;
        let picked = [a[a.len() / 2].p, a[a.len() / 2 + 1].p];
        s.ws.exit_stitch_edit();
        s.after_ws();
        let _ = ctx;
        assert!(s.edit_stitches_at(0, &picked));
        assert!(s.ws.view_tools.stitch_edit.is_some());
        assert_eq!(s.ws.path_edit.selected.len(), 2, "{:?}", s.ws.path_edit.selected);
    }

    #[test]
    fn an_issue_row_offers_its_fix() {
        let mut h = harness();
        let all: Vec<usize> = (0..h.state().ed.doc.shapes.len()).collect();
        h.state_mut().run_tool("transform_objects", &serde_json::json!({ "objects": all, "move_by_mm": [60.0, 0.0] }));
        h.run_steps(3);
        h.state_mut().run_action(crate::commands::Action::ShowIssues);
        h.run_steps(3);
        assert!(h.query_by_label("Center").is_some(), "the row's own fix, by name");
    }

    #[test]
    fn the_arrows_go_through_every_issue_and_a_fix_goes_on_with_whats_left() {
        let mut h = harness();
        // Two issues: a fill set in Satin, and the design off the middle.
        h.state_mut().run_tool("set_object", &serde_json::json!({ "object": "sun", "kind": "satin" }));
        let all: Vec<usize> = (0..h.state().ed.doc.shapes.len()).collect();
        h.state_mut().run_tool("transform_objects", &serde_json::json!({ "objects": all, "move_by_mm": [60.0, 0.0] }));
        h.run_steps(3);
        h.state_mut().plan_now();
        let ctx = h.ctx.clone();
        let s = h.state_mut();
        let issues = s.ed.issues.clone();
        assert!(issues.len() >= 2, "{issues:?}");
        // On from the first, round to it again, and back.
        s.show_issue(&issues[0]);
        // (Counted off the window's thread.)
        let t = std::time::Instant::now();
        let steps: usize = loop {
            if let Some(steps) = s.issue_steps() {
                break steps.iter().sum();
            }
            assert!(t.elapsed().as_secs() < 60);
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let shown = |s: &Studio| s.dock_ui.issue_shown.as_ref().map(|x| (x.found.issue.clone(), x.index)).unwrap();
        let first = shown(s);
        s.step_issue(false);
        assert!(shown(s) != first);
        for _ in 1..steps {
            s.step_issue(false);
        }
        assert!(shown(s) == first, "round the list in {steps} steps");
        s.step_issue(true);
        s.step_issue(false);
        assert!(shown(s) == first);
        // The one with a sure fix, fixed: still going through what's left.
        let fixable = issues.iter().find(|i| s.ws.fix_of(&s.ed, i).is_some()).cloned().unwrap();
        s.show_issue(&fixable);
        let fix = s.ws.fix_options(&s.ed, &fixable)[0].0;
        s.issue_act(&ctx, &fixable, IssueAct::Fix(fix));
        s.plan_now();
        assert!(!s.ed.issues.iter().any(|i| same(i, &fixable)));
        let now = s.dock_ui.issue_shown.as_ref().expect("still going through them");
        assert!(!same(&now.found.issue, &fixable));
    }

    /// The row's buttons take a real mouse's clicks (a press and release
    /// over them), not the row under them.
    #[test]
    fn a_rows_buttons_are_clicked_with_the_mouse() {
        let mut h = harness();
        let all: Vec<usize> = (0..h.state().ed.doc.shapes.len()).collect();
        h.state_mut().run_tool("transform_objects", &serde_json::json!({ "objects": all, "move_by_mm": [60.0, 0.0] }));
        h.run_steps(3);
        h.state_mut().run_action(crate::commands::Action::ShowIssues);
        h.run_steps(3);
        let click = |h: &mut Harness<'_, Studio>, label: &str| {
            let at = h.get_all_by_label(label).next().unwrap().rect().center();
            h.hover_at(at);
            h.step();
            h.drag_at(at);
            h.step();
            h.drop_at(at);
            h.run_steps(3);
        };
        click(&mut h, "View Issue");
        assert!(h.state().dock_ui.issue_shown.is_some(), "View Issue shows it");
        let n = h.state().ed.undo.len();
        click(&mut h, "Center");
        assert_eq!(h.state().ed.undo.len(), n + 1, "its fix is made");
    }

    /// Show Ignored lists the issues ignored in the design too, each with
    /// Restore, which lists it again.
    #[test]
    fn hidden_issues_are_shown_and_unhidden() {
        let mut h = harness();
        let all: Vec<usize> = (0..h.state().ed.doc.shapes.len()).collect();
        h.state_mut().run_tool("transform_objects", &serde_json::json!({ "objects": all, "move_by_mm": [60.0, 0.0] }));
        h.run_steps(3);
        let s = h.state_mut();
        s.plan_now();
        let n = s.ed.issues.len();
        let one = s.ed.issues[0].clone();
        assert!(s.ed.ignore_issues(std::slice::from_ref(&one), true));
        s.run_action(crate::commands::Action::ShowIssues);
        h.run_steps(3);
        assert!(h.query_by_label("Restore").is_none());
        h.state_mut().dock_ui.show_hidden = true;
        h.run_steps(3);
        let at = h.get_by_label("Restore").rect().center();
        h.hover_at(at);
        h.step();
        h.drag_at(at);
        h.step();
        h.drop_at(at);
        h.run_steps(3);
        assert_eq!(h.state().ed.issues.len(), n);
        assert!(h.state().ed.ignored.is_empty());
    }

    #[test]
    fn auto_fix_all_preserves_small_lettering() {
        use zigzag::document::{Document, TextSpec};

        let mut doc = Document::empty();
        let spec = TextSpec { text: "A".into(), size_mm: 1.2, kind: Kind::Fill, ..Default::default() };
        doc.add_lettering(&spec, (0., 0.)).unwrap();
        let fixed = auto_fix_run(doc, Default::default(), Default::default(), 0, vec![], FixJob::All);
        assert_eq!(fixed.doc.shapes.len(), 1, "Auto-Fix deleted the only letter");
        assert!(fixed.doc.lettering(0).is_some());
    }

    /// Auto-Fix All makes only the no-judgement fix, never a choice
    /// offered after it, and not the next one down once that's tried.
    #[test]
    fn auto_fix_makes_no_choices() {
        let issue = |message: &str| Issue { shape: Some(0), level: Level::Warning, message: message.into(), at: None };
        let offered = |fixes: &[Fix]| fixes.iter().map(|f| (*f, String::new())).collect::<Vec<_>>();
        let pieces = issue("2 pieces hard to trim: under 3 stitches or 1 mm between cuts.");
        assert_eq!(automatic_fix(&pieces, &offered(&[Fix::RemovePieces, Fix::Connect])), None);
        assert_eq!(automatic_fix(&pieces, &offered(&[Fix::Connect])), None);
        let small = issue("Too small to fill: 0.4 mm across.");
        assert_eq!(automatic_fix(&small, &offered(&[Fix::Remove])), None);
        let long = issue("Stitches too long: this satin is 13 mm wide.");
        assert_eq!(automatic_fix(&long, &offered(&[Fix::AutoSplit, Fix::Kind(Kind::Fill)])), Some(Fix::AutoSplit));
        // (Auto split tried, and it changed nothing.)
        assert_eq!(automatic_fix(&long, &offered(&[Fix::Kind(Kind::Fill)])), None);
    }

    /// A gap too narrow to stay open is filled in by Auto-Fix All, and
    /// that's the fix shown in blue.
    #[test]
    fn auto_fix_all_fills_a_narrow_gap() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="30mm" viewBox="-15 -15 30 30">
            <path id="card" fill="#c00" fill-rule="evenodd" d="M-15 -15H15V15H-15Z M-5 -5H-4.5V-4.5H-5Z"/>
        </svg>"##;
        let doc = zigzag::document::Document::from_svg(svg, "gap", None).unwrap();
        let mut s = Studio::with_file(None, None);
        s.set_document(doc.clone());
        s.plan_now();
        let gap = s.ed.issues.iter().find(|i| i.message.starts_with("Gap under")).expect("a gap issue").clone();
        assert_eq!(automatic_fix(&gap, &s.issue_fixes(&gap)), Some(Fix::FillHoles));
        let fixed = auto_fix_run(doc, Default::default(), Default::default(), 0, vec![], FixJob::All);
        assert_eq!(fixed.doc.shapes.len(), 1);
        assert!(fixed.made > 0);
        let mut ed = zigzag::editor::Editor::new(fixed.doc);
        let mut ws = zigzag::editor::workspace::Workspace::default();
        ws.plan_now(&mut ed);
        assert!(!ed.issues.iter().any(|i| i.message.starts_with("Gap under")), "{:?}", ed.issues);
    }

    #[test]
    fn auto_fix_all_keeps_the_size_near_the_hoop_edge() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="-50 -50 100 100">
            <path id="edge_run" fill="none" stroke="#dd3311" d="M-49 0 H49"/>
        </svg>"##;
        let mut doc = zigzag::document::Document::from_svg(svg, "edge", None).unwrap();
        doc.settings.hoop = (100., 100.);
        let mut s = Studio::with_file(None, None);
        s.set_document(doc.clone());
        s.plan_now();
        assert!(s.ed.issues.iter().any(|i| s.issue_fixes(i).iter().any(|f| f.0 == Fix::ShrinkToFit)));
        assert!(!s.can_auto_fix(), "the only fix requires a manual choice");
        let before = shape_bounds(&doc.shapes[0]).width() / 10.;
        let fixed = auto_fix_run(doc, Default::default(), Default::default(), 0, vec![], FixJob::All);
        let after = shape_bounds(&fixed.doc.shapes[0]).width() / 10.;
        assert!((after - before).abs() < 0.001, "Auto-Fix resized {before} mm to {after} mm");
    }

    /// Ignore, on an issue in the list, ignores that one alone (one undo
    /// step), and with every issue ignored the list offers Show.
    #[test]
    fn hide_on_an_issue_hides_that_one() {
        let mut h = harness();
        let all: Vec<usize> = (0..h.state().ed.doc.shapes.len()).collect();
        h.state_mut().run_tool("transform_objects", &serde_json::json!({ "objects": all, "move_by_mm": [60.0, 0.0] }));
        h.run_steps(3);
        let s = h.state_mut();
        s.plan_now();
        let n = s.ed.issues.len();
        assert!(n > 0);
        let undo = s.ed.undo.len();
        s.run_action(crate::commands::Action::ShowIssues);
        let first = s.ed.issues[0].clone();
        s.show_issue(&first);
        h.run_steps(3);
        assert!(h.state().dock_ui.issue_shown.is_some());
        let at = h.get_all_by_label("Ignore").next().expect("an Ignore on each issue").rect().center();
        h.hover_at(at);
        h.step();
        h.drag_at(at);
        h.step();
        h.drop_at(at);
        h.run_steps(3);
        assert_eq!(h.state().ed.issues.len(), n - 1);
        assert_eq!(h.state().ed.ignored.len(), 1);
        assert!(same(&h.state().ed.ignored[0], &first));
        assert!(h.state().dock_ui.issue_shown.is_none(), "dismiss the ignored issue's toolbar");
        assert_eq!(h.state().ed.undo.len(), undo + 1, "one undo step");
        let rest = h.state().ed.issues.clone();
        h.state_mut().ed.ignore_issues(&rest, true);
        h.run_steps(3);
        assert!(h.query_by_label("Restore").is_none());
        let at = h.get_by_label("Show").rect().center();
        h.hover_at(at);
        h.step();
        h.drag_at(at);
        h.step();
        h.drop_at(at);
        h.run_steps(3);
        assert!(h.state().dock_ui.show_hidden, "Show lists the hidden ones");
        assert!(h.query_by_label("Restore").is_some());
    }

    /// Auto-Fix All makes each issue's first fix, as one undo step.
    #[test]
    fn auto_fix_all_makes_every_issues_first_fix_in_one_undo_step() {
        let mut h = harness();
        h.state_mut().run_tool("set_object", &serde_json::json!({ "object": "sun", "kind": "satin" }));
        let all: Vec<usize> = (0..h.state().ed.doc.shapes.len()).collect();
        h.state_mut().run_tool("transform_objects", &serde_json::json!({ "objects": all, "move_by_mm": [60.0, 0.0] }));
        h.run_steps(3);
        let s = h.state_mut();
        s.plan_now();
        let before = s.ed.doc.to_svg().unwrap();
        let (undo, n) = (s.ed.undo.len(), s.ed.issues.len());
        let fixable = s.ed.issues.clone().iter().filter(|i| !s.issue_fixes(i).is_empty()).count();
        assert!(fixable >= 1);
        // (Worked out off the window's thread: nothing changes till it's done.)
        s.auto_fix_issues();
        assert!(s.dock_ui.auto_fixing.is_some() && !s.can_auto_fix());
        assert_eq!(s.ed.undo.len(), undo);
        let ctx = egui::Context::default();
        let t = std::time::Instant::now();
        while s.dock_ui.auto_fixing.is_some() && t.elapsed().as_secs() < 60 {
            s.auto_fix_done(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        s.plan_now();
        assert!(s.ed.issues.len() < n, "{:?}", s.ed.issues);
        assert_eq!(s.ed.undo.len(), undo + 1);
        assert!(!s.ed.issues.clone().iter().any(|i| !s.issue_fixes(i).is_empty()), "none left with a fix to try");
        assert!(s.ws.apply_history(&mut s.ed, zigzag::editor::History::Undo));
        assert_eq!(s.ed.doc.to_svg().unwrap(), before);
    }

    /// Auto-Fix All never makes an object bigger or wider: one satin of
    /// two points far apart, thin at its tips, keeps its size and place
    /// (grown and scaled round after round, a lip's highlight spread far
    /// out of the lip).
    #[test]
    fn auto_fix_all_leaves_sizes_alone() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="-50 -50 100 100"><path id="tips_satin" fill="#cccccc" d="M -30 0 L -18 -1.5 L -18 1.5 Z M 30 0 L 18 -1.5 L 18 1.5 Z"/></svg>"##;
        let mut s = Studio::with_file(None, None);
        s.set_document(zigzag::document::Document::from_svg(svg, "tips", None).unwrap());
        s.plan_now();
        let thin = s.ed.issues.iter().find(|i| i.message.contains("% of this satin is under")).cloned();
        let thin = thin.unwrap_or_else(|| panic!("{:?}", s.ed.issues));
        assert!(s.issue_fixes(&thin).iter().any(|f| matches!(f.0, Fix::Widen(_) | Fix::Scale(_))));
        let bounds = |s: &Studio| {
            let b = shape_bounds(&s.ed.doc.shapes[0]);
            (b.min.x, b.min.y, b.max.x, b.max.y)
        };
        let before = bounds(&s);
        s.auto_fix_issues();
        let ctx = egui::Context::default();
        let t = std::time::Instant::now();
        while s.dock_ui.auto_fixing.is_some() && t.elapsed().as_secs() < 60 {
            s.auto_fix_done(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(s.dock_ui.auto_fixing.is_none());
        assert_eq!(bounds(&s), before);
    }

    /// A setting changed while Auto-Fix All works (which leaves the
    /// document's revision as it was) isn't lost to its fixes: they
    /// aren't made.
    #[test]
    fn auto_fix_all_leaves_a_design_changed_meanwhile() {
        let mut h = harness();
        h.state_mut().run_tool("set_object", &serde_json::json!({ "object": "sun", "kind": "satin" }));
        let all: Vec<usize> = (0..h.state().ed.doc.shapes.len()).collect();
        h.state_mut().run_tool("transform_objects", &serde_json::json!({ "objects": all, "move_by_mm": [60.0, 0.0] }));
        h.run_steps(3);
        let s = h.state_mut();
        s.plan_now();
        assert!(s.can_auto_fix());
        let (undo, rev) = (s.ed.undo.len(), s.ed.doc.rev());
        s.auto_fix_issues();
        s.ed.doc.shapes[0].color = [1, 2, 3];
        assert_eq!(s.ed.doc.rev(), rev);
        let ctx = egui::Context::default();
        let t = std::time::Instant::now();
        while s.dock_ui.auto_fixing.is_some() && t.elapsed().as_secs() < 60 {
            s.auto_fix_done(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(s.dock_ui.auto_fixing.is_none());
        assert_eq!(s.ed.doc.shapes[0].color, [1, 2, 3]);
        assert_eq!(s.ed.undo.len(), undo);
    }

    /// A design slow to plan has one issue's fix worked out off the
    /// window's thread, and made as one undo step when it's in.
    #[test]
    fn a_slow_designs_fix_is_made_off_the_windows_thread() {
        let mut h = harness();
        h.state_mut().run_tool("set_object", &serde_json::json!({ "object": "sun", "kind": "satin" }));
        let all: Vec<usize> = (0..h.state().ed.doc.shapes.len()).collect();
        h.state_mut().run_tool("transform_objects", &serde_json::json!({ "objects": all, "move_by_mm": [60.0, 0.0] }));
        h.run_steps(3);
        let ctx = h.ctx.clone();
        let s = h.state_mut();
        s.plan_now();
        let issues = s.ed.issues.clone();
        let (issue, fix) = issues.iter().find_map(|i| s.issue_fixes(i).first().map(|f| (i.clone(), f.0))).unwrap();
        let (undo, before) = (s.ed.undo.len(), s.ed.doc.to_svg().unwrap());
        s.ed.planner.slow = true;
        s.issue_act(&ctx, &issue, IssueAct::Fix(fix));
        // (Nothing changes till it's worked out.)
        assert!(s.dock_ui.auto_fixing.is_some());
        assert_eq!((s.ed.undo.len(), s.ed.doc.to_svg().unwrap()), (undo, before.clone()));
        let t = std::time::Instant::now();
        while s.dock_ui.auto_fixing.is_some() && t.elapsed().as_secs() < 60 {
            s.auto_fix_done(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(s.dock_ui.auto_fixing.is_none());
        assert_eq!(s.ed.undo.len(), undo + 1);
        assert_ne!(s.ed.doc.to_svg().unwrap(), before);
    }

    /// A file fetched off the window's thread opens once it's here, in a
    /// tab of its own, the app drawing frames meanwhile.
    #[test]
    fn a_fetched_file_opens_when_its_here() {
        let mut h = harness();
        let dir = std::env::temp_dir().join(format!("zz-fetch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cloudy.svg");
        std::fs::write(&file, r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="-20 -20 40 40"><circle id="dot" cx="0" cy="0" r="10" fill="#336699"/></svg>"##).unwrap();
        assert!(!crate::app::not_downloaded(&file), "an ordinary file is on this disk");
        let tabs = h.state().tab_count();
        h.state_mut().fetch_then_open(&file);
        assert_eq!(h.state().fetching.len(), 1);
        for _ in 0..40 {
            h.run_steps(1);
            if h.state().fetching.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(h.state().fetching.is_empty());
        assert_eq!(h.state().tab_count(), tabs + 1);
        assert_eq!(h.state().ed.doc.path.as_deref(), Some(file.as_path()));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The Issues list is in the language the window's in, every kind of
    /// issue, all of what it says; agents are told the same in English.
    #[test]
    fn issues_are_shown_in_the_windows_language_and_told_to_agents_in_english() {
        use zigzag::checks::{display_message, guide_for};
        let mut s = Studio::with_file(None, None);
        s.ed.issues = zigzag::issue_text::ALL
            .iter()
            .map(|say| {
                let names = zigzag::i18n::placeholders(say.one);
                let why = "add a stitch direction before generating satin.";
                let values: Vec<(&str, &dyn std::fmt::Display)> =
                    names.iter().map(|&k| (k, if k == "why" { &why as _ } else { &"7" as _ })).collect();
                Issue { shape: None, level: Level::Warning, message: say.english(&values), at: None }
            })
            .filter(|i| guide_for(i).is_some())
            .collect();
        let english: Vec<String> = s.ed.issues.iter().map(|i| i.message.clone()).collect();
        assert!(english.len() >= zigzag::checks::GUIDE_SECTIONS.len());
        for code in ["de", "ja", "hi"] {
            // (Its first frame is drawn as it's made: in English, before a
            // character the test's font hasn't got may be a box.)
            zigzag::i18n::set_thread_language(None);
            let mut h = Harness::builder()
                .with_size(Vec2::new(420.0, 9000.0))
                .build_ui_state(|ui, s: &mut Studio| s.issues_body(ui, 9000.0), s);
            h.ctx.set_missing_glyph_policy(egui::epaint::text::MissingGlyphPolicy::Tofu);
            zigzag::i18n::set_thread_language(Some(code));
            h.run_steps(2);
            for m in &english {
                let said = display_message(m).into_owned();
                assert_ne!(&said, m, "{code}");
                assert!(h.query_by_label(&said).is_some(), "{code}: {said}");
                assert!(h.query_by_label(m).is_none(), "{code}: {m}");
            }
            let told = format!("{:?}", h.state_mut().run_tool("check_design", &serde_json::json!({})));
            for m in &english {
                assert!(told.contains(m.as_str()), "{code}: {m}");
            }
            s = std::mem::replace(h.state_mut(), Studio::with_file(None, None));
        }
        zigzag::i18n::set_thread_language(None);
    }
}
