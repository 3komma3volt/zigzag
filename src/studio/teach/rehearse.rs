//! A lesson rehearsed out of sight before it's shown.
//!
//! An agent writes a lesson from what it has read of the window, and until
//! the lesson is carried out nothing says whether each step can be: the
//! control it names may not be there when its turn comes. Found while the
//! person watches, that's a lesson that stops at its second step. So the
//! lesson is carried out first where no one sees it: a second ZigZag, with
//! no window, started on a copy of the design, the panels and the settings
//! as they are, plays it through as fast as its frames come. If a step
//! can't be shown there, the agent is told so, with what was on screen, and
//! puts the lesson right before any of it is shown. If it all can, the
//! lesson starts in the window as it always did.
//!
//! The copy is another process, so that what it must never do can be said
//! once for all of it ([`on`]): it keeps what it keeps in a folder of its
//! own (the person's settings, sign-in, recent files and recovery files are
//! neither read nor written), and it reaches nothing outside the app: no
//! file dialog, no network, no agent, no machine, no other program. A
//! lesson that comes to one of those is rehearsed as far as there, and the
//! rest is found in the window, as before. So is a lesson whose rehearsal
//! couldn't be made at all, or took too long: a rehearsal only ever stops
//! a lesson by showing that a step fails.
//!
//! What it doesn't have is the window itself: a dialog that was open, a
//! canvas the size of half the window (Split), tabs beside the design's.
//! It can pass a lesson that then stops in the window, or fail one that
//! wouldn't have; a lesson that fails its rehearsal twice running at the
//! same step for the same reason is shown anyway, for the window to judge.

use super::*;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// The argument a copy of ZigZag is started with to rehearse a lesson: the
/// folder with what it needs comes after it.
pub const FLAG: &str = "--rehearse";

/// The design, the window as it was, and how it went: files in that folder.
pub(super) const DESIGN: &str = "design.svg";
pub(super) const STATE: &str = "state.json";
const RESULT: &str = "result.json";
/// A picture of the design as the steps left it (see [`Look`]).
const PICTURE: &str = "picture.png";

/// A frame of the rehearsal, in the window's time; and how fast the lesson
/// is played in it (a video's fastest: what a lesson has been played at).
const DT: f64 = 1.0 / 60.0;
/// (16: measured on a 14-step drawing, 2026-12-06, the same drawing in a
/// third of the time 4 took; past 16 the frames saved are spent waiting
/// for the app's work.)
pub(super) const SPEED: f64 = 16.0;

/// How long a rehearsal may take, by its own count; and when the ZigZag
/// that asked for it stops waiting.
const LIMIT: Duration = Duration::from_secs(20);
const GIVE_UP: Duration = Duration::from_secs(26);

static ON: AtomicBool = AtomicBool::new(false);
static DIR: OnceLock<PathBuf> = OnceLock::new();
static STOP: Mutex<Option<&'static str>> = Mutex::new(None);

/// This ZigZag is a copy rehearsing a lesson: it has no window, and
/// nothing it does may reach outside the app.
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Where a rehearsing copy keeps what ZigZag keeps: a folder of its own.
pub fn config_dir() -> Option<PathBuf> {
    if !on() {
        return None;
    }
    DIR.get().map(|d| d.join("config"))
}

/// Something that reaches outside the app is about to be done (`what`: a
/// file dialog, a message to the agent). True in a rehearsing copy, which
/// doesn't do it: the rehearsal ends there, the lesson having got that far.
pub fn stops_at(what: &'static str) -> bool {
    if !on() {
        return false;
    }
    if let Ok(mut s) = STOP.lock() {
        s.get_or_insert(what);
    }
    true
}

/// A program that's started for what it reaches (curl, for the network):
/// in a rehearsing copy, one that isn't there, and the rehearsal ends.
pub fn program(name: &'static str) -> &'static str {
    if stops_at(if name == "curl" { "the network" } else { "another program" }) { NOWHERE } else { name }
}

/// The same, for what a lesson can go on without (a font's download): the
/// program isn't there, and the rehearsal goes on.
pub fn program_quiet(name: &'static str) -> &'static str {
    if on() { NOWHERE } else { name }
}

const NOWHERE: &str = "zigzag-rehearsal-reaches-nothing";

pub(super) fn stopped() -> Option<&'static str> {
    STOP.lock().ok().and_then(|s| *s)
}

/// How a rehearsal went.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Report {
    /// The lesson's steps, and how many of them were carried out.
    pub steps: usize,
    pub shown: usize,
    /// The step that couldn't be shown: said as the window says it ("Step
    /// 2 couldn't be shown: …"), with what was left open there.
    pub failed: Option<String>,
    /// Why it wasn't rehearsed to its end, when no step failed: what the
    /// lesson came to that a rehearsal doesn't do, or its time was up.
    pub stopped: Option<String>,
    pub frames: u32,
    pub ms: u64,
    /// The design's objects as the steps left them.
    pub drawn: Vec<Drawn>,
}

/// An object as a rehearsal left it: its name, its stitch type, its
/// thread, and the box it's in (mm from the hoop's center).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Drawn {
    pub name: String,
    pub kind: String,
    pub color: String,
    pub x: (f64, f64),
    pub y: (f64, f64),
}

impl Drawn {
    fn said(&self) -> String {
        format!(
            "{} ({}, {}): x {:.0} to {:.0}, y {:.0} to {:.0}",
            self.name, self.kind, self.color, self.x.0, self.x.1, self.y.0, self.y.1
        )
    }
}

/// What a rehearsal's steps left on the canvas, for the agent that wrote
/// them to look at: a lesson that draws is written from coordinates, and
/// nothing but a picture says whether the wheel came out under the truck.
pub(crate) struct Look {
    pub png: Vec<u8>,
    pub drawn: Vec<Drawn>,
    /// Of a whole picture, of which the first steps are being shown.
    pub whole: bool,
}

impl Look {
    /// Whether something was drawn, moved, resized or taken away since
    /// `before`: what a picture is worth looking at for. (A stitch type
    /// or a thread changed isn't: the agent knows what it set, and the
    /// picture costs it time.)
    fn redrawn(&self, before: &[Drawn]) -> bool {
        let placed = |d: &Drawn, b: &Drawn| d.name == b.name && d.x == b.x && d.y == b.y;
        self.drawn.len() != before.len() || self.drawn.iter().any(|d| !before.iter().any(|b| placed(d, b)))
    }

    /// The picture, and which objects are new or changed since `before`,
    /// to go after an answer's own words.
    fn content(&self, before: &[Drawn]) -> (String, crate::mcp::Content) {
        let new: Vec<String> = self
            .drawn
            .iter()
            .filter(|d| !before.contains(d))
            .take(14)
            .map(Drawn::said)
            .collect();
        let said = if new.is_empty() {
            String::new()
        } else {
            format!(" New or changed, in mm from the hoop's center: {}.", new.join("; "))
        };
        (said, crate::mcp::Content::Image(self.png.clone()))
    }
}

impl Report {
    fn to_json(&self) -> Value {
        serde_json::json!({
            "steps": self.steps,
            "shown": self.shown,
            "failed": self.failed,
            "stopped": self.stopped,
            "frames": self.frames,
            "ms": self.ms,
            "drawn": self.drawn.iter().map(|d| serde_json::json!([d.name, d.kind, d.color, d.x.0, d.x.1, d.y.0, d.y.1])).collect::<Vec<_>>(),
        })
    }

    fn from_json(v: &Value) -> Option<Report> {
        Some(Report {
            steps: v.get("steps")?.as_u64()? as usize,
            shown: v.get("shown")?.as_u64()? as usize,
            failed: v.get("failed")?.as_str().map(str::to_string),
            stopped: v.get("stopped")?.as_str().map(str::to_string),
            frames: v.get("frames").and_then(Value::as_u64).unwrap_or(0) as u32,
            ms: v.get("ms").and_then(Value::as_u64).unwrap_or(0),
            drawn: v
                .get("drawn")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|d| {
                            let n = |k: usize| d.get(k).and_then(Value::as_f64);
                            let t = |k: usize| d.get(k).and_then(Value::as_str).map(str::to_string);
                            Some(Drawn { name: t(0)?, kind: t(1)?, color: t(2)?, x: (n(3)?, n(4)?), y: (n(5)?, n(6)?) })
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
    }
}

/// What an action goes to that a rehearsal doesn't have or mustn't do:
/// the person's files and documents, the app's own menu, the agent.
fn beyond(act: &Act) -> Option<&'static str> {
    let agent = |w: &Where| {
        matches!(
            w,
            Where::Label { panel: Some(PanelId::Agent), .. } | Where::Panel(PanelId::Agent) | Where::Fold(PanelId::Agent)
        )
    };
    match &act.what {
        What::Menu(path, ..) if path.first().is_some_and(|m| m == APP_MENU) => Some("the app's own menu"),
        What::Menu(_, Some(a), _) | What::Shortcut(a, ..) if of_files(*a) => {
            Some("a command on the person's files or documents")
        }
        What::Menu(_, Some(a), _) | What::Shortcut(a, ..) if asks_for_a_file(*a) && act.file.is_none() => {
            Some("the system's file dialog")
        }
        What::Menu(_, Some(Action::AskAgent), _) | What::Shortcut(Action::AskAgent, ..) => Some("the agent"),
        What::Panel(PanelId::Agent) => Some("the Agent panel"),
        What::Click { at, .. } | What::Point(at) if agent(at) => Some("the Agent panel"),
        What::Drag { from, to, .. } if agent(from) || agent(to) => Some("the Agent panel"),
        _ => None,
    }
}

/// As much of a lesson as can be rehearsed: up to its first action that
/// goes [`beyond`], and what that was.
pub(super) fn rehearsable(mut lesson: Lesson) -> (Lesson, Option<&'static str>) {
    for k in 0..lesson.steps.len() {
        let Some((j, what)) = lesson.steps[k].acts.iter().enumerate().find_map(|(j, a)| Some((j, beyond(a)?))) else {
            continue;
        };
        lesson.steps[k].acts.truncate(j);
        lesson.steps.truncate(if j == 0 { k } else { k + 1 });
        return (lesson, Some(what));
    }
    (lesson, None)
}

/// The app is at work on something a step began, on another thread: the
/// stitches being planned, a picture read or traced. A rehearsal that ran
/// on as fast as its frames come would be a lesson played to a design
/// that's seconds behind it; while this is so, it keeps the window's time.
pub(super) fn working(s: &Studio) -> bool {
    s.ed.dirty || s.ed.planner.pending || s.trace_busy() || s.images.import_busy()
}

/// Carry `lesson` out on `s`, a ZigZag no one sees, with `screen` for its
/// window, the view `view` once the design is laid out, and at most
/// `limit` to do it in.
pub(crate) fn play(
    s: &mut Studio,
    ctx: &egui::Context,
    screen: Vec2,
    lesson: Lesson,
    view: Option<crate::canvas::View>,
    limit: Duration,
) -> Report {
    let began = Instant::now();
    let steps = lesson.steps.len();
    let (lesson, cut) = rehearsable(lesson);
    let mut frames = Frames { ctx, screen, time: 0.0, count: 0 };
    // The window laid out and the design planned, as the person has them.
    loop {
        let busy = working(s);
        if busy {
            s.hurry_plan();
        }
        frames.next(s);
        if (frames.count >= 8 && !working(s)) || began.elapsed() > limit / 2 {
            break;
        }
        if busy {
            std::thread::sleep(Duration::from_millis(4));
        }
    }
    if let Some(v) = view {
        s.ws.view = v;
        s.fit_pending = false;
        frames.next(s);
        frames.next(s);
    }
    let report = |shown: usize, failed: Option<String>, stopped: Option<String>, frames: u32| Report {
        steps,
        shown,
        failed,
        stopped,
        frames,
        ms: began.elapsed().as_millis() as u64,
        drawn: Vec::new(),
    };
    let beyond = |what: &str| format!("the lesson comes to {what}, which a rehearsal doesn't do");
    if lesson.steps.is_empty() {
        return report(0, None, cut.map(beyond), frames.count);
    }
    // Played through (and on the design itself, as every lesson starts).
    s.teach.rehearsing = true;
    s.teach.asked_anew = true;
    s.teach_start(lesson);
    #[cfg(unix)]
    let parent = std::os::unix::process::parent_id();
    let (failed, stopped) = loop {
        let busy = working(s);
        if busy {
            s.hurry_plan();
        }
        let at = Instant::now();
        frames.next(s);
        // (The app that asked has gone, without stopping this copy.)
        #[cfg(unix)]
        if std::os::unix::process::parent_id() != parent {
            break (None, Some("the app that asked for it has quit".to_string()));
        }
        if let Some(what) = stopped() {
            break (None, Some(beyond(what)));
        }
        if s.file_dialog_open() {
            break (None, Some(beyond("the system's file dialog")));
        }
        match s.teach.open.as_ref().map(|r| &r.state) {
            None => break (None, Some("the lesson closed".to_string())),
            Some(State::Failed(why)) => {
                let why = why.clone();
                break (Some(format!("{why}{}", s.teach_left_open())), None);
            }
            Some(State::Done) => break (None, cut.map(beyond)),
            Some(_) => {}
        }
        if began.elapsed() > limit {
            break (None, Some("it took too long to rehearse".to_string()));
        }
        // (The lesson's clock goes `SPEED` times the window's: a frame of
        // it in the time it stands for.)
        if busy {
            let due = Duration::from_secs_f64(DT * SPEED);
            // (Only until the background work is done: drain completed plans
            // immediately and break as soon as `frames.next()` has work to dispatch.)
            while working(s) && at.elapsed() < due {
                s.hurry_plan();
                s.take_plan();
                if !working(s) || s.ed.dirty || s.ed.planner.is_held() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    };
    let shown = s.teach.open.as_ref().map_or(0, |r| r.at.min(r.lesson.steps.len()));
    report(shown, failed, stopped, frames.count)
}

/// The frames of a ZigZag with no window: each a sixtieth of a second on
/// from the last, by its own clock.
struct Frames<'a> {
    ctx: &'a egui::Context,
    screen: Vec2,
    time: f64,
    count: u32,
}

impl Frames<'_> {
    fn next(&mut self, s: &mut Studio) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            predicted_dt: DT as f32,
            focused: true,
            ..Default::default()
        };
        // (Nothing is drawn: what would have been is let go of.)
        let mut out = self.ctx.run_ui(input, |ui| s.frame(ui));
        out.textures_delta.clear();
        self.time += DT;
        self.count += 1;
    }
}

impl Studio {
    /// The window as a rehearsal needs it: what a lesson's steps may lean
    /// on that's neither in the design nor in the settings. Objects by
    /// where they are in the design (a copy read from a file numbers them
    /// its own way).
    fn rehearsal_state(&self, lesson: &Value, screen: Vec2) -> Value {
        self.copy_state(&self.ed.doc, self.ws.tool, &self.sel_indices(), lesson, screen)
    }

    /// [`rehearsal_state`], of the design `doc` with `tool` in hand and
    /// `selection` selected: the one in the window, or as it was before
    /// a lesson's first step (for its video: see [`super::unseen`]).
    pub(super) fn copy_state(
        &self,
        doc: &zigzag::document::Document,
        tool: Tool,
        selection: &[usize],
        lesson: &Value,
        screen: Vec2,
    ) -> Value {
        let at = |uid: &usize| doc.shapes.iter().position(|s| s.uid == *uid);
        let open_runs: serde_json::Map<String, Value> = self
            .layout
            .open_runs
            .iter()
            .map(|(g, uids)| (g.clone(), uids.iter().filter_map(at).collect::<Vec<_>>().into()))
            .collect();
        let closed: Vec<usize> =
            self.dock_ui.closed_blocks.iter().filter_map(|id| at(&id.parse().ok()?)).collect();
        serde_json::json!({
            "lesson": lesson,
            "name": doc.name,
            "screen": [screen.x, screen.y],
            "tool": crate::glossary::tool(tool).name,
            "selection": selection,
            "controls": self.lesson_controls(),
            "view": [self.ws.view.center.x, self.ws.view.center.y, self.ws.view.scale],
            "isolated": self.ed.isolated,
            "expanded": self.layout.expanded.iter().collect::<Vec<_>>(),
            "open_runs": open_runs,
            "closed_blocks": closed,
        })
    }

    /// Put back what [`rehearsal_state`] took, on the copy of the design.
    fn rehearsal_restore(&mut self, state: &Value) {
        let n = self.ed.doc.shapes.len();
        let indices = |v: &Value| -> Vec<usize> {
            v.as_array()
                .map(|a| a.iter().filter_map(|i| Some(i.as_u64()? as usize)).filter(|i| *i < n).collect())
                .unwrap_or_default()
        };
        let texts = |v: &Value| -> Vec<String> {
            v.as_array().map(|a| a.iter().filter_map(|s| Some(s.as_str()?.to_string())).collect()).unwrap_or_default()
        };
        if let Some(t) = state["tool"].as_str().and_then(tool_named) {
            self.ws.tool = t;
        }
        self.restore_lesson_controls(&state["controls"]);
        self.ed.isolated = texts(&state["isolated"]);
        self.layout.expanded.extend(texts(&state["expanded"]));
        if let Some(runs) = state["open_runs"].as_object() {
            for (g, of) in runs {
                let uids = indices(of).into_iter().map(|i| self.ed.doc.shapes[i].uid).collect();
                self.layout.open_runs.insert(g.clone(), uids);
            }
        }
        let closed: Vec<String> =
            indices(&state["closed_blocks"]).into_iter().map(|i| self.ed.doc.shapes[i].uid.to_string()).collect();
        self.dock_ui.closed_blocks.extend(closed);
        let selection = indices(&state["selection"]);
        if !selection.is_empty() {
            self.set_selection(&selection);
        }
    }

    /// Whether the lesson an agent asks for with `args` is rehearsed
    /// first: one that would start, from its first step, on the design in
    /// front, with something in it that a rehearsal can carry out.
    fn rehearses(&self, args: &Value) -> bool {
        // (Not in the tests, which have their own; nor where no program
        // can be started; nor while pictures are taken of the window.)
        #[cfg(test)]
        let asked = self.teach.rehearse_with.is_some();
        #[cfg(not(test))]
        let asked = false;
        if !asked
            && (cfg!(test)
                || !crate::platform::PROGRAMS
                || self.egui_ctx.is_none()
                || self.capture.is_some()
                || std::env::var_os("ZIGZAG_NO_REHEARSAL").is_some())
        {
            return false;
        }
        if flag(args, "stop") || self.ed.batching || self.ed.person_choosing || (self.teach.ended && self.agent.running()) {
            return false;
        }
        // Steps that join a lesson started with its first ones: rehearsed
        // behind those, from where the lesson began (see `Origin`).
        if self.joins_from().is_some() {
            return Lesson::with_keys(args, &self.prefs.shortcuts).is_ok_and(|l| !rehearsable(l).0.steps.is_empty());
        }
        // A lesson that goes on from a step put right starts from the
        // window as that step left it (a dialog open, a menu down), which
        // a copy doesn't have. And the design in front is the lesson's.
        let goes_on = !self.teach.asked_anew && (self.teach_goes_on() || self.teach_joins());
        if goes_on || self.teach.split.as_ref().is_some_and(|s| s.teacher_live) {
            return false;
        }
        Lesson::with_keys(args, &self.prefs.shortcuts).is_ok_and(|l| self.teach_check(&l).is_ok() && !rehearsable(l).0.steps.is_empty())
    }

    /// The step a lesson given now would join the open one at, where it
    /// can be rehearsed first: that one is being shown, or has shown what
    /// it had, with more to come; nothing of it failed in the window; and
    /// what it was first rehearsed from is still here.
    fn joins_from(&self) -> Option<usize> {
        let run = self.teach.open.as_ref()?;
        if self.teach.asked_anew || self.teach.origin.is_none() || self.teach.failure().is_some() {
            return None;
        }
        (self.teach_joins() || self.teach_goes_on()).then_some(run.lesson.steps.len())
    }

    /// The folder steps that join the open lesson are rehearsed in: the
    /// one the lesson began from, with the lesson now its steps so far and
    /// `args`'s after them.
    fn rehearsal_join(&self, args: &Value) -> Option<PathBuf> {
        let dir = self.teach.origin.as_ref()?.dir.clone();
        let mut state: Value = serde_json::from_slice(&std::fs::read(dir.join(STATE)).ok()?).ok()?;
        let run = self.teach.open.as_ref()?;
        let mut steps: Vec<Value> = run.lesson.steps.iter().map(|s| s.given.clone()).collect();
        steps.extend(args.get("steps")?.as_array()?.iter().cloned());
        state["lesson"] = serde_json::json!({ "title": run.lesson.title, "steps": steps });
        let _ = std::fs::remove_file(dir.join(RESULT));
        let _ = std::fs::remove_file(dir.join(PICTURE));
        let part = dir.join(format!("{STATE}.{}.part", std::process::id()));
        std::fs::write(&part, state.to_string()).ok()?;
        std::fs::rename(&part, dir.join(STATE)).ok()?;
        Some(dir)
    }

    /// What a rehearsal reads, in a folder of its own: the settings, the
    /// panels and the palettes as they are now, the design, the window.
    fn rehearsal_folder(&self, lesson: &Value, screen: Vec2) -> std::io::Result<PathBuf> {
        self.copy_folder("rehearsal", &self.ed.doc, self.rehearsal_state(lesson, screen))
    }

    /// A folder of its own for a copy of ZigZag no one sees (`kind`: what
    /// it's for), with `doc` for its design and `state` for its window.
    pub(super) fn copy_folder(
        &self,
        kind: &str,
        doc: &zigzag::document::Document,
        state: Value,
    ) -> std::io::Result<PathBuf> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zigzag-{kind}-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let make = std::fs::DirBuilder::new();
        // (The design is the person's: not for others on the computer.)
        #[cfg(unix)]
        let make = {
            use std::os::unix::fs::DirBuilderExt;
            let mut make = make;
            make.mode(0o700);
            make
        };
        make.create(&dir)?;
        let made = (|| {
            let config = dir.join("config");
            std::fs::create_dir(&config)?;
            self.prefs.write(&config.join("settings.json"));
            self.dock.write(&config.join("panels.json"));
            self.palettes.write(&config.join("palettes.json"));
            crate::session::write_copy(doc, &dir.join(DESIGN))?;
            std::fs::write(dir.join(STATE), state.to_string())
        })();
        match made {
            Ok(()) => Ok(dir),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(e)
            }
        }
    }

    /// Start a copy of ZigZag no one sees, on the folder `dir`, for what
    /// `flag` says (a rehearsal, a lesson's video).
    pub(super) fn copy_spawn(&self, flag: &str, dir: &Path) -> std::io::Result<std::process::Child> {
        #[cfg(not(test))]
        let exe = std::env::current_exe()?;
        #[cfg(test)]
        let exe = self.teach.rehearse_with.clone().ok_or_else(|| std::io::Error::other("no app to rehearse with"))?;
        let mut cmd = std::process::Command::new(exe);
        crate::no_console(&mut cmd);
        cmd.arg(flag).arg(dir).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
        // (What it says of itself, if it fails: beside what it read.)
        cmd.stderr(std::fs::File::create(dir.join("log.txt")).map_or_else(|_| std::process::Stdio::null(), Into::into));
        // The fonts downloaded before, for the design's lettering: read
        // where they're kept, since its own folder has none.
        if std::env::var_os("ZIGZAG_FONT_CACHE").is_none()
            && let Some(fonts) = crate::dock::config_file("fonts").filter(|f| f.is_dir())
        {
            cmd.env("ZIGZAG_FONT_CACHE", fonts);
        }
        cmd.spawn()
    }

    /// An agent's `teach`, as it arrives: rehearsed out of sight first, if
    /// it's one that is, its answer waiting on that. Else the call is
    /// handed back, to be answered as it always was.
    pub(crate) fn rehearse_start(&mut self, mut call: crate::mcp::Call, at: Instant) -> Result<(), crate::mcp::Call> {
        // (A lesson from the panel's work agent, which gives none: refused
        // before touching any Teacher draft or in-flight rehearsal.)
        if call.panel
            && let Some(chat) = self.agent_tab()
        {
            if crate::tools::role_refuses(self.agent_role(chat), "teach").is_some() {
                return Err(call);
            }
            // A lesson is shown on the document in front; if the person is
            // looking at another tab, hand the call back to `answer_panel`
            // so it refuses without discarding any existing draft.
            let target = self
                .agent
                .follow
                .and_then(|rec| self.tab_of(rec))
                .unwrap_or(chat);
            if target != self.tabs.active && !flag(&call.args, "stop") {
                return Err(call);
            }
        }
        // The subprocess, the visible lesson and saved replays must all get
        // the same literal clicks. A bad plan is answered by tool_teach.
        match self.expand_drawing(&call.args) {
            Ok(Some(expanded)) => call.args = expanded,
            Ok(None) => {}
            Err(_) => return Err(call),
        }
        // A draft looked at and found right is shown as it was drafted.
        // (Steps that change the open lesson from one of its steps are
        // shown from the design as it was before that step: not one a
        // rehearsal starts from.)
        if call.args.get("from").is_some_and(|v| !v.is_null()) {
            return Err(call);
        }
        let drafted = self.teach.draft.take().and_then(|(source, steps)| {
            (source == self.lesson_source()).then_some(steps)
        });
        // (Its folder goes with it, unless it's shown now.)
        let drafted_dir = self.teach.draft_dir.take();
        if flag(&call.args, "show_draft") {
            // (Rehearsed when it was drafted, and looked at then: it
            // starts at once.)
            if let Some(args) = drafted {
                call.args = args;
                self.teach.told = None;
                self.teach.drew = None;
                self.teach.origin_next = drafted_dir;
            }
            return Err(call);
        }
        // (The drafted steps given again as they were, where `show_draft`
        // was meant: shown as that would, at once — preserving `"more"` so
        // follow-up steps can still stream in.)
        if let Some(args) = &drafted
            && !flag(&call.args, "draft")
        {
            let mut given = call.args.clone();
            if let Some(o) = given.as_object_mut() {
                o.remove("more");
            }
            if given == *args {
                self.teach.told = None;
                self.teach.drew = None;
                self.teach.origin_next = drafted_dir;
                return Err(call);
            }
        }
        let draft = flag(&call.args, "draft");
        // (Asked again, or told to stop, while one is rehearsed: that one
        // is dropped, its agent told so.)
        if let Some(mut old) = self.teach.rehearsal.take()
            && let Some(p) = old.parked.take()
        {
            self.rehearsal_said(p, crate::mcp::ToolResult::error("Asked again before the lesson was shown: that one wasn't."));
        }
        // (A draft is of a lesson before it begins, where one can be
        // rehearsed: else `teach` says it can't be made.)
        if !self.rehearses(&call.args) || (draft && self.joins_from().is_some()) {
            return Err(call);
        }
        let screen = self.egui_ctx.as_ref().map(|c| c.content_rect().size()).unwrap_or(Vec2::new(1400.0, 900.0));
        let join = self.joins_from();
        let whole = if join.is_none() { self.whole_drawing(&call.args) } else { None };
        let dir = match join {
            Some(_) => self.rehearsal_join(&call.args),
            // (Its rehearsal says nothing of more to come: it's played to
            // the end of what there is.)
            None => {
                let mut lesson = call.args.clone();
                if let Some(o) = lesson.as_object_mut() {
                    o.remove("more");
                    o.remove("draft");
                }
                if let Some(all) = &whole {
                    lesson["steps"] = Value::Array(all.clone());
                }
                self.rehearsal_folder(&lesson, screen).ok()
            }
        };
        let Some(dir) = dir else {
            return Err(call);
        };
        let child = self.copy_spawn(FLAG, &dir);
        let Ok(child) = child else {
            if join.is_none() {
                let _ = std::fs::remove_dir_all(&dir);
            }
            return Err(call);
        };
        // (Steps that join a lesson being shown are rehearsed behind it:
        // nothing waits on them that the person would see.)
        if join.is_none() {
            self.ws.status = preparing().to_string();
            // (A lesson of its own: what it draws is what's not there now.)
            self.teach.told = Some(self.drawn());
            self.teach.drew = None;
        }
        self.teach.rehearsal = Some(Rehearsal {
            child,
            source: join.is_none().then(|| self.lesson_source()),
            dir: Some(dir),
            began: Instant::now(),
            parked: Some(Parked { call, at }),
            report: None,
            join,
            draft,
            whole: whole.is_some(),
        });
        Ok(())
    }

    /// Each tick of the app: a rehearsal that's done is acted on. A step
    /// that couldn't be shown is said to the agent, and nothing is shown;
    /// anything else (it passed, it couldn't be made, it took too long)
    /// and the lesson starts in the window.
    pub(crate) fn rehearse_poll(&mut self, ctx: &egui::Context) {
        let Some(r) = self.teach.rehearsal.as_mut() else { return };
        if r.report.is_none() {
            match r.child.try_wait() {
                Ok(None) if r.began.elapsed() < GIVE_UP => {
                    ctx.request_repaint_after(Duration::from_millis(50));
                    return;
                }
                Ok(Some(status)) if status.success() => {
                    let read = r
                        .dir
                        .as_ref()
                        .and_then(|d| std::fs::read(d.join(RESULT)).ok())
                        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                        .and_then(|v| Report::from_json(&v));
                    r.report = Some(read);
                }
                _ => r.report = Some(None),
            }
        }
        // (Not into a drag or a dialog of the person's: when it's done.
        // Nor, a lesson of its own, into a step of the one being shown;
        // steps that join that one do, at its end.)
        let joining = r.join.is_some();
        // If the user switched tabs briefly while `more` steps were rehearsing
        // for an open lesson, wait for them to return (until near deadline)
        // instead of permanently aborting the rest of the lesson.
        let away_waiting = joining
            && self.teach.away
            && self.teach.open.is_some()
            && r.parked
                .as_ref()
                .is_some_and(|p| Instant::now() + Duration::from_secs(15) < p.call.deadline);
        if self.mid_gesture_own() || away_waiting || (!joining && self.teach.busy()) {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        let Some(mut r) = self.teach.rehearsal.take() else { return };
        let report = r.report.take().flatten();
        let Some(p) = r.parked.take() else { return };
        let join = r.join;
        let draft = r.draft;
        let whole = r.whole;
        let source = r.source.take();
        let look = report.as_ref().zip(r.dir.as_ref()).and_then(|(rep, dir)| {
            Some(Look { png: std::fs::read(dir.join(PICTURE)).ok()?, drawn: rep.drawn.clone(), whole: false })
        });
        // (The folder of a lesson that starts is kept while it's open, for
        // the steps that join it.)
        let dir = if join.is_none() { r.dir.take() } else { None };
        drop(r);
        if self.ws.status == preparing() {
            self.ws.status.clear();
        }
        let drop_dir = |dir: Option<PathBuf>| {
            if let Some(dir) = dir {
                let _ = std::fs::remove_dir_all(dir);
            }
        };
        if Instant::now() > p.call.deadline {
            drop_dir(dir);
            return;
        }
        if p.call.panel
            && (self.agent_tab().is_none()
                || crate::agent::run_ended_at().is_some_and(|ended| p.call.sent() <= ended))
        {
            let _ = p.call.reply.send(crate::mcp::ToolResult::error("That turn has ended."));
            drop_dir(dir);
            return;
        }
        if source.is_some_and(|before| before != self.lesson_source()) {
            drop_dir(dir);
            self.rehearsal_said(p, crate::mcp::ToolResult::error(
                "The document, selection or tool changed during rehearsal. Nothing was shown. Read get_design and gui_guide screen again before preparing the lesson."
            ));
            return;
        }
        // The lesson these steps were to join is gone, or stopped, while
        // they were rehearsed.
        if join.is_some() && self.joins_from() != join {
            let result = match self.teach.untold.take().filter(|_| self.teach.failure().is_some()) {
                Some(why) => crate::mcp::ToolResult::error(format!(
                    "{why} The lesson stopped there, after your last call was answered, with the steps before it done and what that step had done so far undone. The steps you've just given weren't taken. Call teach again with the steps from that one on: it put right, then the ones that follow it (these among them)."
                )),
                None => crate::mcp::ToolResult::text(
                    "The lesson these steps were to join is no longer open (the person closed it, or it was started again): they weren't shown. Don't call teach again unless the person asks.",
                ),
            };
            self.rehearsal_said(p, result);
            ctx.request_repaint();
            return;
        }
        self.teach.rehearsed = report.clone();
        if draft {
            // (Kept for the lesson if it's shown as drafted: how each step
            // left the design is in it.)
            self.teach.draft_dir = dir.map(|dir| Origin { dir });
            let result = self.draft_said(&p.call.args, report.as_ref(), look);
            self.rehearsal_said(p, result);
            ctx.request_repaint();
            return;
        }
        if whole {
            self.whole_tested(p, report, look, dir);
            ctx.request_repaint();
            return;
        }
        let from = join.unwrap_or(0);
        let given = p.call.args.get("steps").and_then(Value::as_array).map_or(0, Vec::len);
        // (A step before the ones given that fails behind them isn't
        // theirs: the window showed it, or is showing it.)
        let failed = report.as_ref().filter(|r| r.shown >= from).and_then(|r| Some((r.failed.clone()?, r.shown - from)));
        match failed {
            // (The same step, for the same reason, a second time running:
            // the copy may be wrong about the window. Shown.)
            Some((why, good)) if self.teach.rehearsal_failed.as_deref() != Some(why.as_str()) && good < given => {
                self.teach.drew = None;
                self.teach.rehearsal_failed = Some(why.clone());
                // The steps before it can be shown, and are, now: the
                // person isn't kept waiting for the one that's wrong.
                let shown = good > 0 && {
                    let mut part = p.call.args.clone();
                    if let Some(steps) = part.get_mut("steps").and_then(Value::as_array_mut) {
                        steps.truncate(good);
                    }
                    part["more"] = true.into();
                    let started = self.answer_call("teach", &part, p.call.panel);
                    let ok = !started.is_error && self.teach.is_open();
                    if ok {
                        if let Some(run) = &mut self.teach.open {
                            run.from_panel = p.call.panel;
                        }
                        if let Some(dir) = dir.clone() {
                            self.teach.origin = Some(Origin { dir });
                        }
                    }
                    ok
                };
                let result = crate::mcp::ToolResult::error(if shown {
                    format!(
                        "{why} That was found rehearsing the steps out of sight, on a copy of the design. {} before it can be shown, and {} being shown to the person now. Call teach again with only the steps from step {} on, that one put right (not the steps before it): they join the lesson where these end.",
                        if good == 1 { format!("Step {}", from + 1) } else { format!("Steps {} to {}", from + 1, from + good) },
                        if good == 1 { "is" } else { "are" },
                        from + good + 1,
                    )
                } else if join.is_some() {
                    format!(
                        "{why} That was found rehearsing the steps out of sight, on a copy of the design, behind the ones the person is being shown: none of the steps you've just given was taken. Put that step right and call teach again with these steps (not the ones before them)."
                    )
                } else {
                    format!(
                        "{why} That was found rehearsing the lesson out of sight, on a copy of the design: none of it has been shown to the person, and their design and window are as they were. Put that step right and call teach again with the whole lesson (not only the steps from there)."
                    )
                });
                if !shown && let Some(dir) = dir {
                    let _ = std::fs::remove_dir_all(dir);
                }
                self.rehearsal_said(p, result);
            }
            _ => {
                self.teach.drew = look;
                self.teach.rehearsal_failed = None;
                self.teach_after_rehearsal(p, dir);
            }
        }
        ctx.request_repaint();
    }

    /// The whole of a picture has been tried out of sight: its first steps,
    /// the ones given, are shown if all of it can be.
    fn whole_tested(&mut self, p: Parked, report: Option<Report>, look: Option<Look>, dir: Option<PathBuf>) {
        if let Some(why) = report.as_ref().and_then(|r| r.failed.clone()) {
            if let Some(dir) = dir {
                let _ = std::fs::remove_dir_all(dir);
            }
            self.rehearsal_said(p, crate::mcp::ToolResult::error(format!(
                "{why} That was found trying the whole picture out of sight, on a copy of the design: none of it has been shown to the person. Call reference_shapes again with a lower `most` or fewer `colors` for a simpler drawing, or teach that part with steps of your own."
            )));
            return;
        }
        // (The folder's lesson is the steps as given from now on: what
        // joins them is tried after them, and Next finds how each ends.)
        if let Some(dir) = &dir
            && let Some(mut state) = std::fs::read(dir.join(STATE)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        {
            state["lesson"]["steps"] = p.call.args["steps"].clone();
            let _ = std::fs::write(dir.join(STATE), state.to_string());
        }
        self.teach.drew = look.map(|l| Look { whole: true, ..l });
        self.teach.rehearsal_failed = None;
        self.teach_after_rehearsal(p, dir);
    }

    fn rehearsal_said(&mut self, p: Parked, result: crate::mcp::ToolResult) {
        self.mcp_ui.note(&p.call.name, &p.call.args, p.at, &result);
        self.log_call(&p.call.name, &p.call.args, p.at, &result);
        let _ = p.call.reply.send(result);
    }

    /// The lesson itself, its rehearsal over: started as the call would
    /// have started it (see `handle_mcp`), unless the call is no longer
    /// waited for.
    fn teach_after_rehearsal(&mut self, p: Parked, dir: Option<PathBuf>) {
        let Parked { call, at } = p;
        // (The folder goes unless the lesson starts from it.)
        let drop_dir = |dir: Option<PathBuf>| {
            if let Some(dir) = dir {
                let _ = std::fs::remove_dir_all(dir);
            }
        };
        if Instant::now() > call.deadline {
            drop_dir(dir);
            return;
        }
        if call.panel
            && (self.agent_tab().is_none() || crate::agent::run_ended_at().is_some_and(|ended| call.sent() <= ended))
        {
            let _ = call.reply.send(crate::mcp::ToolResult::error("That turn has ended."));
            drop_dir(dir);
            return;
        }
        let result = self.answer_call(&call.name, &call.args, call.panel);
        if !result.is_error && self.teach.is_open() {
            if let Some(run) = &mut self.teach.open {
                run.from_panel = call.panel;
            }
            if let Some(dir) = dir {
                self.teach.origin = Some(Origin { dir });
            } else {
                // Rehearsal timed out or failed before starting: don't
                // immediately spawn a duplicate `Ahead` rehearsal for it.
                self.teach.ahead_tried = true;
            }
            // (With more steps to come it's answered now: they're written
            // while these are shown.)
            if !more_follows(&call.args) {
                self.teach.parked = Some(Parked { call, at });
                return;
            }
        } else {
            drop_dir(dir);
        }
        let result = self.with_look(result, false);
        self.rehearsal_said(Parked { call, at }, result);
    }

    /// An answer to steps that are being shown, or (`last`) to a lesson
    /// that's been shown to its end, with a picture of what they leave on
    /// the canvas (from their rehearsal) for the agent to look at: only
    /// where they drew, moved or resized something since it last knew
    /// what was there. Else the answer is as it was: a picture that says
    /// nothing new is only time taken.
    pub(crate) fn with_look(&mut self, mut result: crate::mcp::ToolResult, last: bool) -> crate::mcp::ToolResult {
        let look = self.teach.drew.take();
        let before = self.teach.told.take();
        let (Some(look), Some(before)) = (look, before) else {
            return result;
        };
        if result.is_error {
            self.teach.told = Some(before);
            return result;
        }
        if let Some(run) = &self.teach.open
            && let Some(note) = self.drawing_note(run.lesson.steps.iter().map(|s| &s.given), &look.drawn)
        {
            result.content.push(crate::mcp::Content::Text(note));
        }
        if look.redrawn(&before) {
            let (new, picture) = look.content(&before);
            result.content.push(crate::mcp::Content::Text(if look.whole {
                format!(
                    "The picture is the whole drawing as its parts will leave it (all of it was tried out of sight, and can be drawn).{new} Compare it with the original while the first parts are shown: give what's wrong or missing a step of your own with the last captions. Now write the next captions."
                )
            } else if last {
                format!(
                    "The picture is the drawing as the lesson leaves it.{new} Look at it before you answer: if something that was drawn is plainly wrong (not where it belongs, or not reading as what it's meant to be), say so, and show how to put it right in a short lesson of its own; if it's as it should be, go on as said."
                )
            } else {
                format!(
                    "The picture is the drawing as these steps leave it (they were carried out out of sight first, on a copy).{new} Look at it before you write the next steps: if something you drew isn't where it belongs, or doesn't read as what it's meant to be, put it right in the steps that follow, as a teacher would (select it and move, resize or redraw it, and say why), then go on."
                )
            }));
            result.content.push(picture);
        }
        self.teach.told = (!last).then_some(look.drawn);
        result
    }

    /// What a draft's agent is told: how it went, and what it looks like.
    fn draft_said(&mut self, args: &Value, report: Option<&Report>, look: Option<Look>) -> crate::mcp::ToolResult {
        use crate::mcp::ToolResult;
        let Some(report) = report else {
            return ToolResult::error(
                "The draft couldn't be made (the copy of ZigZag that carries it out didn't run). Call teach with the steps themselves, without `draft`.",
            );
        };
        if let Some(why) = &report.failed {
            return ToolResult::error(format!(
                "{why} That was found drafting the lesson out of sight, on a copy of the design: none of it has been shown to the person. Put that step right and call teach with `draft` and the whole lesson again."
            ));
        }
        if let Some(why) = &report.stopped
            && args["steps"].as_array().is_some_and(|steps| steps.iter().skip(report.shown).any(|s| s["_drawing_part"].is_number()))
        {
            return ToolResult::error(format!("The picture draft stopped after {} steps ({why}). Not all reference parts were checked. Nothing was shown. Retry the complete draft or teach the drawing in smaller sections.",report.shown));
        }
        let mut kept = args.clone();
        if let Some(o) = kept.as_object_mut() {
            o.remove("draft");
            o.remove("more");
        }
        self.teach.draft = Some((self.lesson_source(), kept));
        let how = match &report.stopped {
            Some(why) => format!(
                "Drafted out of sight, on a copy of the design, as far as step {} of {}: {why}. Nothing has been shown to the person yet.",
                report.shown, report.steps
            ),
            None => format!(
                "Drafted out of sight, on a copy of the design: {} can be carried out, and nothing has been shown to the person yet.",
                if report.steps == 1 { "its one step".to_string() } else { format!("all {} steps", report.steps) }
            ),
        };
        let Some(look) = look else {
            return ToolResult::text(format!(
                "{how} No picture of it could be made. Call teach with {{\"show_draft\": true}} to show it as drafted."
            ));
        };
        let (new, picture) = look.content(&self.drawn());
        let mut result = ToolResult::text(format!(
            "{how} The picture is the drawing the steps leave on the canvas (its shapes in their thread colors).{new} Look at it as the person will: is each part where it belongs and the size it should be, does it sit against the parts it belongs to (a wheel under the body, a handle on the cup), and does the whole read as what it's meant to be? If it does, call teach with {{\"show_draft\": true}} and nothing else (not the steps again: they're kept, and writing them out is time the person waits): the lesson starts at once, as drafted. If a part is wrong, correct those steps (their coordinates, their order) and call teach with `draft` and the whole lesson again. Check every part against the original picture, especially small highlights, repeated parts, and thin lines. Correct incomplete drawings before showing them."
        ));
        if let Some(note) = self.drawing_note(args["steps"].as_array().into_iter().flatten(), &look.drawn) {
            result.content.push(crate::mcp::Content::Text(note));
        }
        result.content.push(picture);
        result
    }

    /// The design's objects, each with its place (see [`Drawn`]).
    pub(crate) fn drawn(&self) -> Vec<Drawn> {
        (0..self.ed.doc.shapes.len())
            .map(|i| {
                let s = &self.ed.doc.shapes[i];
                let b = shape_bounds(s);
                let [r, g, bl] = s.color;
                Drawn {
                    name: self.ed.names.get(i).cloned().unwrap_or_default(),
                    kind: crate::widgets::kind_name(s.params.kind.unwrap_or(zigzag::params::Kind::Fill)).to_string(),
                    color: format!("#{r:02x}{g:02x}{bl:02x}"),
                    x: ((b.min.x / 10.0).round(), (b.max.x / 10.0).round()),
                    y: ((b.min.y / 10.0).round(), (b.max.y / 10.0).round()),
                }
            })
            .collect()
    }

    /// A picture of the design for an agent to judge a drawing by: its
    /// shapes as drawn, in their thread colors, and small. (Where each
    /// part is and how large is all that's asked of it; every stitch at
    /// full size would be longer in the making and in the reading.)
    pub(crate) fn picture(&mut self) -> Option<Vec<u8>> {
        let r = self.tool_render(&serde_json::json!({ "width_px": 512, "show_jumps": false, "artwork": true })).ok()?;
        r.content.into_iter().find_map(|c| match c {
            crate::mcp::Content::Image(png) => Some(png),
            _ => None,
        })
    }
}

fn preparing() -> &'static str {
    tr("Preparing the lesson…")
}

/// A lesson being rehearsed: the copy of ZigZag at it, the folder it was
/// given, and the call that waits to hear.
pub(crate) struct Rehearsal {
    source: Option<Source>,
    child: std::process::Child,
    /// Its folder, while it's this rehearsal's to clear away.
    dir: Option<PathBuf>,
    began: Instant,
    parked: Option<Parked>,
    /// How it went, once it's over (`None` inside: it couldn't be made).
    report: Option<Option<Report>>,
    /// Steps that join the open lesson, at this step of it: rehearsed in
    /// that lesson's own folder (see [`Origin`]), behind its steps so far.
    join: Option<usize>,
    /// A draft: carried out here and looked at, and not shown.
    draft: bool,
    /// The whole of a picture whose first steps were given: none of them
    /// is shown unless all of it can be.
    whole: bool,
}

impl Rehearsal {
    pub(super) fn is_joining(&self) -> bool {
        self.join.is_some()
    }
}

impl Studio {
    /// Cancel any in-flight joining rehearsal and notify its parked MCP caller
    /// so the agent doesn't hang waiting on a dropped channel.
    pub(super) fn cancel_joining_rehearsal(&mut self) {
        if self.teach.rehearsal.as_ref().is_some_and(|r| r.is_joining())
            && let Some(mut old) = self.teach.rehearsal.take()
            && let Some(p) = old.parked.take()
        {
            self.rehearsal_said(
                p,
                crate::mcp::ToolResult::text("The lesson ended before those steps were shown."),
            );
        }
    }
}

impl Drop for Rehearsal {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // (Kept to look at, when asked. A lesson's own folder is the
        // lesson's to clear away.)
        if self.join.is_none()
            && std::env::var_os("ZIGZAG_REHEARSAL_KEEP").is_none()
            && let Some(dir) = &self.dir
        {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

impl Studio {
    /// In a rehearsing copy, at the end of step `k`: how it left the
    /// design (`step-k.svg`), with the tool, the selection, the view and
    /// what it left open (`step-k.json`).
    pub(super) fn rehearsal_keep_step(&self, k: usize) {
        let Some(dir) = DIR.get() else { return };
        if crate::session::write_copy(&self.ed.doc, &dir.join(format!("step-{k}.svg"))).is_err() {
            return;
        }
        let state = serde_json::json!({
            "tool": crate::glossary::tool(self.ws.tool).name,
            "selection": self.sel_indices(),
            "controls": self.lesson_controls(),
            "view": [self.ws.view.center.x, self.ws.view.center.y, self.ws.view.scale],
            "open": self.teach_left_open(),
        });
        let part = dir.join(format!("step-{k}.json.{}.part", std::process::id()));
        if std::fs::write(&part, state.to_string()).is_ok() {
            let _ = std::fs::rename(&part, dir.join(format!("step-{k}.json")));
        }
    }

    /// Next, pressed while the open lesson's step is shown: the design put
    /// as its rehearsal left it at that step's end, at once, and on to
    /// the step after. False where that can't be known to be how the step
    /// ends here (it wasn't rehearsed, it was given otherwise, the design
    /// it starts from isn't the one rehearsed, or it leaves something
    /// open for the next step): the step is then hurried through instead.
    pub(crate) fn teach_skip_step(&mut self) -> bool {
        let Some(run) = &self.teach.open else { return false };
        if self.teach.away || self.teach.film.is_some() || run.rec != self.session.rec || !matches!(run.state, State::Acting(_)) {
            return false;
        }
        // Shown through in the window before (Back or Replay since), from
        // the same design: as it ended then.
        if let Some(e) = run.ended_from_here() {
            let (after, view) = (e.after.clone(), e.view);
            self.teach_jump_to_end(&after, Some(view));
            return true;
        }
        // (The lesson's rehearsal; or the one going on behind it, once it's
        // past this step: each step's end is written as it's reached.)
        let Some(dir) = self.rehearsed_dir() else { return false };
        let k = run.at;
        let read = |name: &str| -> Option<Value> { serde_json::from_slice(&std::fs::read(dir.join(name)).ok()?).ok() };
        // The step as it was rehearsed.
        let Some(state) = read(STATE) else { return false };
        let Some(given) = run.lesson.steps.get(k).map(|s| &s.given) else { return false };
        if state["lesson"]["steps"].get(k) != Some(given) {
            return false;
        }
        let Some(end) = read(&format!("step-{k}.json")) else { return false };
        if end["open"].as_str().is_some_and(|o| !o.trim().is_empty()) {
            return false;
        }
        // From the same design: the one before this step, read back as
        // the copy read it, against the copy's own.
        let Some((_, snapshot)) = run.before.iter().find(|(s, _)| *s == k) else { return false };
        let initial = if k == 0 { state } else {
            let Some(previous) = read(&format!("step-{}.json", k - 1)) else { return false };
            previous
        };
        if initial["selection"] != serde_json::json!(snapshot.indices())
            || initial["tool"] != crate::glossary::tool(snapshot.tool).name
            || initial["controls"] != snapshot.controls
        {
            return false;
        }
        let before = &snapshot.doc;
        let name = before.name.clone();
        let (here, there) = (dir.join("check.svg"), if k == 0 { dir.join(DESIGN) } else { dir.join(format!("step-{}.svg", k - 1)) });
        let same = crate::session::write_copy(before, &here).is_ok()
            && match (crate::session::read_copy(&here, &name), crate::session::read_copy(&there, &name)) {
                (Ok(a), Ok(b)) => alike(&a, &b),
                _ => false,
            };
        let _ = std::fs::remove_file(&here);
        if !same {
            return false;
        }
        let Ok(doc) = crate::session::read_copy(&dir.join(format!("step-{k}.svg")), &name) else { return false };
        let n = doc.shapes.len();
        let selected: Vec<usize> = end["selection"]
            .as_array()
            .map(|a| a.iter().filter_map(|i| Some(i.as_u64()? as usize)).filter(|&i| i < n).map(|i| doc.shapes[i].uid).collect())
            .unwrap_or_default();
        let tool = end["tool"].as_str().and_then(tool_named).unwrap_or(self.ws.tool);
        let after = Before { key: lesson_key(&doc), doc, tool, selected, controls: end["controls"].clone() };
        let view = end["view"].as_array().and_then(|v| {
            let (x, y, scale) = (v.first()?.as_f64()?, v.get(1)?.as_f64()?, v.get(2)?.as_f64()?);
            (scale > 0.0).then(|| crate::canvas::View { center: P::new(x, y), scale: scale as f32 })
        });
        self.teach_jump_to_end(&after, view);
        true
    }

    /// Where the open lesson's steps were rehearsed: its own rehearsal, or
    /// the one still going on behind it.
    fn rehearsed_dir(&self) -> Option<PathBuf> {
        self.teach.origin.as_ref().map(|o| o.dir.clone()).or_else(|| self.teach.ahead.as_ref()?.dir.clone())
    }

    /// The step being shown put as it ends (`after`, the view `view`), at
    /// once, and on to the step after it.
    fn teach_jump_to_end(&mut self, after: &Before, view: Option<crate::canvas::View>) {
        // What's half done let go of (a press, a menu down, the picker
        // open), and the design as the step leaves it.
        let Some(mut r) = self.teach.open.take() else { return };
        let k = r.at;
        let now = self.teach.clock;
        r.let_go(now);
        self.teach_side(true);
        self.teach_restore(after);
        if let Some(v) = view {
            self.ws.view = v;
            self.fit_pending = false;
        }
        let steps = r.lesson.steps.len();
        r.took.resize(steps, 0.0);
        r.took[k] = now - r.began;
        r.nothing.resize(steps, false);
        r.at = k + 1;
        r.rush = false;
        r.frozen = false;
        r.mark = None;
        r.tip = None;
        r.folds = None;
        let done = r.at >= steps;
        if done {
            r.state = State::Done;
            if let Some(to) = r.own_view.take()
                && self.teach.split.is_none()
            {
                r.view_back = Some((self.ws.view, to, now));
            }
        } else {
            r.state = State::Gap(now);
        }
        let at = r.at;
        self.teach.open = Some(r);
        if done {
            self.teach_on_shown(at, steps);
        }
    }
}

/// Whether two designs are the same one, but for where clicks put their
/// points: the copy's view isn't the window's to the pixel, so a point a
/// step clicks lands a little apart in each. Same shapes in the same
/// order, threads and settings, each point within 0.3 mm.
fn alike(a: &zigzag::document::Document, b: &zigzag::document::Document) -> bool {
    use zigzag::svg::Geometry;
    let near = |p: &[P], q: &[P]| p.len() == q.len() && p.iter().zip(q).all(|(p, q)| p.dist(*q) <= 3.0);
    a.settings == b.settings && a.shapes.len() == b.shapes.len()
        && a.shapes.iter().zip(&b.shapes).all(|(x, y)| {
            x.color == y.color
                && x.groups == y.groups
                && x.satin_guides == y.satin_guides
                && x.stitches.as_ref().map(|s| s.key()) == y.stitches.as_ref().map(|s| s.key())
                && format!("{:?}", x.params) == format!("{:?}", y.params)
                && match (&x.geometry, &y.geometry) {
                    (Geometry::Fill { rings: r, .. }, Geometry::Fill { rings: s, .. }) => {
                        r.len() == s.len() && r.iter().zip(s).all(|(r, s)| near(r, s))
                    }
                    (Geometry::Stroke { lines: l, .. }, Geometry::Stroke { lines: m, .. }) => {
                        l.len() == m.len() && l.iter().zip(m).all(|((l, c), (m, d))| c == d && near(l, m))
                    }
                    _ => false,
                }
        })
}

/// A lesson that's open without a rehearsal of its own (opened again from
/// its card, or shown at once), rehearsed out of sight while it plays: its
/// folder becomes the lesson's own once it's done, so that Next can go
/// straight to the end of each step.
pub(crate) struct Ahead {
    child: std::process::Child,
    dir: Option<PathBuf>,
    began: Instant,
}

impl Drop for Ahead {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(dir) = &self.dir
            && std::env::var_os("ZIGZAG_REHEARSAL_KEEP").is_none()
        {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

impl Studio {
    /// Each tick: the open lesson rehearsed behind it where it had no
    /// rehearsal (once), and that rehearsal taken as its own when it's
    /// done.
    pub(crate) fn rehearse_ahead(&mut self) {
        let open = self.teach.is_open();
        // A step hurried on by Next, that the rehearsal behind it has now
        // reached: straight to its end, as Next does where it's known.
        if let Some(run) = &self.teach.open
            && run.rush
            && matches!(run.state, State::Acting(_))
            && self.teach.skip_tried != Some(run.at)
            && self.rehearsed_dir().is_some_and(|d| d.join(format!("step-{}.json", run.at)).exists())
        {
            self.teach.skip_tried = Some(run.at);
            self.teach_skip_step();
        }
        let open = open && self.teach.is_open();
        if let Some(a) = &mut self.teach.ahead {
            match a.child.try_wait() {
                Ok(None) if open && a.began.elapsed() < GIVE_UP => {
                    if let Some(ctx) = &self.egui_ctx {
                        ctx.request_repaint_after(Duration::from_millis(200));
                    }
                }
                Ok(Some(status)) if status.success() && open && self.teach.origin.is_none() => {
                    let mut a = self.teach.ahead.take().unwrap();
                    if let Some(dir) = a.dir.take() {
                        self.teach.origin = Some(Origin { dir });
                    }
                }
                _ => self.teach.ahead = None,
            }
            return;
        }
        if self.teach.ahead_tried || self.teach.origin.is_some() || self.teach.rehearsal.is_some() || self.teach.film.is_some() || on() {
            return;
        }
        let Some(run) = &self.teach.open else { return };
        #[cfg(test)]
        let asked = self.teach.rehearse_with.is_some();
        #[cfg(not(test))]
        let asked = false;
        if !asked
            && (cfg!(test)
                || !crate::platform::PROGRAMS
                || self.egui_ctx.is_none()
                || self.capture.is_some()
                || std::env::var_os("ZIGZAG_NO_REHEARSAL").is_some())
        {
            return;
        }
        // Only rehearse ahead when every step has its original JSON and is rehearsable.
        if run.lesson.steps.is_empty()
            || run.lesson.steps.iter().any(|s| !s.given.is_object())
            || rehearsable(run.lesson.clone()).0.steps.is_empty()
        {
            self.teach.ahead_tried = true;
            return;
        }
        // (Once a lesson: what it gets, it gets.)
        let Some(start) = run.before.iter().find(|(k, _)| *k == 0).map(|(_, b)| b.clone()).or_else(|| run.start.clone()) else {
            return;
        };
        let lesson = serde_json::json!({
            "title": run.lesson.title,
            "steps": run.lesson.steps.iter().map(|s| s.given.clone()).collect::<Vec<_>>(),
        });
        self.teach.ahead_tried = true;
        let selection: Vec<usize> =
            start.selected.iter().filter_map(|u| start.doc.shapes.iter().position(|s| s.uid == *u)).collect();
        let screen = self.egui_ctx.as_ref().map(|c| c.content_rect().size()).unwrap_or(Vec2::new(1400.0, 900.0));
        let mut state = self.copy_state(&start.doc, start.tool, &selection, &lesson, screen);
        state["controls"] = start.controls.clone();
        let Ok(dir) = self.copy_folder("rehearsal", &start.doc, state) else { return };
        match self.copy_spawn(FLAG, &dir) {
            Ok(child) => self.teach.ahead = Some(Ahead { child, dir: Some(dir), began: Instant::now() }),
            Err(_) => {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }
}

/// What the open lesson was first rehearsed from: the folder with the
/// design, the settings and the window as they were before its first
/// step. Kept while the lesson is open, so that steps which join it are
/// rehearsed as they'll be shown, after the steps before them.
pub(crate) struct Origin {
    pub(super) dir: PathBuf,
}

impl Drop for Origin {
    fn drop(&mut self) {
        if std::env::var_os("ZIGZAG_REHEARSAL_KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// The copy's whole run: `dir` is the folder it was started with. What it
/// found is left there for the ZigZag that started it.
pub fn run(dir: &Path) -> i32 {
    begin(dir);
    match rehearse_in(dir) {
        Ok(report) => {
            let part = dir.join("result.part");
            let wrote = std::fs::write(&part, report.to_json().to_string()).and_then(|()| std::fs::rename(&part, dir.join(RESULT)));
            if wrote.is_ok() { 0 } else { 4 }
        }
        Err(e) => {
            eprintln!("rehearsal: {e}");
            3
        }
    }
}

/// This ZigZag is a copy no one sees, from here on, started with `dir`:
/// what it keeps, it keeps there.
pub(super) fn begin(dir: &Path) {
    ON.store(true, Ordering::Relaxed);
    let _ = DIR.set(dir.to_path_buf());
}

fn rehearse_in(dir: &Path) -> Result<Report, String> {
    let c = copy_in(dir)?;
    let (mut s, ctx) = (c.studio, c.ctx);
    let mut report = play(&mut s, &ctx, c.screen, c.lesson, c.view, LIMIT);
    // What the steps left on the canvas, for the agent to look at: a
    // picture of it, and each object's place. (Both are of the shapes as
    // drawn, so neither waits for the stitches to be planned.)
    if report.shown > 0 {
        report.drawn = s.drawn();
        if let Some(png) = s.picture() {
            let part = dir.join("picture.part");
            let _ = std::fs::write(&part, png).and_then(|()| std::fs::rename(&part, dir.join(PICTURE)));
        }
    }
    Ok(report)
}

/// A ZigZag with no window, set up from the folder it was started with.
pub(super) struct Copy {
    pub studio: Studio,
    pub ctx: egui::Context,
    pub lesson: Lesson,
    pub screen: Vec2,
    pub view: Option<crate::canvas::View>,
    /// All that the folder says of the window (see [`Studio::copy_state`]).
    #[cfg_attr(not(feature = "wgpu"), allow(dead_code))]
    pub state: Value,
}

/// The design, the settings and the window as they were written to `dir`.
pub(super) fn copy_in(dir: &Path) -> Result<Copy, String> {
    let state = std::fs::read(dir.join(STATE)).map_err(|e| e.to_string())?;
    let state: Value = serde_json::from_slice(&state).map_err(|e| e.to_string())?;
    // The fonts, as at any launch (the system's are found on a thread of
    // their own, and waited for by the first lettering that needs them).
    crate::fonts::use_kept_fonts();
    std::thread::spawn(|| {
        zigzag::svg::fontdb();
    });
    let mut s = Studio::with_file(None, None);
    s.dock = crate::dock::DockState::load();
    s.palettes = crate::palettes::Palettes::load();
    s.prefs = crate::settings::Prefs::load();
    // (In the person's language: a lesson names what's on screen by it.)
    crate::language::apply(s.prefs.language.as_deref());
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    ctx.add_plugin(crate::popup_order::PopupsOnTop);
    crate::ui_scale::install(&ctx, s.prefs.ui_size);
    s.egui_ctx = Some(ctx.clone());
    s.apply_prefs();
    s.dock.without_agent = !s.ai();
    let name = state["name"].as_str().unwrap_or("untitled");
    let doc = crate::session::read_copy(&dir.join(DESIGN), name).map_err(|e| format!("{e:#}"))?;
    s.set_document(doc);
    s.rehearsal_restore(&state);
    let lesson = Lesson::read(&state["lesson"], &s.prefs.shortcuts)?;
    let number = |v: &Value| v.as_f64();
    let screen = match state["screen"].as_array().map(Vec::as_slice) {
        Some([w, h]) => Vec2::new(number(w).unwrap_or(1400.0) as f32, number(h).unwrap_or(900.0) as f32),
        _ => Vec2::new(1400.0, 900.0),
    };
    let view = match state["view"].as_array().map(Vec::as_slice) {
        Some([x, y, scale]) => match (number(x), number(y), number(scale)) {
            (Some(x), Some(y), Some(scale)) if scale > 0.0 => {
                Some(crate::canvas::View { center: P::new(x, y), scale: scale as f32 })
            }
            _ => None,
        },
        _ => None,
    };
    Ok(Copy { studio: s, ctx, lesson, screen, view, state })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The lesson played on to its end.
    fn play_on(h: &mut egui_kittest::Harness<'_, Studio>) {
        for _ in 0..8000 {
            h.step();
            let t = &h.state().teach;
            if t.finished() || t.failure().is_some() || !t.is_open() {
                break;
            }
        }
    }

    fn studio(file: &str) -> (Studio, egui::Context) {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples").join(file);
        (Studio::with_file(Some(path), None), egui::Context::default())
    }

    fn rehearse(s: &mut Studio, ctx: &egui::Context, lesson: Value) -> Report {
        let lesson = Lesson::parse(&lesson).unwrap();
        play(s, ctx, Vec2::new(1400.0, 1000.0), lesson, None, Duration::from_secs(60))
    }

    #[test]
    fn a_lesson_that_can_be_shown_passes_its_rehearsal() {
        let (mut s, ctx) = studio("badge.svg");
        let name = s.ed.doc.object_names()[0].clone();
        let r = rehearse(
            &mut s,
            &ctx,
            json!({ "title": "Satin", "steps": [
                { "say": "Take the Select tool and click it.", "do": [{ "tool": "Select" }, { "click": { "object": name } }] },
                { "say": "Its stitches.", "do": [{ "panel": "Stitch" }, { "click": "Satin" }] },
            ] }),
        );
        assert_eq!((r.failed.clone(), r.stopped.clone()), (None, None), "{r:?}");
        assert_eq!((r.steps, r.shown), (2, 2));
        // (Carried out for real, on the copy.)
        assert_eq!(s.ed.doc.shapes[0].params.kind, Some(zigzag::params::Kind::Satin));
        assert!(s.teach.rehearsing);
    }

    #[test]
    fn a_step_that_cant_be_shown_fails_the_rehearsal_and_says_which() {
        let (mut s, ctx) = studio("badge.svg");
        let name = s.ed.doc.object_names()[0].clone();
        let r = rehearse(
            &mut s,
            &ctx,
            json!({ "steps": [
                { "say": "Click it.", "do": [{ "tool": "Select" }, { "click": { "object": name } }] },
                { "say": "A control there isn't.", "do": [{ "click": { "label": "Embossing", "panel": "Stitch" } }] },
                { "say": "Never reached.", "do": [{ "click": "Satin" }] },
            ] }),
        );
        let why = r.failed.expect("the second step fails");
        assert!(why.starts_with("Step 2 couldn't be shown:") && why.contains("Embossing"), "{why}");
        assert_eq!((r.steps, r.shown, r.stopped), (3, 1, None));
    }

    #[test]
    fn a_rehearsal_goes_as_far_as_the_persons_files_and_no_further() {
        let (mut s, ctx) = studio("badge.svg");
        let name = s.ed.doc.object_names()[0].clone();
        let r = rehearse(
            &mut s,
            &ctx,
            json!({ "steps": [
                { "say": "Click it.", "do": [{ "tool": "Select" }, { "click": { "object": name } }] },
                { "say": "Save it.", "do": [{ "click": "Satin" }, { "menu": "File › Save As…" }] },
                { "say": "Never rehearsed.", "do": [{ "click": "No such thing" }] },
            ] }),
        );
        assert_eq!(r.failed, None, "{r:?}");
        assert!(r.stopped.as_deref().is_some_and(|w| w.contains("files or documents")), "{r:?}");
        // (The step the command is in, up to the command.)
        assert_eq!((r.steps, r.shown), (3, 2));
        assert_eq!(s.ed.doc.shapes[0].params.kind, Some(zigzag::params::Kind::Satin));
        assert!(!s.file_dialog_open());
        // The Agent panel, the app's own menu, a file to choose: the same.
        let cut = |acts: Value| rehearsable(Lesson::parse(&json!({ "steps": [{ "say": "x", "do": acts }] })).unwrap());
        assert_eq!(cut(json!([{ "panel": "Agent" }])).1, Some("the Agent panel"));
        assert_eq!(cut(json!([{ "click": { "label": "Send", "panel": "Agent" } }])).1, Some("the Agent panel"));
        assert_eq!(cut(json!([{ "menu": "File › Import…" }])).1, Some("the system's file dialog"));
        let (l, what) = cut(json!([{ "tool": "Select" }, { "menu": "File › Save As…" }]));
        assert_eq!((l.steps.len(), l.steps[0].acts.len(), what.is_some()), (1, 1, true));
        assert!(cut(json!([{ "menu": "File › Save As…" }])).0.steps.is_empty());
        assert_eq!(cut(json!([{ "menu": "Edit › Copy" }])).1, None);
    }

    #[test]
    fn the_window_is_carried_over_to_the_copy_that_rehearses() {
        let (mut s, ctx) = studio("groups.svg");
        // (Laid out and planned.)
        let _ = rehearse(&mut s, &ctx, json!({ "steps": [{ "say": "Look.", "do": [{ "tool": "Select" }] }] }));
        s.set_selection(&[1, 4]);
        s.ws.tool = Tool::Direct;
        s.layout.expanded.insert("flower".into());
        let uid = s.ed.doc.shapes[5].uid;
        s.dock_ui.closed_blocks.insert(uid.to_string());
        s.layout.open_runs.insert("petals".into(), [s.ed.doc.shapes[2].uid].into_iter().collect());
        let lesson = json!({ "steps": [{ "say": "x" }] });
        let state = s.rehearsal_state(&lesson, Vec2::new(1200.0, 800.0));
        // Through the files a rehearsal is given.
        let dir = std::env::temp_dir().join(format!("zigzag-rehearsal-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::session::write_copy(&s.ed.doc, &dir.join(DESIGN)).unwrap();
        let state: Value = serde_json::from_str(&state.to_string()).unwrap();
        let mut copy = Studio::with_file(None, None);
        copy.set_document(crate::session::read_copy(&dir.join(DESIGN), "flower").unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        copy.rehearsal_restore(&state);
        assert_eq!(copy.ed.doc.object_names(), s.ed.doc.object_names());
        assert_eq!(copy.sel_indices(), vec![1, 4]);
        assert_eq!(copy.ws.tool, Tool::Direct);
        assert!(copy.layout.expanded.contains("flower"));
        assert!(copy.dock_ui.closed_blocks.contains(&copy.ed.doc.shapes[5].uid.to_string()));
        assert_eq!(copy.layout.open_runs["petals"], [copy.ed.doc.shapes[2].uid].into_iter().collect());
        assert_eq!(state["screen"], json!([1200.0, 800.0]));
        assert_eq!(state["lesson"], lesson);
    }

    #[test]
    fn a_report_is_read_back_as_it_was_written() {
        let r = Report {
            steps: 5,
            shown: 2,
            failed: Some("Step 3 couldn't be shown: nothing called \"x\" is on screen.".into()),
            stopped: None,
            frames: 412,
            ms: 950,
            drawn: vec![Drawn { name: "sun".into(), kind: "Satin".into(), color: "#ffb000".into(), x: (4.0, 12.0), y: (-9.0, -1.0) }],
        };
        assert_eq!(Report::from_json(&serde_json::from_str(&r.to_json().to_string()).unwrap()), Some(r));
        assert!(!on() && config_dir().is_none() && !stops_at("anything"), "only in the copy that rehearses");
        assert_eq!((program("curl"), program_quiet("curl")), ("curl", "curl"));
    }

    /// Next pressed while a rehearsed step is drawing: the design is put
    /// as the rehearsal left it at that step's end, at once (not hurried
    /// through), and the step after it is the one shown. For a lesson
    /// rehearsed as it starts, and one shown as drafted. Needs the app
    /// built, as below, so it's run by hand.
    #[test]
    #[ignore]
    fn next_goes_straight_to_the_end_of_a_rehearsed_step() {
        use egui_kittest::Harness;
        let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/debug/zigzag-studio");
        assert!(app.is_file(), "build the app first: {}", app.display());
        let shape = |pts: &[[f64; 2]]| {
            let mut acts = vec![json!({ "menu": "Edit > Deselect All" }), json!({ "tool": "Curvature" })];
            for p in pts {
                acts.push(json!({ "click": { "mm": p } }));
            }
            acts.push(json!({ "click": { "mm": pts[0] } }));
            acts.push(json!({ "click": "Thread Color" }));
            acts.push(json!({ "click": "Red (800)" }));
            acts.push(json!({ "key": "Escape" }));
            acts
        };
        let steps = json!([
            { "say": "The first shape.", "do": shape(&[[-20.0, -20.0], [0.0, -25.0], [5.0, -10.0], [-15.0, -5.0]]) },
            { "say": "The second shape.", "do": shape(&[[-20.0, 10.0], [10.0, 10.0], [15.0, 22.0], [-15.0, 22.0]]) },
            { "say": "The third shape.", "do": shape(&[[20.0, -20.0], [30.0, -20.0], [30.0, -10.0]]) }
        ]);
        for drafted in [false, true] {
            let mut h = Harness::builder()
                .with_size(Vec2::new(1400.0, 1000.0))
                .with_step_dt(1.0 / 60.0)
                .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
            h.state_mut().set_document(zigzag::document::Document::empty());
            h.run_steps(6);
            h.state_mut().egui_ctx = Some(h.ctx.clone());
            h.state_mut().teach.rehearse_with = Some(app.clone());
            let ask = |h: &mut Harness<'_, Studio>, lesson: Value| {
                let (tx, _rx) = std::sync::mpsc::channel();
                let call = crate::mcp::Call { name: "teach".into(), args: lesson, reply: tx, deadline: Instant::now() + Duration::from_secs(120), panel: false, remote: None };
                match h.state_mut().rehearse_start(call, Instant::now()) {
                    Ok(()) => {
                        let began = Instant::now();
                        while h.state().teach.rehearsal.is_some() {
                            assert!(began.elapsed() < Duration::from_secs(40), "the rehearsal never ended");
                            h.step();
                            let ctx = h.ctx.clone();
                            h.state_mut().rehearse_poll(&ctx);
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    }
                    Err(call) => {
                        let r = h.state_mut().answer_call(&call.name, &call.args, false);
                        assert!(!r.is_error, "{:?}", r.content);
                    }
                }
            };
            if drafted {
                ask(&mut h, json!({ "steps": steps.clone(), "draft": true }));
                assert!(h.state().teach.draft.is_some() && h.state().teach.draft_dir.is_some(), "drafted, its folder kept");
                ask(&mut h, json!({ "show_draft": true }));
            } else {
                ask(&mut h, json!({ "steps": steps.clone() }));
            }
            assert!(h.state().teach.is_open() && h.state().teach.origin.is_some(), "shown, its rehearsal kept (drafted: {drafted})");
            // Part way through the second shape's clicks: Next.
            for _ in 0..8000 {
                h.step();
                let s = h.state();
                if s.teach.open.as_ref().is_some_and(|r| r.at == 1) && s.ws.view_tools.curve.pts.len() >= 2 {
                    break;
                }
            }
            assert!(h.state().ws.view_tools.curve.pts.len() >= 2, "the second shape was being drawn");
            h.state_mut().teach_next();
            h.step();
            let s = h.state();
            assert_eq!(s.teach.failure(), None);
            assert_eq!(s.teach.open.as_ref().map(|r| r.at), Some(2), "on to the third step at once (drafted: {drafted})");
            assert_eq!(s.ed.doc.shapes.len(), 2, "the second shape there, whole");
            let second = s.ed.doc.edit_path(1).unwrap();
            assert!(second[0].closed && second[0].anchors.len() == 4, "{second:?}");
            assert_eq!(s.ed.doc.shapes[1].color, s.ed.doc.shapes[0].color, "with its thread");
            play_on(&mut h);
            let s = h.state();
            assert_eq!(s.teach.failure(), None);
            assert_eq!(s.ed.doc.shapes.len(), 3);
            h.state_mut().teach_end();
        }
    }

    /// A lesson opened again from its card has no rehearsal of its own:
    /// it's rehearsed behind it, and once that's in, Next goes straight to
    /// the end of a step. Needs the app built, as below.
    #[test]
    #[ignore]
    fn a_lesson_opened_from_its_card_is_rehearsed_behind_it() {
        use egui_kittest::Harness;
        let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/debug/zigzag-studio");
        assert!(app.is_file(), "build the app first: {}", app.display());
        let kept = std::env::temp_dir().join(format!("zigzag-ahead-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&kept);
        let shape = |pts: &[[f64; 2]]| {
            let mut acts = vec![json!({ "menu": "Edit > Deselect All" }), json!({ "tool": "Curvature" })];
            for p in pts {
                acts.push(json!({ "click": { "mm": p } }));
            }
            acts.push(json!({ "click": { "mm": pts[0] } }));
            acts.push(json!({ "key": "Escape" }));
            acts
        };
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut().set_document(zigzag::document::Document::empty());
        h.run_steps(6);
        h.state_mut().egui_ctx = Some(h.ctx.clone());
        h.state_mut().teach.kept_at = Some(kept.clone());
        h.state_mut().agent.log.push(crate::agent::Entry::You("two shapes".into()));
        let r = h.state_mut().run_tool("teach", &json!({ "title": "Two", "steps": [
            { "say": "The first shape.", "do": shape(&[[-20.0, -20.0], [0.0, -25.0], [5.0, -10.0], [-15.0, -5.0]]) },
            { "say": "The second shape.", "do": shape(&[[-20.0, 10.0], [10.0, 10.0], [15.0, 22.0], [-15.0, 22.0]]) }
        ] }));
        assert!(!r.is_error);
        h.state_mut().teach.open.as_mut().unwrap().from_panel = true;
        h.run_steps(3);
        let id = h.state().teach.open.as_ref().unwrap().card.clone().unwrap();
        h.state_mut().teach_end();
        h.run_steps(2);
        // Their design as it began: opened again on it, from its card.
        h.state_mut().set_document(zigzag::document::Document::empty());
        h.run_steps(3);
        h.state_mut().teach.rehearse_with = Some(app);
        assert!(h.state_mut().teach_reopen(&id, true));
        h.state_mut().teach_play(false);
        assert!(h.state().teach.origin.is_none());
        let began = Instant::now();
        while h.state().teach.origin.is_none() {
            assert!(began.elapsed() < Duration::from_secs(40), "never rehearsed");
            // (As the app's own tick does.)
            h.state_mut().rehearse_ahead();
            h.step();
            std::thread::sleep(Duration::from_millis(10));
        }
        h.state_mut().teach_play(true);
        for _ in 0..8000 {
            h.step();
            let s = h.state();
            if s.teach.open.as_ref().is_some_and(|r| r.at == 1) && s.ws.view_tools.curve.pts.len() >= 2 {
                break;
            }
        }
        assert!(h.state().ws.view_tools.curve.pts.len() >= 2);
        h.state_mut().teach_next();
        h.step();
        let s = h.state();
        assert!(s.teach.finished(), "at its end at once");
        assert_eq!(s.ed.doc.shapes.len(), 2);
        h.state_mut().teach_end();
        let _ = std::fs::remove_dir_all(&kept);
    }

    /// Next in a step that the rehearsal behind the lesson has reached,
    /// while it's still rehearsing the rest: straight to the step's end,
    /// not hurried through. Needs the app built, as above.
    #[test]
    #[ignore]
    fn next_goes_to_a_steps_end_while_the_rest_is_still_rehearsed() {
        use egui_kittest::Harness;
        let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/debug/zigzag-studio");
        assert!(app.is_file(), "build the app first: {}", app.display());
        let kept = std::env::temp_dir().join(format!("zigzag-ahead-part-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&kept);
        let shape = |x: f64, y: f64| {
            let mut acts = vec![json!({ "menu": "Edit > Deselect All" }), json!({ "tool": "Curvature" })];
            let pts = [[x, y], [x + 8.0, y - 2.0], [x + 10.0, y + 6.0], [x + 2.0, y + 8.0]];
            for p in pts {
                acts.push(json!({ "click": { "mm": p } }));
            }
            acts.push(json!({ "click": { "mm": pts[0] } }));
            acts.push(json!({ "key": "Escape" }));
            acts
        };
        // (Many steps: the rehearsal is still at it when the second is shown.)
        let steps: Vec<Value> = (0..40)
            .map(|i| json!({ "say": format!("Shape {}.", i + 1), "do": shape(-40.0 + (i % 7) as f64 * 12.0, -45.0 + (i / 7) as f64 * 15.0) }))
            .collect();
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut().set_document(zigzag::document::Document::empty());
        h.run_steps(6);
        h.state_mut().egui_ctx = Some(h.ctx.clone());
        h.state_mut().teach.kept_at = Some(kept.clone());
        h.state_mut().agent.log.push(crate::agent::Entry::You("shapes".into()));
        let r = h.state_mut().run_tool("teach", &json!({ "title": "Shapes", "steps": steps }));
        assert!(!r.is_error);
        h.state_mut().teach.open.as_mut().unwrap().from_panel = true;
        h.run_steps(3);
        let id = h.state().teach.open.as_ref().unwrap().card.clone().unwrap();
        h.state_mut().teach_end();
        h.run_steps(2);
        h.state_mut().set_document(zigzag::document::Document::empty());
        h.run_steps(3);
        h.state_mut().teach.rehearse_with = Some(app);
        assert!(h.state_mut().teach_reopen(&id, true));
        h.state_mut().teach_play(false);
        // Held at the start until the rehearsal behind it is past the
        // second step (and not yet done with them all)...
        let began = Instant::now();
        loop {
            assert!(began.elapsed() < Duration::from_secs(60), "never rehearsed that far");
            h.state_mut().rehearse_ahead();
            h.step();
            let s = h.state();
            if s.teach.ahead.as_ref().and_then(|a| a.dir.as_ref()).is_some_and(|d| d.join("step-1.json").exists()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // ...then shown until the second shape is part drawn.
        h.state_mut().teach_play(true);
        for _ in 0..8000 {
            h.step();
            let s = h.state();
            if s.teach.open.as_ref().is_some_and(|r| r.at == 1) && s.ws.view_tools.curve.pts.len() >= 2 {
                break;
            }
        }
        assert!(h.state().ws.view_tools.curve.pts.len() >= 2, "the second shape was being drawn");
        assert!(h.state().teach.origin.is_none(), "the rehearsal is still going (else this tests nothing)");
        h.state_mut().teach_next();
        h.step();
        let s = h.state();
        assert_eq!(s.teach.failure(), None);
        assert_eq!(s.teach.open.as_ref().map(|r| r.at), Some(2), "on to the third step at once");
        assert_eq!(s.ed.doc.shapes.len(), 2, "the second shape there, whole");
        h.state_mut().teach_end();
        let _ = std::fs::remove_dir_all(&kept);
    }

    /// The whole of it, with the app itself for the copy: a teach call
    /// waits on its rehearsal, and is answered by how it went. Needs the
    /// app built beside the tests, from the same source (`cargo build
    /// --features gui --bin zigzag-studio`), so it's run by hand.
    #[test]
    #[ignore]
    fn a_teach_call_waits_on_its_rehearsal_and_is_answered_by_it() {
        use egui_kittest::Harness;
        let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/debug/zigzag-studio");
        assert!(app.is_file(), "build the app first: {}", app.display());
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/badge.svg");
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(Some(path), None));
        h.run_steps(6);
        h.state_mut().teach.rehearse_with = Some(app);
        let name = h.state().ed.names[0].clone();
        let ask = |h: &mut Harness<'_, Studio>, lesson: &Value| {
            let (tx, rx) = std::sync::mpsc::channel();
            let call = crate::mcp::Call {
                name: "teach".into(),
                args: lesson.clone(),
                reply: tx,
                deadline: Instant::now() + Duration::from_secs(120),
                panel: false,
                remote: None,
            };
            assert!(h.state_mut().rehearse_start(call, Instant::now()).is_ok(), "it's rehearsed");
            let began = Instant::now();
            while h.state().teach.rehearsal.is_some() {
                assert!(began.elapsed() < Duration::from_secs(40), "the rehearsal never ended");
                h.step();
                let ctx = h.ctx.clone();
                h.state_mut().rehearse_poll(&ctx);
                std::thread::sleep(Duration::from_millis(10));
            }
            rx
        };
        let said = |r: &crate::mcp::ToolResult| match &r.content[0] {
            crate::mcp::Content::Text(t) => t.clone(),
            _ => String::new(),
        };
        let folders = || {
            std::fs::read_dir(std::env::temp_dir())
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(&format!("zigzag-rehearsal-{}-", std::process::id())))
                .count()
        };
        // A first step that can't be shown: said to the agent, nothing shown.
        let hopeless = json!({ "steps": [
            { "say": "A control there isn't.", "do": [{ "click": { "label": "Embossing", "panel": "Stitch" } }] },
        ] });
        let rx = ask(&mut h, &hopeless);
        let r = rx.try_recv().expect("answered");
        assert!(r.is_error);
        let text = said(&r);
        assert!(text.starts_with("Step 1 couldn't be shown:") && text.contains("Embossing"), "{text}");
        assert!(text.contains("rehearsing the lesson out of sight") && text.contains("none of it has been shown"), "{text}");
        assert!(!h.state().teach.is_open());
        assert_eq!(h.state().sel_indices(), Vec::<usize>::new(), "the window is as it was");
        assert_ne!(h.state().ws.status, preparing());
        assert_eq!(folders(), 0);
        // The same lesson again, stopped at the same place: shown, for the
        // window to judge.
        let rx = ask(&mut h, &hopeless);
        assert!(rx.try_recv().is_err(), "its answer waits for the lesson now");
        assert!(h.state().teach.is_open() && h.state().teach.parked.is_some());
        h.state_mut().teach_end();
        h.run_steps(3);
        // A later step that can't be: the ones before it are shown now,
        // and the agent is asked for the rest.
        let bad = json!({ "title": "Satin", "steps": [
            { "say": "Click it.", "do": [{ "tool": "Select" }, { "click": { "object": name } }] },
            { "say": "A control there isn't.", "do": [{ "click": { "label": "Embossing", "panel": "Stitch" } }] },
            { "say": "Never reached.", "do": [{ "tool": "Hand" }] },
        ] });
        let rx = ask(&mut h, &bad);
        let r = rx.try_recv().expect("answered");
        assert!(r.is_error);
        let text = said(&r);
        assert!(text.starts_with("Step 2 couldn't be shown:") && text.contains("Embossing"), "{text}");
        assert!(text.contains("Step 1 before it can be shown, and is being shown to the person now"), "{text}");
        assert!(text.contains("only the steps from step 2 on"), "{text}");
        {
            let s = h.state();
            let run = s.teach.open.as_ref().expect("the first step is being shown");
            assert_eq!(run.lesson.steps.len(), 1);
            assert!(s.teach.parked.is_none() && s.teach.origin.is_some());
            assert_eq!(folders(), 1, "what it began from is kept for the steps that join it");
        }
        // The rest, wrong another way: rehearsed behind the first step,
        // and none of it taken.
        let worse = json!({ "steps": [
            { "say": "Another there isn't.", "do": [{ "click": { "label": "Flux Capacitor", "panel": "Stitch" } }] },
        ] });
        let rx = ask(&mut h, &worse);
        let r = rx.try_recv().expect("answered");
        let text = said(&r);
        assert!(r.is_error && text.starts_with("Step 2 couldn't be shown:") && text.contains("Flux Capacitor"), "{text}");
        assert!(text.contains("none of the steps you've just given was taken"), "{text}");
        assert_eq!(h.state().teach.open.as_ref().unwrap().lesson.steps.len(), 1);
        // Put right, with more to come: rehearsed after the first step
        // (the object it works on is selected by then), joined, and
        // answered at once.
        let rest = json!({ "more": true, "steps": [
            { "say": "Its stitches.", "do": [{ "panel": "Stitch" }, { "click": "Satin" }] },
        ] });
        let rx = ask(&mut h, &rest);
        let r = rx.try_recv().expect("answered while it plays");
        assert!(!r.is_error && said(&r).starts_with("Step 2 is being shown"), "{}", said(&r));
        // No picture with it: a stitch type draws nothing new.
        assert_eq!(r.content.len(), 1, "words alone");
        {
            let s = h.state();
            let report = s.teach.rehearsed.clone().expect("it was rehearsed");
            assert_eq!((report.steps, report.shown, report.failed, report.stopped), (2, 2, None, None));
        }
        // Steps that draw: answered with a picture of the drawing as they
        // leave it, and what's new in it.
        let n = h.state().ed.doc.shapes.len();
        let drawn = json!({ "more": true, "steps": [
            { "say": "A box.", "do": [{ "tool": "Rectangle" }, { "drag": { "from": { "mm": [-30, 24] }, "to": { "mm": [-18, 32] } } }] },
        ] });
        let rx = ask(&mut h, &drawn);
        let r = rx.try_recv().expect("answered while it plays");
        assert!(!r.is_error && said(&r).starts_with("Step 3 is being shown"), "{}", said(&r));
        let png = r.content.iter().find_map(|c| match c {
            crate::mcp::Content::Image(png) => Some(png.clone()),
            _ => None,
        });
        assert!(png.is_some_and(|p| p.starts_with(b"\x89PNG") && p.len() > 1000), "a picture comes with it");
        let looked = r.content.iter().filter_map(|c| match c {
            crate::mcp::Content::Text(t) => Some(t.as_str()),
            _ => None,
        });
        let looked: Vec<&str> = looked.collect();
        assert!(looked.len() == 2 && looked[1].contains("Look at it before you write the next steps"), "{looked:?}");
        assert!(looked[1].contains("x -30 to -18, y 24 to 32") && !looked[1].contains(&format!("{name} (")), "{looked:?}");
        let s = h.state();
        assert_eq!(s.teach.open.as_ref().unwrap().lesson.steps.len(), 3);
        assert_eq!(s.teach.rehearsal_failed, None);
        // The last of it, and the lesson plays to its end in the window.
        let last = json!({ "steps": [{ "say": "The Hand.", "do": [{ "tool": "Hand" }] }] });
        let rx = ask(&mut h, &last);
        assert!(rx.try_recv().is_err(), "the last part's answer is how the lesson went");
        assert!(h.state().teach.parked.is_some());
        for _ in 0..8000 {
            h.step();
            if h.state().teach.finished() || h.state().teach.failure().is_some() {
                break;
            }
        }
        h.run_steps(3);
        let s = h.state();
        assert_eq!(s.teach.failure(), None);
        assert!(s.teach.finished());
        assert_eq!(s.teach.open.as_ref().unwrap().lesson.steps.len(), 4);
        assert_eq!(s.ed.doc.shapes[0].params.kind, Some(zigzag::params::Kind::Satin));
        assert_eq!(s.ed.doc.shapes.len(), n + 1, "the box is drawn");
        assert_eq!(s.ws.tool, Tool::Hand);
        let r = rx.try_recv().expect("answered at its end");
        assert!(said(&r).starts_with("Shown:"));
        assert_eq!(r.content.len(), 1, "its last step drew nothing: no picture to look at again");
        // Closed: the folder it began from goes with it.
        h.state_mut().teach_end();
        h.run_steps(3);
        assert!(h.state().teach.origin.is_none());
        assert_eq!(folders(), 0);
        // A draft: carried out out of sight and answered with its picture,
        // nothing shown; then shown as it was drafted.
        h.state_mut().teach.asked_anew = true;
        let kind = h.state().ed.doc.shapes[1].params.kind;
        let second = h.state().ed.names[1].clone();
        let draft = json!({ "draft": true, "title": "A run", "steps": [
            { "say": "Click it.", "do": [{ "tool": "Select" }, { "click": { "object": second } }] },
            { "say": "Its stitches.", "do": [{ "panel": "Stitch" }, { "click": "Run" }] },
        ] });
        let rx = ask(&mut h, &draft);
        let r = rx.try_recv().expect("a draft is answered when it's made");
        let text = said(&r);
        assert!(!r.is_error && text.starts_with("Drafted out of sight") && text.contains("all 2 steps"), "{text}");
        assert!(text.contains("show_draft") && text.contains(&format!("{second} (Run")), "{text}");
        assert!(r.content.iter().any(|c| matches!(c, crate::mcp::Content::Image(_))));
        assert!(!h.state().teach.is_open() && h.state().teach.draft.is_some(), "nothing is shown");
        assert_eq!(h.state().ed.doc.shapes[1].params.kind, kind, "and the design is as it was");
        assert_eq!(folders(), 1, "its folder kept, for Next to go to each step's end once it's shown");
        // (Rehearsed when it was drafted: it starts at once, not after
        // a second rehearsal.)
        let (tx, _rx) = std::sync::mpsc::channel();
        let call = crate::mcp::Call {
            name: "teach".into(),
            args: json!({ "show_draft": true }),
            reply: tx,
            deadline: Instant::now() + Duration::from_secs(120),
            panel: false,
            remote: None,
        };
        let back = h.state_mut().rehearse_start(call, Instant::now()).err().expect("handed back to be started");
        assert!(h.state().teach.rehearsal.is_none());
        let r = h.state_mut().answer_call("teach", &back.args, false);
        assert!(!r.is_error, "{}", said(&r));
        let s = h.state();
        assert_eq!(s.teach.open.as_ref().map(|r| (r.lesson.title.clone(), r.lesson.steps.len())), Some(("A run".to_string(), 2)));
        assert!(s.teach.draft.is_none());
        assert!(s.teach.origin.is_some(), "the draft's folder is the lesson's now");
        h.state_mut().teach_end();
        h.run_steps(3);
        assert_eq!(folders(), 0, "and goes with it");
        // The drafted steps given again as they were, where `show_draft`
        // was meant: started at once too, with no second rehearsal.
        h.state_mut().teach.asked_anew = true;
        let rx = ask(&mut h, &draft);
        assert!(!rx.try_recv().expect("drafted").is_error);
        let mut again = draft.clone();
        again.as_object_mut().unwrap().remove("draft");
        let (tx, _rx) = std::sync::mpsc::channel();
        let call = crate::mcp::Call {
            name: "teach".into(),
            args: again.clone(),
            reply: tx,
            deadline: Instant::now() + Duration::from_secs(120),
            panel: false,
            remote: None,
        };
        let back = h.state_mut().rehearse_start(call, Instant::now()).err().expect("handed back to be started");
        assert!(h.state().teach.rehearsal.is_none() && h.state().teach.draft.is_none());
        assert_eq!(back.args, again);
    }

    /// What an agent is given to look at: the picture, and the objects
    /// that are new or changed since it was last told what's there.
    #[test]
    fn steps_that_can_be_shown_are_answered_with_a_picture_of_what_they_leave() {
        use crate::mcp::{Content, ToolResult};
        let (mut s, _) = studio("badge.svg");
        let was = s.drawn();
        assert_eq!(was.len(), s.ed.doc.shapes.len());
        assert!(was.iter().all(|d| !d.name.is_empty() && d.x.0 < d.x.1 && d.y.0 < d.y.1 && d.color.starts_with('#')), "{was:?}");
        // One object moved, one added: those are said, the rest aren't.
        let mut now = was.clone();
        now[0].x = (now[0].x.0 + 5.0, now[0].x.1 + 5.0);
        now.push(Drawn { name: "wheel".into(), kind: "Fill".into(), color: "#000000".into(), x: (10.0, 20.0), y: (30.0, 44.0) });
        s.teach.told = Some(was.clone());
        s.teach.drew = Some(Look { png: vec![1, 2, 3], drawn: now.clone(), whole: false });
        let r = s.with_look(ToolResult::text("Steps 1 to 2 are being shown."), false);
        let texts: Vec<&str> = r.content.iter().filter_map(|c| match c { Content::Text(t) => Some(t.as_str()), _ => None }).collect();
        assert_eq!(texts.len(), 2);
        assert!(texts[1].contains("wheel (Fill, #000000): x 10 to 20, y 30 to 44") && texts[1].contains(&was[0].name), "{texts:?}");
        assert!(!texts[1].contains(&format!("{} (", was[1].name)), "what didn't change isn't listed: {texts:?}");
        assert!(matches!(r.content.last(), Some(Content::Image(png)) if png == &vec![1, 2, 3]));
        // The next answer says what's new since that one.
        now.push(Drawn { name: "hub".into(), kind: "Fill".into(), color: "#c0c0c0".into(), x: (12.0, 18.0), y: (33.0, 41.0) });
        s.teach.drew = Some(Look { png: vec![4], drawn: now.clone(), whole: false });
        let r = s.with_look(ToolResult::text("Steps 3 to 4 are being shown."), false);
        let said = match &r.content[1] { Content::Text(t) => t.clone(), _ => String::new() };
        assert!(said.contains("hub (") && !said.contains("wheel ("), "{said}");
        // Steps that drew nothing (a stitch type, a thread): no picture.
        // The agent knows what it set, and a picture is time taken.
        let mut typed = now.clone();
        typed[1].kind = "Satin".into();
        typed[1].color = "#123456".into();
        s.teach.drew = Some(Look { png: vec![6], drawn: typed, whole: false });
        let r = s.with_look(ToolResult::text("Step 5 is being shown."), false);
        assert!(r.content.len() == 1 && s.teach.drew.is_none() && s.teach.told.is_some(), "{:?}", r.content.len());
        // A step that couldn't be shown is answered as it was, and what
        // the agent was last told of stands for the steps it gives again.
        s.teach.drew = Some(Look { png: vec![5], drawn: Vec::new(), whole: false });
        let r = s.with_look(ToolResult::error("Step 6 couldn't be shown."), false);
        assert!(r.content.len() == 1 && s.teach.drew.is_none());
        assert_eq!(s.teach.told.as_ref().map(|t| t.len()), Some(now.len()));
        // The lesson's end: looked at once more only if its last steps
        // drew something, and nothing is kept for a lesson to come.
        let mut moved = now.clone();
        moved[0].y = (moved[0].y.0 - 3.0, moved[0].y.1 - 3.0);
        s.teach.drew = Some(Look { png: vec![7], drawn: moved, whole: false });
        let r = s.with_look(ToolResult::text("Shown: all 6 steps."), true);
        assert!(r.content.len() == 3 && matches!(r.content.last(), Some(Content::Image(png)) if png == &vec![7]));
        assert!(s.teach.told.is_none() && s.teach.drew.is_none());
        // Nothing rehearsed: nothing added.
        let r = s.with_look(ToolResult::text("Shown."), true);
        assert_eq!(r.content.len(), 1);
    }

    /// Where no rehearsal can be made there's no draft: the agent is told
    /// to give the steps themselves.
    #[test]
    fn a_draft_that_cant_be_made_says_to_teach_the_steps() {
        let (mut s, _) = studio("badge.svg");
        let steps = json!([{ "say": "The Hand.", "do": [{ "tool": "Hand" }] }]);
        let why = s.tool_teach(&json!({ "draft": true, "steps": steps })).unwrap_err();
        assert!(why.contains("A draft can't be made now") && why.contains("without `draft`"), "{why}");
        let why = s.tool_teach(&json!({ "show_draft": true })).unwrap_err();
        assert!(why.contains("There's no draft to show"), "{why}");
        assert!(!s.teach.is_open());
        // (And the teacher is told of both.)
        assert!(TEACHER_BRIEF.contains("`draft` true") && TEACHER_BRIEF.contains("`show_draft` true"));
    }
}
