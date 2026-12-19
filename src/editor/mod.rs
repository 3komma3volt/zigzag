//! The document being edited, and what follows from it that doesn't
//! depend on how it's shown: its stitch plan and problems, the
//! selection, undo and redo, and the planner that keeps the plan current.
//!
//! No window here: the studio keeps one of these (`Studio::ed`) and draws
//! it with egui, and a window that isn't egui's (a native iPad app's) can
//! keep and draw one of its own.
//!
//! # Working on the canvas and its tools
//!
//! Two things, side by side in a window: the [`Editor`] (the document and
//! what follows from it) and the [`Workspace`](workspace::Workspace) (the
//! view, the tool in hand and what every tool is part way through). A
//! tool's code is `impl Workspace` in `tools/<tool>.rs`, taking the editor
//! as `ed`. It reads the pointer from a [`CanvasInput`](input::CanvasInput),
//! draws into an [`Overlay`](overlay::Overlay) of epaint shapes, says what
//! it did in `self.status`, asks for a cursor with `want_cursor`, and edits
//! the document with `self.edit(ed, |doc| …)` (one undo step).
//!
//! What only the window knows (the Shapes view, the stitch-out playing,
//! Settings › Editing, the grid) the tools read from `self.window()` and
//! `self.guides()`; what only the window can do (change tool, follow a new
//! plan, set a system cursor, draw another frame) they ask for with
//! `self.request_tool(t)`, `self.replan(ed)`, `self.system_cursor` and
//! `self.repaint`. The studio tells the workspace and answers it every
//! frame by itself (`Studio::tell_ws`, `Studio::after_ws`), so code in the
//! studio can call a tool straight away: its delegates (`Studio::direct_canvas`
//! and the like) do both at once for an answer within the frame.
//!
//! What stays in the studio is egui's: windows, menus, bars drawn from
//! [`bars`], keys, and the tests, which drive the tools through the window.
//!
//! What agents can do (the MCP tools) is [`tools::agent`]: a document
//! tool is a method there and an arm of `Workspace::document_tool`; the
//! window's own (tabs, files, the machine, teaching) are its
//! `Agent::window_tool`.
//!
//! What's drawn over the canvas and isn't a tool's (the grid, its labels,
//! needle points) is in [`canvas`], into an overlay too. The stitches are
//! planned frame by frame in [`stitches`] (which blocks, through what
//! transform, how far the player has got) whoever draws them. The studio
//! draws them with its OpenGL or wgpu renderer and paints overlays with
//! egui's painter; a native app draws both on its own wgpu surface with
//! `render` (the `render` feature): the stitches with the studio's own
//! wgpu renderer, the overlay with egui's wgpu renderer without egui, so
//! they look the same.

pub mod bars;
pub mod canvas;
pub mod cursor;
pub mod draw;
pub mod history;
pub mod hit;
pub mod icon;
pub mod machines;
pub mod input;
pub mod objects;
pub mod overlay;
#[cfg(feature = "render")]
pub mod render;
pub mod planner;
pub mod selection;
pub mod sequence;
pub mod snap;
pub mod stitches;
pub mod threads;
pub mod tool;
pub mod tools;
pub mod touch;
#[cfg(test)]
mod trace_tests;
pub mod units;
pub mod view;
pub mod workspace;

pub use planner::Planner;

use crate::checks::Issue;
use crate::design::Design;
use crate::document::Document;
use crate::geom::{Bounds, P};

/// Which way through the edits: back or forward again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum History {
    Undo,
    Redo,
}

/// A way the thread goes from one object to the next: the object it
/// leads to (its uid), the way (from where the thread was to where that
/// object begins), the one it comes from (its uid), whether it's a route
/// kept with the object (or one the planner made), and whether it's sewn
/// in the open.
#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub uid: usize,
    pub from: Option<usize>,
    pub way: Vec<P>,
    pub kept: bool,
    pub open: bool,
}

/// A satin's rails (as found for planning), the rungs drawn between them,
/// and its mean column width (mm).
pub struct SatinInfo {
    pub rails: Vec<(Vec<P>, Vec<P>)>,
    pub rungs: Vec<(P, P)>,
    pub mean_width: f64,
}

impl SatinInfo {
    /// The same columns moved, turned or scaled by `m`.
    pub fn through(&self, m: crate::geom::Affine) -> SatinInfo {
        let at = |p: &P| crate::geom::affine_apply(m, *p);
        SatinInfo {
            rails: self
                .rails
                .iter()
                .map(|(a, b)| (a.iter().map(at).collect(), b.iter().map(at).collect()))
                .collect(),
            rungs: self.rungs.iter().map(|(a, b)| (at(a), at(b))).collect(),
            mean_width: self.mean_width * (m[0] * m[3] - m[1] * m[2]).abs().sqrt(),
        }
    }
}

/// Cached selection indices and bounds, invalidated whenever selection,
/// document revision, shape count, or any `(index, uid)` pair changes.
pub struct SelMemo {
    pub selected: Option<usize>,
    pub multi: Vec<usize>,
    pub shapes_len: usize,
    pub doc_rev: u64,
    pub pairs: Vec<(usize, usize)>,
    pub indices: Vec<usize>,
    pub bounds: Option<Bounds>,
}

pub struct Editor {
    pub doc: Document,
    /// The document as of the last completed edit (what undo returns to).
    pub stable: Document,
    pub design: Design,
    /// Canvas only. Fills exposed by a transform, until its final plan arrives.
    pub drag_preview: Option<crate::design::DragPreview>,
    /// What the checks found, but what the person has ignored (see
    /// `Settings::ignored`): what Issues lists, Fix Issues fixes and agents
    /// are told of.
    pub issues: Vec<Issue>,
    /// What they found that the person has ignored.
    pub ignored: Vec<Issue>,
    /// The names of objects delete_object took (outlines with their
    /// shapes): an agent naming one of them again is told it's gone.
    pub deleted_names: Vec<String>,
    /// What `review_design` found other settings would come to, for the
    /// design as it stood (document, plan counter, revision, trims): see `trim_what_ifs`.
    #[allow(clippy::type_complexity)]
    pub what_ifs: std::cell::RefCell<Option<((u32, u64, u64, usize), Vec<serde_json::Value>)>>,
    /// The trim settings (over_sewn, connect_mm, blend_mm) the agent turned
    /// on itself, per document (its recovery number): review_design asks it
    /// to undo those where their thread shows, and leaves the person's own
    /// choices (from a card of choices, or the Document panel) alone.
    pub agent_set: std::collections::HashMap<u32, std::collections::HashSet<&'static str>>,
    /// The thread new drawings are made in when nothing is selected (a
    /// window with a thread to draw with, as a drawing app has a color);
    /// None: dark grey.
    pub draw_thread: Option<[u8; 3]>,
    /// A card of choices is being applied: what it sets is the person's.
    pub person_choosing: bool,
    /// Where the checks draw the line: the person's limits (Settings ›
    /// Checks) with their machine's longest stitch. The same for every
    /// document; set by whoever runs the editor (see [`Self::set_limits`]).
    pub limits: crate::limits::Limits,
    pub names: Vec<String>,
    pub dirty: bool,
    pub plan_ms: f64,
    pub modified: bool,
    /// The primary selected object (its uid).
    pub selected: Option<usize>,
    /// The other selected objects (their uids).
    pub multi: Vec<usize>,
    /// Reference images selected along with the objects (their ids).
    pub images: Vec<String>,
    /// Groups entered by double-clicking (Illustrator's isolation mode),
    /// outermost first. Clicks select inside the innermost one.
    pub isolated: Vec<String>,
    /// How many times the stitches were planned (tests check gestures
    /// don't re-plan every frame).
    pub replans: u64,
    /// The last completed stitch plan, kept with its tab. Switching tabs
    /// invalidates rendering caches but does not change the file we sent.
    pub plan_generation: u64,
    /// The plan on show has had the stitches of objects that went (or are
    /// hidden) taken out of it (`drop_planned`): good to look at until the
    /// next plan, not to sew.
    pub plan_cut: bool,
    /// What the last plan can lend the next (see `PlanCache`).
    pub plan_cache: crate::design::PlanCache,
    /// An MCP batch is running: edits re-plan once at its end (or before a
    /// step that reads the stitches), not after every step.
    pub batching: bool,
    /// A slow single MCP call wants its replan deferred to the background
    /// worker after it returns, without pretending to be inside a `batch`.
    pub defer_plan: bool,
    /// Planning on a worker thread, for big designs.
    pub planner: Planner,
    /// The design's bounds, by the plan they were measured on (the title
    /// bar and the Skitch window ask every frame).
    pub bounds_memo: std::cell::Cell<Option<(u64, Bounds)>>,
    /// The selected satin's rails, rungs and mean width, worked out once
    /// per version of it rather than every frame.
    pub satin_memo: std::cell::RefCell<Option<(u64, std::sync::Arc<SatinInfo>)>>,
    /// Cached thread connections keyed by `(replans, doc.rev(), doc.shapes.len())`.
    #[allow(clippy::type_complexity)]
    pub connections_memo:
        std::cell::RefCell<Option<((u64, u64, usize), std::sync::Arc<[Connection]>)>>,
    /// Cached `(stops, stop_blocks)` keyed by `replans`.
    #[allow(clippy::type_complexity)]
    pub stops_memo:
        std::cell::RefCell<Option<(u64, std::sync::Arc<[usize]>, std::sync::Arc<[usize]>)>>,
    /// Cached selection indices and bounds (see [`SelMemo`]).
    pub sel_memo: std::cell::RefCell<Option<SelMemo>>,
    pub undo: Vec<Document>,
    pub redo: Vec<Document>,
    /// Incremented whenever `redo` is intentionally cleared (by a committed edit
    /// or document replacement), so `run_tool_caught` knows whether to restore a
    /// moved-out redo stack.
    pub redo_cleared: u64,
    pub editing: bool,
    /// The burst of in-place edits that starts this frame is one undo step
    /// with the burst before it (a double-click's two clicks on a slider),
    /// if nothing else has been done since: see `finish_in_place`.
    pub join_burst: bool,
    /// How long the undo list was when the last burst began.
    pub last_burst: Option<usize>,
    pub pending_history: Option<History>,
    /// The document's reference images where they're placed, by the
    /// revision they were read at.
    pub placements: std::cell::RefCell<Option<(u64, std::sync::Arc<[crate::document::references::ImagePlacement]>)>>,
}

impl Editor {
    /// An editor for `doc`, nothing planned yet.
    pub fn new(doc: Document) -> Self {
        Editor {
            stable: doc.clone(),
            doc,
            design: Design::default(),
            drag_preview: None,
            issues: Vec::new(),
            ignored: Vec::new(),
            deleted_names: Vec::new(),
            what_ifs: Default::default(),
            agent_set: Default::default(),
            draw_thread: None,
            person_choosing: false,
            limits: Default::default(),
            names: Vec::new(),
            dirty: true,
            plan_ms: 0.0,
            modified: false,
            selected: None,
            multi: Vec::new(),
            images: Vec::new(),
            isolated: Vec::new(),
            replans: 0,
            plan_generation: 0,
            plan_cut: false,
            plan_cache: Default::default(),
            batching: false,
            defer_plan: false,
            planner: Default::default(),
            bounds_memo: Default::default(),
            satin_memo: Default::default(),
            connections_memo: Default::default(),
            stops_memo: Default::default(),
            sel_memo: Default::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            redo_cleared: 0,
            editing: false,
            join_burst: false,
            last_burst: None,
            pending_history: None,
            placements: Default::default(),
        }
    }
}

impl Editor {
    /// What the document is planned and checked with: its own settings and
    /// the person's limits.
    pub fn plan_options(&self) -> crate::design::PlanOptions {
        crate::design::PlanOptions {
            limits: self.limits,
            ..self.doc.plan_options()
        }
    }

    /// Take what the checks found: those the person ignored kept apart.
    pub fn set_issues(&mut self, all: Vec<Issue>) {
        self.issues = all;
        self.ignored.clear();
        self.refilter_issues();
    }

    /// Sort the issues again by which are ignored (after a change of which
    /// are: an edit, an undo).
    pub fn refilter_issues(&mut self) {
        // (As keys are made now: some were saved worded as for more.)
        let keys: Vec<String> = self.doc.settings.ignored.iter().map(|k| crate::checks::issue_key_now(k).into_owned()).collect();
        let shapes = &self.doc.shapes;
        let mut all = std::mem::take(&mut self.issues);
        all.append(&mut self.ignored);
        // (In the order the checks found them: worst first.)
        all.sort_by_key(|i| std::cmp::Reverse(i.level));
        for i in all {
            if !keys.is_empty() && keys.contains(&crate::checks::issue_key(&i, shapes)) {
                self.ignored.push(i);
            } else {
                self.issues.push(i);
            }
        }
    }

    /// Leave `issues` alone in this design (or, `ignore` false, list them
    /// again): one undo step. True if anything changed.
    pub fn ignore_issues(&mut self, issues: &[Issue], ignore: bool) -> bool {
        let keys: Vec<String> = issues.iter().map(|i| crate::checks::issue_key(i, &self.doc.shapes)).collect();
        let now: Vec<String> = self.doc.settings.ignored.iter().map(|k| crate::checks::issue_key_now(k).into_owned()).collect();
        let changes = if ignore {
            keys.iter().any(|k| !now.contains(k))
        } else {
            keys.iter().any(|k| now.contains(k))
        };
        if !changes {
            return false;
        }
        self.edit(|d| {
            let list = &mut d.settings.ignored;
            if ignore {
                for k in keys {
                    if !list.contains(&k) {
                        list.push(k);
                    }
                }
            } else {
                list.retain(|k| !keys.iter().any(|key| *key == crate::checks::issue_key_now(k)));
            }
            Ok(())
        })
        .is_ok()
    }

    /// Check by `limits` from now on: the document is checked again (its
    /// plan comes from the cache, the stitches being the same). True if
    /// they changed.
    pub fn set_limits(&mut self, limits: crate::limits::Limits) -> bool {
        if self.limits == limits {
            return false;
        }
        self.limits = limits;
        self.dirty = true;
        true
    }
}

/// The editor and the workspace can be handed to another thread, or kept
/// behind a lock for one: what a window other than the studio's may need
/// (a native app's bindings ask for it).
#[allow(dead_code)]
fn editor_is_send() {
    fn send<T: Send>() {}
    send::<Editor>();
    send::<workspace::Workspace>();
}

impl Editor {
    /// Where each stop (thread block) ends in the sewing order, from 0 to
    /// all the stitches, and which block each is (those with no stitches
    /// left out): the stitch player's bar. Worked out once a plan.
    pub fn stops_and_blocks(&self) -> (std::sync::Arc<[usize]>, std::sync::Arc<[usize]>) {
        if let Some((plan, stops, blocks)) = self.stops_memo.borrow().as_ref()
            && *plan == self.replans
        {
            return (std::sync::Arc::clone(stops), std::sync::Arc::clone(blocks));
        }
        let mut at = vec![0];
        let mut blocks = Vec::new();
        let mut n = 0;
        for (k, b) in self.design.blocks.iter().enumerate() {
            let len: usize = b.runs.iter().map(|r| r.pts.len()).sum();
            if len > 0 {
                n += len;
                at.push(n);
                blocks.push(k);
            }
        }
        let stops: std::sync::Arc<[usize]> = at.into();
        let blocks: std::sync::Arc<[usize]> = blocks.into();
        *self.stops_memo.borrow_mut() = Some((
            self.replans,
            std::sync::Arc::clone(&stops),
            std::sync::Arc::clone(&blocks),
        ));
        (stops, blocks)
    }
}
