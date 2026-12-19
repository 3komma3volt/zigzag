//! File › Open from Cloud: designs kept online, in your zigzag.diy account
//! (zigzag-server's `storage.ts`), to open on any computer or iPad signed
//! in to it.
//!
//! A design opened from here is a copy in ZigZag's settings folder
//! (`my-designs/<file id>/<name>.svg`), linked to its file on the server
//! by `my-designs.json`: the copy's path, the file's id, and the version
//! (the server's etag) the copy was when they were last in step. Saving it
//! (⌘S) saves the copy and then uploads it, saying which version it
//! replaces (`If-Match`).
//!
//! Which to keep, when the two differ, is a three-way check against the
//! link (the version and the file as they were when last in step): changed
//! only here, it's kept and goes up; changed only there, theirs comes down;
//! changed on both (a save the server refuses with 412, or opening one
//! whose copy here has changes of its own, unsaved ones in a tab too), you
//! choose: keep yours (uploaded over theirs, which stays among the file's
//! earlier versions on the server) or open theirs, yours kept beside it as
//! a copy. Nothing of either is thrown away without asking.
//!
//! File › Save to Cloud puts the design in front in the account: its
//! own file stays where it is and is linked the same way, or, never saved,
//! it's saved into ZigZag's folder first.
//!
//! An upload is what Share uploads (`share::UploadParts`): the design as
//! saved, its picture (the window's thumbnails) and its stitch plan, from
//! which the server writes machine files exactly as ZigZag would.
//!
//! Signed in only (Settings › Account): what's kept without an account is
//! this computer's alone, which is what the cloud is for getting past.

use crate::app::Studio;
use crate::share::server;
use eframe::egui::{self, Color32, Sense, Vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use vectorcraft_trace::Raster;
use zigzag::{i18n::tr, tr};

pub use zigzag::cloud::designs::*;

/// `my-designs.json` in ZigZag's settings folder.
pub fn links_in_config() -> Links {
    // (Tests never touch this computer's.)
    if cfg!(test) {
        return Links::default();
    }
    Links::at(crate::dock::config_file("my-designs.json"))
}

fn copies_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::dock::config_file("my-designs")
}

fn cache_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::dock::config_file("cloud-cache")
}

fn color_image(r: &Raster) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied([r.width as usize, r.height as usize], &r.rgba)
}

/// The list being kept (see `Studio::keep_library_list`): one at a time,
/// and only the latest asked for, so an earlier one that's slow to start
/// can't be written over a later one.
static KEEPING: std::sync::Mutex<()> = std::sync::Mutex::new(());
static KEEP_ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

// ── The window ─────────────────────────────────────────────────────────

/// A choice to make: the design was changed somewhere else since, and
/// here too.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub file: PathBuf,
    pub asset: String,
    /// Theirs, downloaded (opening it from the cloud found changes here);
    /// None when a save was refused (theirs comes down if it's chosen).
    pub theirs: Option<(Item, Vec<u8>)>,
}

/// An upload under way.
#[derive(Clone, Copy, Debug)]
struct Upload {
    /// The file's fingerprint as it went up.
    sum: u64,
    /// Saved again meanwhile: it goes up again when this one's done.
    again: bool,
    /// It went up without its picture and stitches: they couldn't be planned.
    unplanned: bool,
}

/// Maximum number of Cloud thumbnail textures kept resident in memory.
const THUMB_CAP: usize = 128;

/// A design's picture in the window.
#[derive(Default)]
struct Thumb {
    /// The picture, and the version of the design it's of. (One of an
    /// earlier version stays up until the new one's here.)
    tex: Option<(String, egui::TextureHandle)>,
    /// The version whose picture has been asked for.
    asked: Option<String>,
    /// That one is being read from what's kept here (not the server's to
    /// give until that says it isn't kept).
    reading: bool,
    /// It isn't kept here: the server's to give.
    missing: bool,
    /// Monotonic tick when this thumbnail was last seen in view or loaded.
    used: u64,
}

type KeptJob = (PathBuf, Vec<(String, String)>, Option<egui::Context>);

pub struct LibraryUi {
    pub open: bool,
    /// Its side in front: your cloud designs, or this computer's files.
    pub tab: crate::browse::Tab,
    /// Your designs, once listed; how much room they take, of how much.
    pub items: Option<Vec<Item>>,
    pub(crate) selection: crate::browse::Selection<String>,
    // Resolve one download (and any conflict) before opening the next.
    pending_opens: std::collections::VecDeque<Item>,
    pub used: u64,
    pub quota: u64,
    /// Each design's picture.
    thumbs: HashMap<String, Thumb>,
    /// Monotonic counter for thumbnail LRU eviction.
    thumb_tick: u64,
    /// Persistent `"zigzag-cloud-kept"` disk-cache reader channel.
    kept_tx: Option<mpsc::Sender<KeptJob>>,
    /// Listed by the server since the app started (before that, the list
    /// is the one kept from last time).
    listed: bool,
    /// As a list (else as pictures), sorted by what, which way round: kept
    /// between runs.
    pub list: bool,
    pub sort: Sort,
    pub reversed: bool,
    /// The order they're shown in, and what it was worked out for (how
    /// many, sorted how, and `changes`): worked out again only when one
    /// of those is different.
    order: std::rc::Rc<[usize]>,
    order_for: Option<(usize, Sort, bool, u64)>,
    /// Counts changes to the list.
    changes: u64,
    /// Where the list and pictures are kept (tests).
    pub cache: Option<PathBuf>,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    /// Jobs under way.
    pub busy: usize,
    links: Option<Links>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub conflict: Option<Conflict>,
    /// Delete was chosen for this one: asking to be sure.
    pub confirm_delete: Option<Item>,
    /// Files being uploaded.
    uploading: HashMap<PathBuf, Upload>,
    /// Designs (by id) whose download is theirs chosen over yours, and the
    /// file here it goes into (yours kept beside it).
    take_theirs: HashMap<String, PathBuf>,
    /// The server, when not `share::server()` (tests).
    pub base: Option<String>,
    /// Where copies of designs opened from here are kept (tests).
    pub copies: Option<PathBuf>,
    /// Where the window was drawn last (tests: it's one size on both sides).
    #[cfg(test)]
    pub drawn: Option<egui::Rect>,
}

impl Default for LibraryUi {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        let (list, sort, reversed) = cache_dir().map_or((false, Sort::Recent, false), |d| kept_view(&d));
        LibraryUi {
            tab: crate::browse::Tab::Computer,
            listed: false,
            list,
            sort,
            reversed,
            order: std::rc::Rc::from(Vec::new()),
            order_for: None,
            changes: 0,
            cache: None,
            open: false,
            items: None,
            selection: Default::default(),
            pending_opens: Default::default(),
            used: 0,
            quota: 0,
            thumbs: HashMap::new(),
            thumb_tick: 0,
            kept_tx: None,
            tx,
            rx,
            busy: 0,
            links: None,
            error: None,
            notice: None,
            conflict: None,
            confirm_delete: None,
            uploading: HashMap::new(),
            take_theirs: HashMap::new(),
            base: None,
            copies: None,
            #[cfg(test)]
            drawn: None,
        }
    }
}

impl LibraryUi {
    fn cache(&self) -> Option<PathBuf> {
        self.cache.clone().or_else(cache_dir)
    }

    /// Another account (or none): what was known of the last one is
    /// forgotten, and what its jobs still running say goes unheard.
    pub(crate) fn clear_account_cache(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.tx = tx;
        self.rx = rx;
        self.kept_tx = None;
        self.busy = 0;
        self.uploading.clear();
        self.items = None;
        self.selection = Default::default();
        self.pending_opens.clear();
        self.thumbs.clear();
        self.listed = false;
        self.used = 0;
        self.quota = 0;
        self.order = std::rc::Rc::from([]);
        self.order_for = None;
        self.changes += 1;
        self.error = None;
        self.notice = None;
        self.confirm_delete = None;
        self.conflict = None;
    }

    /// The designs' places in the order they're shown in.
    fn ordered(&mut self) -> std::rc::Rc<[usize]> {
        let items = self.items.as_deref().unwrap_or_default();
        let key = (items.len(), self.sort, self.reversed, self.changes);
        if self.order_for != Some(key) {
            self.order = order(items, self.sort, self.reversed).into();
            self.order_for = Some(key);
        }
        self.order.clone()
    }

    /// Sort by `sort`: again, the other way round.
    pub(crate) fn sort_by(&mut self, sort: Sort) {
        self.reversed = self.sort == sort && !self.reversed;
        self.sort = sort;
        self.keep_view();
    }

    fn keep_view(&self) {
        if let Some(dir) = self.cache() {
            keep_view(&dir, self.list, self.sort, self.reversed);
        }
    }

    /// Cap resident thumbnail textures to [`THUMB_CAP`] by evicting the least-recently-used.
    fn trim_thumbs(&mut self) {
        let mut with_tex: Vec<(u64, String)> = self
            .thumbs
            .iter()
            .filter(|(_, t)| t.tex.is_some() && !t.reading)
            .map(|(id, t)| (t.used, id.clone()))
            .collect();
        if with_tex.len() <= THUMB_CAP {
            return;
        }
        let drop_n = with_tex.len() - THUMB_CAP;
        with_tex.sort_unstable_by_key(|(u, _)| *u);
        for (_, id) in with_tex.into_iter().take(drop_n) {
            self.thumbs.remove(&id);
        }
    }

    /// Of the designs at `places` in the list (those in view), the ones
    /// whose picture, of the version they are now, is neither here nor
    /// asked for: asked for from now.
    fn thumbs_to_ask(&mut self, places: &[usize]) -> Vec<(String, String)> {
        let mut want = Vec::new();
        self.thumb_tick += 1;
        let tick = self.thumb_tick;
        let items = self.items.as_deref().unwrap_or_default();
        for i in places.iter().filter_map(|&k| items.get(k)).filter(|i| i.has_preview) {
            let Some(etag) = &i.etag else { continue };
            let t = self.thumbs.entry(i.id.clone()).or_default();
            t.used = tick;
            let here = t.tex.as_ref().is_some_and(|x| x.0 == *etag);
            if !here && !t.missing && t.asked.as_ref() != Some(etag) {
                t.asked = Some(etag.clone());
                want.push((i.id.clone(), etag.clone()));
            }
        }
        want
    }

    /// The designs whose picture isn't kept here (it was looked for: they
    /// were in view) and isn't asked of the server yet: asked for from now.
    fn missing_to_ask(&mut self) -> Vec<(String, String)> {
        let mut want = Vec::new();
        for i in self.items.iter().flatten().filter(|i| i.has_preview) {
            let (Some(etag), Some(t)) = (&i.etag, self.thumbs.get_mut(&i.id)) else {
                continue;
            };
            let here = t.tex.as_ref().is_some_and(|x| x.0 == *etag);
            if t.missing && !here && t.asked.as_ref() != Some(etag) {
                t.missing = false;
                t.asked = Some(etag.clone());
                want.push((i.id.clone(), etag.clone()));
            }
        }
        want
    }

    pub fn links(&mut self) -> &mut Links {
        self.links.get_or_insert_with(links_in_config)
    }

    /// Tests: links kept in `path`.
    #[cfg(test)]
    pub fn use_links(&mut self, path: PathBuf) {
        self.links = Some(Links::at(Some(path)));
    }
}

/// The Cloud Designs window's height (less on a short screen), the same
/// on both its sides, and how tall its footer is.
const WINDOW_H: f32 = 600.0;
/// Its widest: room for the folder tree beside four pictures a row.
const WINDOW_W: f32 = 900.0;
/// (Its gap, rule and gap, then its row: measured by
/// `the_window_is_one_size_on_both_sides`.)
pub(crate) const FOOT_H: f32 = 56.0;
/// The footer's row, the same height on both sides whatever's in it (a
/// button on the cloud's, a line on this computer's), so the window is.
const FOOT_ROW_H: f32 = 28.0;

pub(crate) fn footer_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), FOOT_ROW_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(FOOT_ROW_H);
            ui.set_max_height(FOOT_ROW_H);
            add(ui);
        },
    );
}

/// How much a free zigzag.diy account keeps (zigzag-server's
/// `STORAGE.quotaBytes`), said where you're asked to sign in; and about
/// how tall what's said there is, to put it in the window's middle.
const FREE_CLOUD_BYTES: u64 = 1_000_000_000;
const SIGNED_OUT_H: f32 = 232.0;

/// The list's rows: how tall, the picture's side, and how wide the
/// columns after the name are (when it changed, its size, and room for
/// the trash can).
pub(crate) const LIST_ROW_H: f32 = 34.0;
pub(crate) const LIST_PIC: f32 = 28.0;
pub(crate) const LIST_WHEN_W: f32 = 120.0;
pub(crate) const LIST_SIZE_W: f32 = 70.0;
pub(crate) const LIST_END_W: f32 = 32.0;

/// A column's heading in the list: click it to sort by that column, again
/// for the other way round. `sorted`: it's the one sorted by (and whether
/// reversed), shown by an arrow.
pub(crate) fn column_heading(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    inset: f32,
    sorted: Option<bool>,
) -> egui::Response {
    let p = crate::theme::pal_ui(ui);
    let (rect, r) = ui.allocate_exact_size(Vec2::new(width, 20.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr!("Sort by {column}", column = label)));
    let color = if sorted.is_some() || r.hovered() { p.text } else { p.secondary };
    let g = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(11.0), color);
    let x = rect.left() + inset;
    let end = x + g.size().x;
    ui.painter().galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, color);
    if let Some(reversed) = sorted {
        crate::icons::paint(
            ui.painter(),
            egui::Rect::from_center_size(egui::pos2(end + 8.0, rect.center().y), Vec2::splat(9.0)),
            if reversed { crate::icons::Icon::ArrowUp } else { crate::icons::Icon::ArrowDown },
            p.secondary,
        );
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The header's two view buttons: as a list (three lines) or as pictures
/// (four squares, pictures side by side), the one in use filled.
pub(crate) fn view_button(ui: &mut egui::Ui, list: bool, on: bool) -> egui::Response {
    let p = crate::theme::pal_ui(ui);
    let label = if list { tr("As List") } else { tr("As Pictures") };
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
    let painter = ui.painter();
    if on {
        painter.rect_filled(rect, 5.0, p.pressed);
    } else if r.hovered() {
        painter.rect_filled(rect, 5.0, p.hover);
    }
    let ink = if on { p.text } else { p.secondary };
    let c = rect.center();
    if list {
        for dy in [-4.0, 0.0, 4.0] {
            painter.hline(c.x - 5.5..=c.x + 5.5, c.y + dy, egui::Stroke::new(1.5, ink));
        }
    } else {
        for (dx, dy) in [(-3.25, -3.25), (3.25, -3.25), (-3.25, 3.25), (3.25, 3.25)] {
            painter.rect_filled(
                egui::Rect::from_center_size(c + Vec2::new(dx, dy), Vec2::splat(4.5)),
                1.0,
                ink,
            );
        }
    }
    r.on_hover_text(label)
}

/// One side of the Cloud Designs window, as a tab in its header: its icon
/// and title, the one in front in full, on a pill.
fn window_tab(ui: &mut egui::Ui, icon: crate::icons::Icon, label: &str, on: bool) -> egui::Response {
    let p = crate::theme::pal_ui(ui);
    let ink = if on { p.text } else { p.secondary };
    let g = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(14.0), ink);
    let (pad, icon_w, gap) = (8.0, 18.0, 6.0);
    let size = Vec2::new(pad + icon_w + gap + g.size().x + pad, 28.0);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, label));
    let painter = ui.painter();
    if on {
        painter.rect_filled(rect, 7.0, p.pressed);
    } else if r.hovered() {
        painter.rect_filled(rect, 7.0, p.hover);
    }
    crate::icons::paint(
        painter,
        egui::Rect::from_center_size(egui::pos2(rect.left() + pad + icon_w / 2.0, rect.center().y), Vec2::splat(icon_w)),
        icon,
        ink,
    );
    painter.galley(
        egui::pos2(rect.left() + pad + icon_w + gap, rect.center().y - g.size().y / 2.0),
        g,
        ink,
    );
    if on { r } else { r.on_hover_cursor(egui::CursorIcon::PointingHand) }
}

/// The grid of pictures (Cloud Designs, This Computer): as many a row as
/// fit at least [`CARD_MIN`] wide, widened to fill the row exactly, with
/// the app's gap between items. How many a row, and each card's size: its
/// picture square, its name under it.
pub(crate) const CARD_MIN: f32 = 140.0;
pub(crate) const CARD_NAME_H: f32 = 26.0;
pub(crate) fn grid_cards(width: f32) -> (usize, Vec2) {
    let gap = crate::theme::space::S;
    let cols = ((width + gap) / (CARD_MIN + gap)).floor().max(1.0) as usize;
    let w = ((width - gap * (cols - 1) as f32) / cols as f32).floor();
    (cols, Vec2::new(w, w + CARD_NAME_H))
}

/// "12 MB": a size, in the largest unit that keeps it over one.
pub(crate) fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        // ("1 GB", not "1.0 GB".)
        format!("{:.1} GB", b / 1e9).replace(".0 GB", " GB")
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} KB", (b / 1e3).max(1.0))
    }
}

impl Studio {
    fn library_job(&mut self, device: String, job: Job) {
        let tx = self.library.tx.clone();
        let ctx = self.egui_ctx.clone();
        let base = self.library.base.clone().or_else(server);
        let no_server = crate::share::no_server();
        self.library.busy += 1;
        let _ = std::thread::Builder::new()
            .name("zigzag-my-designs".into())
            .spawn(move || {
                match base {
                    Some(base) => run(&base, device, job, &|m| {
                        let _ = tx.send(m);
                        if let Some(c) = &ctx {
                            c.request_repaint();
                        }
                    }),
                    None => {
                        let _ = tx.send(Msg::Failed(no_server));
                    }
                }
                let _ = tx.send(Msg::Done);
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
            });
    }

    /// This computer's device token, when signed in.
    fn library_device(&mut self) -> Option<String> {
        self.account.signed_in().map(|a| a.device)
    }

    /// File › Open from Cloud…
    /// The designs among the account's files: not the files of shared
    /// pages. File › Share… uploads a copy of the design for its page, and
    /// listed, that copy read as the design saved twice. A page is the
    /// design's that it was shared from, and is changed and taken down
    /// from File › Share… with that design open. What marks one: others
    /// can see it, or (made private again) it's one this computer shared.
    fn cloud_designs(&mut self, items: Vec<Item>) -> Vec<Item> {
        let pages = &self.share.store().shares;
        items
            .into_iter()
            .filter(|i| !i.shared && !pages.iter().any(|r| r.asset == i.id))
            .collect()
    }

    pub(crate) fn open_library(&mut self) {
        self.library.open = true;
        self.library.tab = crate::browse::Tab::Cloud;
        self.library.selection = Default::default();
        self.library.error = None;
        self.library.notice = None;
        // What's kept from last time, at once: the list (its pictures
        // as they come into view: see `want_library_pictures`). The
        // server's asked only for what's changed since.
        if let (Some(a), Some(dir)) = (self.account.signed_in(), self.library.cache())
            && self.library.items.is_none()
            && let Some((items, used, quota)) = kept_list(&dir, &a.email)
        {
            // (A list kept by a version that showed shared pages has them.)
            let items = self.cloud_designs(items);
            self.library.items = Some(items);
            self.library.used = used;
            self.library.quota = quota;
            self.library.changes += 1;
        }
        self.refresh_library();
    }

    /// The pictures of the designs in view (at `places` in the list) that
    /// aren't here yet: read from what's kept, off this thread. One that
    /// isn't kept is the server's to give (see `fetch_missing_thumbs`).
    /// Only what's in view: a long list's pictures aren't all read, made
    /// into textures and held for the few on screen.
    pub(crate) fn want_library_pictures(&mut self, places: &[usize]) {
        let want = self.library.thumbs_to_ask(places);
        if want.is_empty() {
            return;
        }
        let Some(dir) = self.library.cache() else {
            // (Nothing's kept on this computer.)
            for (id, _) in &want {
                if let Some(t) = self.library.thumbs.get_mut(id) {
                    (t.asked, t.missing) = (None, true);
                }
            }
            self.fetch_missing_thumbs();
            return;
        };
        for (id, _) in &want {
            if let Some(t) = self.library.thumbs.get_mut(id) {
                t.reading = true;
            }
        }
        let ctx = self.egui_ctx.clone();
        let job = (dir, want, ctx);
        let sent = self
            .library
            .kept_tx
            .as_ref()
            .is_some_and(|ch| ch.send(job.clone()).is_ok());
        if !sent {
            let (kept_tx, kept_rx) = mpsc::channel::<KeptJob>();
            let tx = self.library.tx.clone();
            if std::thread::Builder::new()
                .name("zigzag-cloud-kept".into())
                .spawn(move || {
                    while let Ok((dir, want, ctx)) = kept_rx.recv() {
                        let alive = std::cell::Cell::new(true);
                        read_kept(&dir, want, &|m| {
                            if tx.send(m).is_err() {
                                alive.set(false);
                                return;
                            }
                            if let Some(c) = &ctx {
                                c.request_repaint();
                            }
                        });
                        if !alive.get() {
                            return;
                        }
                    }
                })
                .is_ok()
            {
                let _ = kept_tx.send(job);
                self.library.kept_tx = Some(kept_tx);
            }
        }
    }

    /// Ask the server for the pictures found not to be kept here, once
    /// it's said what there is (before that, its list coming asks).
    fn fetch_missing_thumbs(&mut self) {
        if !self.library.listed {
            return;
        }
        let want = self.library.missing_to_ask();
        if !want.is_empty()
            && let Some(device) = self.library_device()
        {
            let cache = self.library.cache();
            self.library_job(device, Job::Thumbs { want, cache });
        }
    }

    /// Keep the list as it is now for the next time (off this thread).
    fn keep_library_list(&mut self) {
        let (Some(a), Some(dir), Some(items)) =
            (self.account.signed_in(), self.library.cache(), self.library.items.clone())
        else {
            return;
        };
        let (used, quota) = (self.library.used, self.library.quota);
        use std::sync::atomic::Ordering;
        let asked = KEEP_ASKED.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = std::thread::Builder::new()
            .name("zigzag-cloud-keep".into())
            .spawn(move || {
                let _one = KEEPING.lock();
                // (A later list has been asked to be kept: that one.)
                if KEEP_ASKED.load(Ordering::SeqCst) == asked {
                    keep_list(&dir, &a.email, &items, used, quota);
                }
            });
    }

    fn refresh_library(&mut self) {
        // (A picture that didn't come from the server is asked for again.
        // Not one being read from what's kept here: it's on its way, and
        // says so itself if it isn't kept after all.)
        if self.library.busy == 0 {
            for t in self.library.thumbs.values_mut().filter(|t| !t.reading) {
                t.asked = None;
            }
        }
        if let Some(device) = self.library_device() {
            self.library_job(device, Job::List);
        }
    }

    /// The design in front is one of yours on zigzag.diy (opened from My
    /// Designs, or saved to it).
    pub(crate) fn in_library(&mut self) -> bool {
        match self.ed.doc.path.clone() {
            Some(p) => self.library.links().get(&p).is_some(),
            None => false,
        }
    }

    /// File › Save to Cloud: the design in front, into your account
    /// (saved first: into ZigZag's folder if it never was).
    pub(crate) fn save_to_library(&mut self) {
        if self.library_device().is_none() {
            self.ws.status = tr("Sign in to keep designs in the cloud.").into();
            self.open_settings(crate::settings::Section::Account);
            return;
        }
        let path = match self.ed.doc.path.clone() {
            Some(p) => p,
            None => {
                let root = self.library.copies.clone().or_else(copies_dir);
                let Some(root) = root else {
                    self.ws.status = tr("Couldn't find ZigZag's folder to save it in.").into();
                    return;
                };
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis());
                let name = if self.ed.doc.name.is_empty() {
                    "Design".to_string()
                } else {
                    self.ed.doc.name.clone()
                };
                let p = copy_path(&root, &format!("new-{stamp}"), &name);
                if let Some(dir) = p.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                p
            }
        };
        if !self.save(Some(&path)) {
            return;
        }
        // (Saving one that's linked already uploads it: see `after_save`.)
        if self.library.links().get(&path).is_none() {
            self.upload_to_library(&path, None, None, false);
        }
    }

    /// Called when the document in front was saved at `path`: a design of
    /// yours goes up to your account too.
    pub(crate) fn library_after_save(&mut self, path: &Path) {
        let Some(link) = self.library.links().get(path).cloned() else {
            return;
        };
        self.upload_to_library(path, Some(link.asset), Some(link.etag), false);
    }

    fn upload_to_library(&mut self, path: &Path, asset: Option<String>, etag: Option<String>, force: bool) {
        let Some(device) = self.library_device() else {
            self.ws.status = tr("Saved here. Sign in to update it in the cloud too.").into();
            return;
        };
        // One upload of a file at a time: a save during one goes up after it.
        if let Some(up) = self.library.uploading.get_mut(path) {
            up.again = true;
            return;
        }
        // What goes up is the file as saved at `path`, which is what its
        // fingerprint is of: not the document in front, which may have been
        // changed since (those changes go up when they're saved).
        let (svg, sum) = match std::fs::read(path)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| saved_upload_svg(&bytes))
        {
            Ok(prepared) => prepared,
            Err(e) => {
                self.ws.status = tr!("Couldn't upload it: {error}", error = e);
                return;
            }
        };
        // Its picture and stitch plan are the document's in front: planned
        // now (a save comes before the planner has caught up), and left out
        // when the document has moved on from the file, rather than sent
        // as stitches the file doesn't have.
        let mut unplanned = false;
        let parts = if self.ed.modified {
            self.upload_parts(svg).design_only()
        } else {
            // (The design itself is saved whatever its stitches do.)
            unplanned = self.require_plan().is_err();
            self.upload_parts(svg)
        };
        let name = if self.ed.doc.name.is_empty() {
            "Design".to_string()
        } else {
            self.ed.doc.name.clone()
        };
        self.library.uploading.insert(path.to_path_buf(), Upload { sum, again: false, unplanned });
        self.library_job(
            device,
            Job::Save {
                file: path.to_path_buf(),
                asset,
                etag,
                force,
                name,
                parts,
            },
        );
    }

    /// What the server said, once a frame.
    pub(crate) fn take_library_news(&mut self, ctx: &egui::Context) {
        // Pictures found not to be kept here: asked of the server together,
        // once this frame's news is in (not a job for each).
        let mut missing = false;
        while let Ok(m) = self.library.rx.try_recv() {
            match m {
                Msg::Done => {
                    self.library.busy = self.library.busy.saturating_sub(1);
                }
                Msg::Failed(why) => {
                    self.ws.status = tr!("Cloud: {why}", why = why);
                    self.library.error = Some(why);
                }
                Msg::UploadFailed { file, why } => {
                    self.ws.status = tr!("Cloud: {why}", why = why);
                    self.library.error = Some(why);
                    // (It can be saved again; its link still says what's
                    // there, so its changes here are known to be its own.)
                    self.library.uploading.remove(&file);
                }
                Msg::Listed { items, used, quota } => {
                    let items = self.cloud_designs(items);
                    self.library.selection.retain_keys(items.iter().map(|item| &item.id));
                    self.library.items = Some(items);
                    self.library.used = used;
                    self.library.quota = quota;
                    self.library.changes += 1;
                    self.library.listed = true;
                    self.keep_library_list();
                    self.fetch_missing_thumbs();
                }
                Msg::Thumb { id, etag, image } => {
                    let tex = ctx.load_texture(
                        format!("my-designs-{id}"),
                        color_image(&image),
                        egui::TextureOptions::LINEAR,
                    );
                    self.library.thumb_tick += 1;
                    let tick = self.library.thumb_tick;
                    let t = self.library.thumbs.entry(id).or_default();
                    if t.asked.as_ref() == Some(&etag) {
                        t.asked = None;
                    }
                    (t.reading, t.missing) = (false, false);
                    t.used = tick;
                    t.tex = Some((etag, tex));
                    self.library.trim_thumbs();
                }
                Msg::NoThumb(id) => {
                    // (Not kept here: the server's to give, once it's said
                    // what there is. Before that, its list asks for it.)
                    if let Some(t) = self.library.thumbs.get_mut(&id) {
                        t.asked = None;
                        (t.reading, t.missing) = (false, true);
                    }
                    missing = true;
                }
                Msg::Opened(item, bytes) => self.opened_from_library(&item, &bytes),
                Msg::Saved { file, asset, etag, note } => {
                    // In step as it went up (saved again since, it has
                    // changes of its own).
                    let up = self.library.uploading.remove(&file);
                    let sum = up.map_or_else(|| sum_of(&file), |u| u.sum);
                    self.library.links().set_sum(&file, &asset, &etag, sum);
                    // (Its new picture, the next time the window lists it:
                    // it's a new version.)
                    let again = up.is_some_and(|u| u.again);
                    if again && self.ed.doc.path.as_deref() == Some(file.as_path()) {
                        self.upload_to_library(&file, Some(asset), Some(etag), false);
                    } else if again {
                        self.ws.status = tr!(
                            "{file} was saved again while it went up: save it once more to put that in the cloud too.",
                            file = file.file_name().unwrap_or_default().to_string_lossy()
                        );
                    } else if let Some(why) = note.or_else(|| {
                        up.is_some_and(|u| u.unplanned).then(|| tr("the stitches couldn't be planned").to_string())
                    }) {
                        self.ws.status = tr!("Saved to the cloud, but not all of it: {why}", why = why);
                    } else {
                        self.ws.status = tr("Saved to the cloud.").into();
                    }
                    if self.library.open {
                        self.refresh_library();
                    }
                }
                Msg::Conflict { file, asset } => {
                    self.library.uploading.remove(&file);
                    self.library.conflict = Some(Conflict { file, asset, theirs: None });
                }
                Msg::Deleted(id) => {
                    self.library.links().forget_asset(&id);
                    if let Some(items) = &mut self.library.items {
                        items.retain(|i| i.id != id);
                        self.library.selection.retain_keys(items.iter().map(|item| &item.id));
                    }
                    self.library.changes += 1;
                    self.library.thumbs.remove(&id);
                    self.keep_library_list();
                }
            }
        }
        // (The server's to give, once it's said what there is. Before
        // that, its list asks for them.)
        if missing {
            self.fetch_missing_thumbs();
        }
        if self.library.busy == 0 && self.library.conflict.is_none()
            && let Some(item) = self.library.pending_opens.pop_front()
        {
            self.open_from_cloud(item);
            ctx.request_repaint();
        }
    }

    /// The tab open on a file that's cloud design `asset`, with the file.
    fn tab_of_asset(&mut self, asset: &str) -> Option<(usize, PathBuf)> {
        let files: Vec<PathBuf> = self
            .library
            .links()
            .map
            .iter()
            .filter(|(_, l)| l.asset == asset)
            .map(|(f, _)| PathBuf::from(f))
            .collect();
        files
            .into_iter()
            .find_map(|f| self.tab_with_path(&f).map(|i| (i, f)))
    }

    /// Open `item` from the cloud. One that's open in a tab already, as
    /// the version the cloud has, is brought to the front as it is (its
    /// unsaved changes and its undo history with it): nothing is fetched.
    /// Otherwise it's downloaded, and opened when it arrives.
    pub(crate) fn open_from_cloud(&mut self, item: Item) {
        if let Some((tab, file)) = self.tab_of_asset(&item.id)
            && item.etag.is_some()
            && self.library.links().get(&file).map(|l| &l.etag) == item.etag.as_ref()
        {
            if tab != self.active_tab() {
                self.switch_tab(tab);
            }
            self.library.open = false;
            self.ws.status = tr!("{name} is open already.", name = item.name);
            return;
        }
        if let Some(device) = self.library_device() {
            self.ws.status = tr!("Opening {name}…", name = item.name);
            self.library_job(device, Job::Open(item));
        }
    }

    /// A design downloaded from your account: kept as a copy here, linked
    /// to it, and opened.
    fn opened_from_library(&mut self, item: &Item, bytes: &[u8]) {
        // Theirs chosen already (a refused save): into the file it was for.
        if let Some(path) = self.library.take_theirs.remove(&item.id) {
            self.library.open = false;
            self.take_theirs(&path, item, bytes, true);
            return;
        }
        let Some(root) = self.library.copies.clone().or_else(copies_dir) else {
            return;
        };
        // The file here that's this design already (saved to the cloud from
        // where it is, say), rather than a second copy of it; else its copy
        // in ZigZag's folder.
        let copy = copy_path(&root, &item.id, &item.name);
        // (The one that's open in a tab first: it's that tab it goes to,
        // not a second one beside it.)
        let path = match self.tab_of_asset(&item.id) {
            Some((_, file)) => file,
            None => self.library.links().file_of(&item.id, &copy).unwrap_or(copy),
        };
        self.library.open = false;
        let theirs = item.etag.clone().unwrap_or_default();
        let link = self.library.links().get(&path).cloned();
        // Changed here: unsaved in a tab, or saved but never gone up (no
        // link: it can't be told, unless it's theirs already).
        let on_disk = sum_of(&path);
        let changed_here = self.has_unsaved(&path)
            || (path.exists()
                && on_disk != sum_of_bytes(bytes)
                && link.as_ref().is_none_or(|l| l.sum != on_disk));
        let changed_there = link.as_ref().is_none_or(|l| l.etag != theirs);
        if !changed_here && !changed_there && path.exists() {
            // This version is already kept here. Its local reference images
            // deliberately aren't in the server's SVG.
            self.load(&path);
            return;
        }
        match (changed_here, changed_there) {
            (false, _) => self.take_theirs(&path, item, bytes, false),
            // Only here: yours, which goes up as a save would have.
            (true, false) => self.keep_mine_opened(&path, item.id.clone(), theirs),
            (true, true) => {
                self.library.conflict = Some(Conflict {
                    file: path,
                    asset: item.id.clone(),
                    theirs: Some((item.clone(), bytes.to_vec())),
                });
            }
        }
    }

    /// The tab with `path` has unsaved changes.
    fn has_unsaved(&self, path: &Path) -> bool {
        self.tab_with_path(path)
            .is_some_and(|i| self.tab_infos().get(i).is_some_and(|t| t.modified))
    }

    /// Theirs into `path` and in front. With `keep_mine`, yours is kept
    /// beside it first (and in a tab of its own), unless it's theirs too.
    fn take_theirs(&mut self, path: &Path, item: &Item, bytes: &[u8], keep_mine: bool) {
        let theirs = item.etag.clone().unwrap_or_default();
        let unsaved = self.has_unsaved(path);
        let tab = self.tab_with_path(path);
        if let Some(i) = tab
            && i != self.active_tab()
        {
            self.switch_tab(i);
        }
        // Build and validate everything before changing the original or its link.
        let mut keep_mine = keep_mine;
        let incoming = (|| -> anyhow::Result<Option<String>> {
            // (Only a file with a picture in it has one to carry over:
            // any other is theirs as it came, read once, when it's opened.)
            let local = if unsaved {
                (!self.ed.doc.references.is_empty()).then(|| self.ed.doc.clone())
            } else if std::fs::read(path)
                .is_ok_and(|b| b.windows(5).any(|w| w.eq_ignore_ascii_case(b"image")))
            {
                Some(zigzag::document::Document::open(path)?)
                    .filter(|d| !d.references.is_empty())
            } else {
                None
            };
            let Some(local) = local else {
                return Ok(None);
            };
            let xml = std::str::from_utf8(bytes)?;
            let mut doc = zigzag::document::Document::from_svg(xml, &item.name, None)?;
            if doc.merge_references_from(&local).is_err() {
                // A picture that can't be put in theirs (one a pattern or a
                // filter draws has no place of its own): yours is kept
                // beside theirs, pictures and all, rather than this update
                // never being taken.
                keep_mine = true;
                return Ok(None);
            }
            let svg = doc.to_svg()?;
            // Validate the merged file too, before it takes the original's place.
            zigzag::document::Document::from_svg(&svg, &item.name, None)?;
            Ok(Some(svg))
        })();
        let incoming = match incoming {
            Ok(svg) => svg,
            Err(e) => {
                self.library.error = Some(format!("Couldn't keep a copy of it: {e}"));
                return;
            }
        };
        let bytes = incoming.as_ref().map_or(bytes, |svg| svg.as_bytes());
        // Yours: the tab's unsaved changes and all, else the file.
        let mine = if !keep_mine {
            None
        } else if unsaved {
            match self.ed.doc.to_svg() {
                Ok(svg) => Some(svg),
                Err(e) => {
                    self.library.error = Some(format!("Couldn't keep yours beside it: {e}"));
                    return;
                }
            }
        } else {
            match std::fs::read_to_string(path).map_err(anyhow::Error::from) {
                Ok(svg) => Some(svg),
                Err(e) => {
                    self.library.error = Some(format!("Couldn't keep yours beside it: {e}"));
                    return;
                }
            }
        };
        let aside = match mine {
            Some(m) if sum_of_bytes(m.as_bytes()) != sum_of_bytes(bytes) => {
                let a = aside_path(path);
                if let Err(e) = std::fs::write(&a, m) {
                    self.library.error = Some(format!("Couldn't keep yours beside it: {e}"));
                    return;
                }
                Some(a)
            }
            _ => None,
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let write = (|| -> anyhow::Result<()> {
            let target = if path.is_symlink() {
                std::fs::canonicalize(path)?
            } else {
                path.to_owned()
            };
            crate::session::write_atomic(&target, std::str::from_utf8(bytes)?)?;
            Ok(())
        })();
        if let Err(e) = write {
            self.library.error = Some(format!("Couldn't keep a copy of it: {e}"));
            return;
        }
        self.library.links().set(path, &item.id, &theirs);
        if tab.is_some() {
            // (In front: read again, its edits now kept beside it.)
            self.ed.modified = false;
            self.revert_from_disk();
        } else {
            self.load(path);
        }
        if let Some(a) = aside {
            // Yours in a tab too, then theirs back in front.
            self.load(&a);
            if let Some(i) = self.tab_with_path(path) {
                self.switch_tab(i);
            }
            self.ws.status = tr!(
                "Opened theirs. Yours is kept beside it as {file}.",
                file = a.file_name().unwrap_or_default().to_string_lossy()
            );
        }
    }

    /// Yours kept over a newer `theirs`, opened from the cloud: in front,
    /// and up it goes in theirs' place (or with its next save, if it has
    /// unsaved changes).
    fn keep_mine_opened(&mut self, path: &Path, asset: String, theirs: String) {
        self.load(path);
        // (Changes here as they were: it's over `theirs` they go up.)
        let sum = self.library.links().get(path).map_or(0, |l| l.sum);
        self.library.links().set_sum(path, &asset, &theirs, sum);
        if self.ed.doc.path.as_deref() == Some(path) && !self.ed.modified {
            self.upload_to_library(path, Some(asset), Some(theirs), false);
        } else {
            self.ws.status = tr("This copy has changes that haven't gone up yet: save it to put them in the cloud.").into();
        }
    }

    /// Read the document in front again from its file.
    fn revert_from_disk(&mut self) {
        if let Some(p) = self.ed.doc.path.clone()
            && let Ok(doc) = zigzag::document::Document::open(&p)
        {
            self.set_document(doc);
        }
    }

    /// The window, and the question when a design was changed elsewhere.
    pub fn library_window(&mut self, ctx: &egui::Context) {
        self.take_library_news(ctx);
        self.take_browse_news(ctx);
        self.library_conflict(ctx);
        if !self.library.open {
            return;
        }
        // Browse can also reach a paired stick when the document uses a Skitch.
        self.update_connect(ctx, true);
        let recent = self.library.tab == crate::browse::Tab::Recent;
        let computer = self.library.tab == crate::browse::Tab::Computer;
        let local = !matches!(self.library.tab, crate::browse::Tab::Cloud);
        let mut tab: Option<crate::browse::Tab> = None;
        let mut browse: Option<crate::browse::Do> = None;
        let signed_in = self.account.signed_in();
        let p = crate::theme::pal(ctx);
        let mut close = false;
        let mut delete: Option<Item> = None;
        let mut save_this = false;
        let mut refresh = false;
        let mut sign_in = false;
        let mut as_list: Option<bool> = None;
        let mut sort_by: Option<Sort> = None;
        // The designs drawn this frame (their places in the list): the
        // ones whose pictures are wanted.
        let mut in_view: Vec<usize> = Vec::new();
        let order = self.library.ordered();
        let now = now_ms();
        let id = egui::Id::unique("my-designs");
        let shown = crate::dialog::show_with(ctx, id, crate::dialog::Place::Center, 16, |ui| {
            let width = (ctx.content_rect().width() - 80.0).clamp(300.0, WINDOW_W);
            ui.set_width(width);
            // A height of its own, whatever's in it: it doesn't jump from
            // one side to the other, or as a folder fills in; the footer
            // stays at its foot.
            let win_h = (ctx.content_rect().height() - 120.0).clamp(240.0, WINDOW_H);
            ui.set_min_height(win_h);
            ui.set_max_height(win_h);
            let foot_at = ui.cursor().top() + win_h - FOOT_H;
            ui.horizontal(|ui| {
                // Its sides, as tabs: an icon and a title, the one in
                // front in full.
                for (t, icon, label) in [
                    (crate::browse::Tab::Recent, crate::icons::Icon::History, tr("Recent")),
                    (crate::browse::Tab::Computer, crate::icons::Icon::Computer, tr("This Computer")),
                    (crate::browse::Tab::Cloud, crate::icons::Icon::Cloud, tr("Cloud Designs")),
                ] {
                    let on = self.library.tab == t;
                    if window_tab(ui, icon, label, on).clicked() && !on {
                        tab = Some(t);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::theme::icon_button(ui, crate::icons::Icon::Close, tr("Close"), false, 22.0)
                        .clicked()
                    {
                        close = true;
                    }
                    if local {
                        browse = self.browse_header(ui);
                    } else if self.library.busy > 0 {
                        ui.spinner();
                    } else if signed_in.is_some() && ui.small_button(tr("Refresh")).clicked() {
                        refresh = true;
                    }
                    if signed_in.is_some() || local {
                        // As a list or as pictures, and sorted by what (as a
                        // folder's window has them).
                        ui.add_space(crate::theme::space::S);
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if view_button(ui, true, self.library.list).clicked() {
                                as_list = Some(true);
                            }
                            if view_button(ui, false, !self.library.list).clicked() {
                                as_list = Some(false);
                            }
                        });
                        // (The newest first, as they were opened.)
                        if !recent {
                            egui::ComboBox::from_id_salt("cloud-sort")
                                .selected_text(self.library.sort.label())
                                .width(84.0)
                                .show_ui(ui, |ui| {
                                    for s in Sort::ALL {
                                        if ui.selectable_label(self.library.sort == s, s.label()).clicked()
                                            && self.library.sort != s
                                        {
                                            sort_by = Some(s);
                                        }
                                    }
                                })
                                .response
                                .on_hover_text(tr("What the designs are sorted by"));
                        }
                    }
                });
            });
            // The top bar's foot.
            ui.add_space(crate::theme::space::XS);
            ui.separator();
            ui.add_space(crate::theme::space::XS);
            if recent {
                if let Some(d) = self.recent_body(ui, width, foot_at) {
                    browse = Some(d);
                }
                return;
            }
            if computer {
                if let Some(d) = self.browse_body(ui, width, foot_at) {
                    browse = Some(d);
                }
                return;
            }
            let Some(account) = &signed_in else {
                // Signed out: what the cloud is for, that it's free and how
                // much it holds, and Sign In, in the middle of the window.
                let room = foot_at + FOOT_H - ui.cursor().top();
                ui.add_space(((room - SIGNED_OUT_H) / 2.0).max(0.0));
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(104.0), Sense::hover());
                    crate::icons::paint(ui.painter(), r, crate::icons::Icon::Cloud, p.secondary);
                    ui.add_space(crate::theme::space::S);
                    ui.label(egui::RichText::new(tr("Keep your designs in the cloud")).size(17.0).color(p.text));
                    ui.add_space(crate::theme::space::S);
                    ui.scope(|ui| {
                        ui.set_max_width(380.0);
                        ui.label(
                            egui::RichText::new(tr!(
                                "Free with a zigzag.diy account: {size} for your designs, to open on any computer signed in to it.",
                                size = size_text(FREE_CLOUD_BYTES)
                            ))
                            .size(13.0)
                            .color(p.secondary),
                        );
                    });
                    ui.add_space(crate::theme::space::M + crate::theme::space::S);
                    sign_in = crate::dialog::primary(ui, tr("Sign In…"), true).clicked();
                });
                return;
            };
            if let Some(e) = &self.library.error {
                ui.colored_label(p.warning, e);
                ui.add_space(crate::theme::space::S);
            }
            self.browse_shortcuts(ui);
            let mut selection = std::mem::take(&mut self.library.selection);
            match &self.library.items {
                None => {
                    crate::theme::caption(ui, tr("Getting your designs…"));
                }
                Some(items) if items.is_empty() => {
                    crate::theme::caption(
                        ui,
                        tr("Nothing here yet. Save to Cloud puts the design in front here, to open anywhere you're signed in."),
                    );
                }
                // (Only the rows in view are laid out and drawn, however
                // many designs there are.)
                Some(items) => {
                    let as_list = self.library.list;
                    if as_list {
                        let (by, reversed) = (self.library.sort, self.library.reversed);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            let name_w = width - LIST_WHEN_W - LIST_SIZE_W - LIST_END_W;
                            // (Name's heading over the names, past the pictures.)
                            for (s, label, w, inset) in [
                                (Sort::Name, tr("Name"), name_w, 4.0 + LIST_PIC + 8.0),
                                (Sort::Recent, tr("Modified"), LIST_WHEN_W, 0.0),
                                (Sort::Size, tr("Size"), LIST_SIZE_W, 0.0),
                            ] {
                                if column_heading(ui, label, w, inset, (by == s).then_some(reversed)).clicked() {
                                    sort_by = Some(s);
                                }
                            }
                        });
                        ui.add_space(2.0);
                    }
                    let (columns, cell, gap) = if as_list {
                        (1, Vec2::new(width, LIST_ROW_H), 0.)
                    } else {
                        let (cols, card) = grid_cards(width);
                        (cols, card, crate::theme::space::S)
                    };
                    let height = (foot_at - ui.cursor().top()).max(60.);
                    let rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(width, height));
                    let area = ui.interact(rect, ui.scope_id().with("cloud-select"), Sense::click_and_drag());
                    if area.clicked() {
                        selection = Default::default();
                    }
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = gap;
                        egui::ScrollArea::vertical()
                            .id_salt(("cloud-files", as_list))
                            .max_height(height)
                            .auto_shrink([false, false])
                            .show_rows(ui, cell.y, order.len().div_ceil(columns), |ui, rows| {
                                let origin = ui.cursor().min - Vec2::new(0., rows.start as f32 * (cell.y + gap));
                                let key = |i: usize| Some(&items[i].id);
                                let highlight = selection.drag_files(ui, &area, origin, columns, cell, gap, &order, key);
                                for row in rows {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = gap;
                                        for &i in &order[row * columns..((row + 1) * columns).min(order.len())] {
                                            let item = &items[i];
                                            in_view.push(i);
                                            let selected = selection.files.contains(&item.id);
                                            let (r, off) = if as_list {
                                                self.library_row(ui, item, width, now, selected)
                                            } else {
                                                self.library_card(ui, item, cell, selected)
                                            };
                                            if off {
                                                delete = Some(item.clone());
                                                continue;
                                            }
                                            if selection.clicked(&r, &item.id, &order, key) {
                                                browse = Some(crate::browse::Do::Open);
                                            }
                                            r.context_menu(|ui| {
                                                if ui.button(tr("Open")).clicked() {
                                                    browse = Some(crate::browse::Do::Open);
                                                }
                                                if self.browse_send_menu(ui) {
                                                    browse = Some(crate::browse::Do::PickDevice);
                                                }
                                                if selection.files.len() == 1 && ui.button(tr("Delete from Cloud…")).clicked() {
                                                    delete = Some(item.clone());
                                                }
                                            });
                                        }
                                    });
                                }
                                if let Some(rect) = highlight {
                                    ui.painter().rect_filled(rect, 2., p.accent.linear_multiply(0.12));
                                    ui.painter().rect_stroke(rect, 2., egui::Stroke::new(1., p.accent), egui::StrokeKind::Inside);
                                }
                            });
                    });
                }
            }
            self.library.selection = selection;
            ui.add_space((foot_at - ui.cursor().top()).max(0.0));
            ui.add_space(crate::theme::space::S);
            ui.separator();
            ui.add_space(crate::theme::space::S);
            let count = self.library.selection.files.len();
            if count > 0 {
                if let Some(action) = self.browse_actions(ui, count, tr!("{n} selected", n = count), false) {
                    browse = Some(action);
                }
                return;
            }
            footer_row(ui, |ui| {
                crate::theme::caption(
                    ui,
                    if self.library.quota > 0 {
                        tr!(
                            "{account} · {used} of {quota} used",
                            account = account.email,
                            used = size_text(self.library.used),
                            quota = size_text(self.library.quota)
                        )
                    } else {
                        account.email.clone()
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let here = !self.ed.doc.shapes.is_empty();
                    let label = if self.in_library() {
                        tr("Save Changes")
                    } else {
                        tr("Save This Design Here")
                    };
                    if ui.add_enabled(here, egui::Button::new(label)).clicked() {
                        save_this = true;
                    }
                });
            });
        });
        #[cfg(test)]
        {
            self.library.drawn = Some(shown.response.rect);
        }
        if self.browse_send_open() {
            return;
        }
        // Delete: asked first.
        let was_confirming = self.library.confirm_delete.is_some();
        if let Some(item) = self.library.confirm_delete.clone() {
            let mut answer = None;
            crate::dialog::show(ctx, egui::Id::unique("my-designs-delete"), crate::dialog::Place::Center, |ui| {
                crate::dialog::heading(ui, &tr!("Delete “{name}” from the cloud?", name = item.name));
                crate::dialog::body(
                    ui,
                    tr("It's taken off zigzag.diy, with its earlier versions and any page it's shared on. A copy open here stays on this computer."),
                );
                crate::dialog::buttons(ui, |ui| {
                    if crate::dialog::primary(ui, tr("Delete"), true).clicked() {
                        answer = Some(true);
                    }
                    if crate::dialog::secondary(ui, tr("Cancel")).clicked()
                        || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                    {
                        answer = Some(false);
                    }
                });
            });
            if let Some(yes) = answer {
                self.library.confirm_delete = None;
                if yes && let Some(device) = self.library_device() {
                    self.library_job(device, Job::Delete(item.id));
                }
            }
        }
        if shown.should_close() && !was_confirming {
            close = true;
        }
        if let Some(item) = delete {
            self.library.confirm_delete = Some(item);
        }
        if let Some(action) = browse {
            if local {
                self.browse_do(action);
            } else {
                let items = self.library.items.as_deref().unwrap_or_default();
                let selected: Vec<_> = order.iter().map(|&i| &items[i])
                    .filter(|item| self.library.selection.files.contains(&item.id)).cloned().collect();
                match action {
                    crate::browse::Do::PickDevice => self.open_cloud_send(selected),
                    crate::browse::Do::Open => {
                        self.library.open = false;
                        self.clear_browse_queue();
                        self.library.pending_opens.extend(selected);
                        ctx.request_repaint();
                    }
                    _ => unreachable!(),
                }
            }
        }
        if let Some(t) = tab {
            self.library.tab = t;
            match t {
                crate::browse::Tab::Recent => {
                    self.library.selection = Default::default();
                    self.clear_browse_queue();
                    self.open_recent_gallery();
                }
                crate::browse::Tab::Computer => {
                    self.library.selection = Default::default();
                    self.open_browse();
                }
                crate::browse::Tab::Cloud => {
                    self.clear_browse_queue();
                    self.open_library();
                }
            }
        }
        if save_this {
            self.save_to_library();
        }
        if refresh {
            self.refresh_library();
        }
        if let Some(list) = as_list
            && list != self.library.list
        {
            self.library.list = list;
            self.library.keep_view();
        }
        if let Some(s) = sort_by {
            self.library.sort_by(s);
        }
        self.want_library_pictures(&in_view);
        if sign_in {
            self.library.open = false;
            self.clear_browse_queue();
            self.open_settings(crate::settings::Section::Account);
        } else if close {
            self.library.open = false;
            self.clear_browse_queue();
        }
    }

    /// One design in the window: its picture over its name.
    /// One design: its picture and name, and with the pointer over it a
    /// trash can at its corner (over the picture: nothing moves). The
    /// card's response, and whether the trash can was clicked.
    fn library_card(&self, ui: &mut egui::Ui, item: &Item, size: Vec2, selected: bool) -> (egui::Response, bool) {
        let p = crate::theme::pal_ui(ui);
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &item.name));
        let painter = ui.painter();
        let pic = egui::Rect::from_min_size(rect.min, Vec2::splat(size.x));
        painter.rect_filled(pic, 8.0, if r.hovered() { p.hover } else { p.dock });
        let edge = if selected {
            egui::Stroke::new(2.5, p.accent)
        } else {
            egui::Stroke::new(1., p.separator)
        };
        painter.rect_stroke(pic, 8.0, edge, egui::StrokeKind::Inside);
        self.paint_thumb(painter, item, pic.shrink(crate::theme::space::M));
        let mut job = egui::text::LayoutJob::simple_singleline(
            item.name.clone(),
            egui::FontId::proportional(12.0),
            p.text,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(size.x - 4.0);
        let g = painter.layout_job(job);
        painter.galley(egui::pos2(rect.left() + 2.0, pic.bottom() + crate::theme::space::S), g, p.text);
        // The trash can, at the picture's top right corner.
        let off = self.library_trash(ui, item, egui::pos2(pic.right() - 18.0, pic.top() + 18.0), rect, 13.0);
        let r = r.on_hover_text(item.name.clone());
        (r, off)
    }

    /// A design's picture, as large as fits in `within`.
    pub(crate) fn paint_thumb(&self, painter: &egui::Painter, item: &Item, within: egui::Rect) {
        let Some((_, tex)) = self.library.thumbs.get(&item.id).and_then(|t| t.tex.as_ref()) else {
            return;
        };
        let s = tex.size_vec2();
        let k = (within.width() / s.x).min(within.height() / s.y);
        painter.image(
            tex.id(),
            egui::Rect::from_center_size(within.center(), s * k),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    /// A design's trash can, shown with the pointer over `over` (its card
    /// or row): a dark disc, red under the pointer, with the can in
    /// white. Whether it was clicked.
    fn library_trash(
        &self,
        ui: &mut egui::Ui,
        item: &Item,
        at: egui::Pos2,
        over: egui::Rect,
        radius: f32,
    ) -> bool {
        let p = crate::theme::pal_ui(ui);
        let bin = egui::Rect::from_center_size(at, Vec2::splat(radius * 2.0));
        let bin_r = ui.interact(bin, egui::Id::unique(("cloud-design-delete", &item.id)), Sense::click());
        bin_r.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                tr!("Delete “{name}” from the cloud…", name = item.name),
            )
        });
        let bin_r = bin_r.on_hover_text(tr("Delete from Cloud…"));
        if ui.rect_contains_pointer(over) {
            let painter = ui.painter();
            let fill = if bin_r.hovered() {
                p.error
            } else {
                Color32::from_black_alpha(150)
            };
            painter.circle_filled(bin.center(), radius, fill);
            crate::icons::paint(
                painter,
                egui::Rect::from_center_size(bin.center(), Vec2::splat(radius + 1.0)),
                crate::icons::Icon::Trash,
                Color32::WHITE,
            );
        }
        bin_r.clicked()
    }

    /// One design as a row of the list: its picture, small, its name, when
    /// it last changed and how big it is, and with the pointer over it a
    /// trash can at its end. The row's response, and whether the trash can
    /// was clicked.
    fn library_row(&self, ui: &mut egui::Ui, item: &Item, width: f32, now: u64, selected: bool) -> (egui::Response, bool) {
        let p = crate::theme::pal_ui(ui);
        let (rect, r) = ui.allocate_exact_size(Vec2::new(width, LIST_ROW_H), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &item.name));
        if !ui.is_rect_visible(rect) {
            return (r, false);
        }
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, 6.0, ui.visuals().selection.bg_fill);
        } else if r.hovered() {
            painter.rect_filled(rect, 6.0, p.hover);
        }
        let pic = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 4.0 + LIST_PIC / 2.0, rect.center().y),
            Vec2::splat(LIST_PIC),
        );
        painter.rect_filled(pic, 4.0, p.dock);
        painter.rect_stroke(pic, 4.0, egui::Stroke::new(1.0, p.separator), egui::StrokeKind::Inside);
        self.paint_thumb(painter, item, pic.shrink(2.0));
        let when_x = rect.right() - LIST_END_W - LIST_SIZE_W - LIST_WHEN_W;
        let text = |x: f32, room: f32, s: String, color: Color32| {
            let color = if selected { ui.visuals().selection.stroke.color } else { color };
            let mut job = egui::text::LayoutJob::simple_singleline(s, egui::FontId::proportional(12.0), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room);
            let g = painter.layout_job(job);
            painter.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, color);
        };
        let name_x = pic.right() + 8.0;
        text(name_x, when_x - name_x - 8.0, item.name.clone(), p.text);
        text(when_x, LIST_WHEN_W - 8.0, when_text(item.updated, now), p.secondary);
        text(when_x + LIST_WHEN_W, LIST_SIZE_W - 4.0, size_text(item.size), p.secondary);
        let off = self.library_trash(
            ui,
            item,
            egui::pos2(rect.right() - LIST_END_W / 2.0, rect.center().y),
            rect,
            11.0,
        );
        let r = r.on_hover_text(item.name.clone());
        (r, off)
    }

    /// Changed somewhere else since this computer last had it: which to keep.
    fn library_conflict(&mut self, ctx: &egui::Context) {
        let Some(c) = self.library.conflict.clone() else {
            return;
        };
        let mut answer = None;
        crate::dialog::show(ctx, egui::Id::unique("my-designs-conflict"), crate::dialog::Place::Center, |ui| {
            crate::dialog::heading(ui, tr("This design was changed on another computer"));
            crate::dialog::body(
                ui,
                if c.theirs.is_some() {
                    tr("It was saved somewhere else since this computer had it, and the copy here has changes of its own. Keep yours to put it in the cloud over theirs (theirs stays among its earlier versions on zigzag.diy), or open theirs (yours is kept beside it, as a copy).")
                } else {
                    tr("Since you opened it here, it was saved somewhere else. Keep yours to put it in the cloud over theirs (theirs stays among its earlier versions on zigzag.diy), or open theirs (yours is kept beside it, as a copy).")
                },
            );
            crate::dialog::buttons(ui, |ui| {
                if crate::dialog::primary(ui, tr("Keep Mine"), true).clicked() {
                    answer = Some(true);
                }
                if crate::dialog::secondary(ui, tr("Open Theirs")).clicked() {
                    answer = Some(false);
                }
            });
        });
        let Some(mine) = answer else { return };
        self.library.conflict = None;
        self.resolve_conflict(c, mine);
    }

    /// The answer to a conflict: yours (`mine`) or theirs.
    pub(crate) fn resolve_conflict(&mut self, c: Conflict, mine: bool) {
        match (c.theirs, mine) {
            // Opened from the cloud: both are here to choose from.
            (Some((item, _)), true) => {
                let theirs = item.etag.clone().unwrap_or_default();
                self.keep_mine_opened(&c.file, c.asset, theirs);
            }
            (Some((item, bytes)), false) => self.take_theirs(&c.file, &item, &bytes, true),
            // A refused save: yours goes up over theirs (the design in
            // front is what goes up, so it must still be the one)…
            (None, true) => {
                if self.ed.doc.path.as_deref() != Some(c.file.as_path()) {
                    self.ws.status = tr!(
                        "{file} is no longer in front: save it again there to choose.",
                        file = c.file.file_name().unwrap_or_default().to_string_lossy()
                    );
                    return;
                }
                self.upload_to_library(&c.file, Some(c.asset), None, true);
            }
            // …or theirs comes down into its file, yours kept beside it.
            (None, false) => {
                let Some(device) = self.library_device() else { return };
                let name = c.file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                self.library.take_theirs.insert(c.asset.clone(), c.file);
                self.library_job(
                    device,
                    Job::Open(Item {
                        id: c.asset,
                        name,
                        etag: None,
                        updated: 0,
                        size: 0,
                        has_preview: false,
                        shared: false,
                    }),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::share::{Api, Cred, Refused, UploadParts};
    #[allow(unused_imports)]
    use serde_json::{Value, json};
    #[allow(unused_imports)]
    use zigzag::trn;
    use std::sync::{Arc, Mutex};

    /// A pretend zigzag-server: the routes cloud saves use, one file
    /// whose version moves on with each upload.
    struct Fake {
        base: String,
        log: Arc<Mutex<Vec<String>>>,
        state: Arc<Mutex<Value>>,
    }

    fn fake() -> Fake {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(Mutex::new(json!({ "assets": {}, "n": 0 })));
        let (l, st) = (log.clone(), state.clone());
        std::thread::spawn(move || {
            for mut r in server.incoming_requests() {
                let method = r.method().to_string();
                let url = r.url().to_string();
                let if_match = r
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("If-Match"))
                    .map(|h| h.value.to_string());
                l.lock().unwrap().push(format!(
                    "{method} {url}{}",
                    if_match.as_deref().map(|e| format!(" if {e}")).unwrap_or_default()
                ));
                let mut body = Vec::new();
                let _ = std::io::Read::read_to_end(r.as_reader(), &mut body);
                let mut s = st.lock().unwrap();
                let parts: Vec<&str> = url.trim_start_matches('/').split('/').collect();
                let bytes = |status: u16, b: Vec<u8>| (status, b);
                let js = |status: u16, v: Value| (status, v.to_string().into_bytes());
                let (status, reply) = match (method.as_str(), parts.as_slice()) {
                    ("POST", ["v1", "session"]) => js(200, json!({ "token": "t" })),
                    ("GET", ["v1", "assets"]) => {
                        let list: Vec<Value> = s["assets"]
                            .as_object()
                            .unwrap()
                            .iter()
                            .map(|(id, a)| {
                                json!({ "id": id, "name": a["name"], "kind": "design", "format": "svg",
                                        "etag": a["etag"], "hasPreview": a["preview"].is_string(),
                                        "access": a["access"].as_str().unwrap_or("private"), "updated": 1 })
                            })
                            .collect();
                        js(200, json!({ "assets": list, "used": 1234, "quota": 1_000_000_000u64 }))
                    }
                    ("POST", ["v1", "assets"]) => {
                        let b: Value = serde_json::from_slice(&body).unwrap();
                        let id = format!("a{}", s["assets"].as_object().unwrap().len() + 1);
                        s["assets"][&id] = json!({ "name": b["name"], "etag": null });
                        js(201, json!({ "id": id }))
                    }
                    ("PUT", ["v1", "assets", id]) => {
                        let now = s["assets"][*id]["etag"].clone();
                        if if_match.is_some() && Some(now.as_str().unwrap_or("")) != if_match.as_deref() {
                            js(412, json!({ "error": { "code": "changed", "message": "changed" } }))
                        } else {
                            let n = s["n"].as_u64().unwrap() + 1;
                            s["n"] = json!(n);
                            let e = format!("e{n}");
                            s["assets"][*id]["etag"] = json!(e);
                            s["assets"][*id]["svg"] = json!(String::from_utf8_lossy(&body));
                            js(200, json!({ "etag": e }))
                        }
                    }
                    ("PUT", ["v1", "assets", id, "preview"]) => {
                        s["assets"][*id]["preview"] = json!("png");
                        js(200, json!({}))
                    }
                    ("PUT", ["v1", "assets", _, "plan"]) => js(200, json!({})),
                    // (The share page's picture: far bigger than the window shows.)
                    ("GET", ["v1", "assets", id, "preview"]) if s["assets"][*id]["preview"].is_string() => bytes(
                        200,
                        Raster::from_fn(900, 600, |x, _| if x < 450 { [200, 30, 30, 255] } else { [0, 0, 0, 0] })
                            .encode_png(),
                    ),
                    ("GET", ["v1", "assets", id]) => match s["assets"][*id]["svg"].as_str() {
                        Some(svg) => bytes(200, svg.as_bytes().to_vec()),
                        None => js(404, json!({ "error": { "code": "not_found", "message": "gone" } })),
                    },
                    ("DELETE", ["v1", "assets", id]) => {
                        s["assets"].as_object_mut().unwrap().remove(*id);
                        js(200, json!({}))
                    }
                    _ => js(404, json!({ "error": { "code": "not_found", "message": "no" } })),
                };
                let mut response = tiny_http::Response::from_data(reply).with_status_code(status);
                if let ("GET", ["v1", "assets", id]) = (method.as_str(), parts.as_slice())
                    && let Some(tag) = s["assets"][*id]["etag"].as_str()
                {
                    response.add_header(tiny_http::Header::from_bytes("ETag", format!("\"{tag}\"")).unwrap());
                }
                let _ = r.respond(response);
            }
        });
        Fake { base, log, state }
    }

    fn go(f: &Fake, job: Job) -> Vec<Msg> {
        let out = Mutex::new(Vec::new());
        run(&f.base, "device".into(), job, &|m| out.lock().unwrap().push(m));
        out.into_inner().unwrap()
    }

    fn parts(svg: &str) -> UploadParts {
        UploadParts::new(svg.to_string(), None)
    }

    #[test]
    fn a_design_goes_up_comes_back_and_a_stale_save_is_refused() {
        let f = fake();
        let file = PathBuf::from("/tmp/a.svg");
        // Saved to the cloud: a new file, uploaded.
        let m = go(
            &f,
            Job::Save { file: file.clone(), asset: None, etag: None, force: false, name: "Badge".into(), parts: parts("<svg>1</svg>") },
        );
        let (asset, etag) = match &m[..] {
            [Msg::Saved { asset, etag, .. }] => (asset.clone(), etag.clone()),
            _ => panic!("not saved"),
        };
        assert_eq!(etag, "e1");
        // Listed, then opened: what was uploaded.
        let m = go(&f, Job::List);
        let item = match &m[..] {
            [Msg::Listed { items, used: 1234, .. }] => items[0].clone(),
            _ => panic!("not listed"),
        };
        assert_eq!((item.name.as_str(), item.etag.as_deref()), ("Badge", Some("e1")));
        match &go(&f, Job::Open(item))[..] {
            [Msg::Opened(_, b)] => assert_eq!(b, b"<svg>1</svg>"),
            _ => panic!("not opened"),
        }
        // Saved again, over the version it had: fine.
        let m = go(
            &f,
            Job::Save { file: file.clone(), asset: Some(asset.clone()), etag: Some(etag), force: false, name: "Badge".into(), parts: parts("<svg>2</svg>") },
        );
        assert!(matches!(&m[..], [Msg::Saved { etag, .. }] if etag == "e2"));
        // Another computer's save in between: refused, not overwritten…
        let m = go(
            &f,
            Job::Save { file: file.clone(), asset: Some(asset.clone()), etag: Some("e1".into()), force: false, name: "Badge".into(), parts: parts("<svg>old</svg>") },
        );
        assert!(matches!(&m[..], [Msg::Conflict { .. }]));
        assert_eq!(f.state.lock().unwrap()["assets"][&asset]["svg"], "<svg>2</svg>");
        // …until it's to be kept anyway.
        let m = go(
            &f,
            Job::Save { file, asset: Some(asset.clone()), etag: Some("e1".into()), force: true, name: "Badge".into(), parts: parts("<svg>mine</svg>") },
        );
        assert!(matches!(&m[..], [Msg::Saved { .. }]));
        assert_eq!(f.state.lock().unwrap()["assets"][&asset]["svg"], "<svg>mine</svg>");
        let log = f.log.lock().unwrap().join("\n");
        // (The second save said which version it replaced; the stale one
        // did too, and was refused; the one kept anyway didn't.)
        assert_eq!(log.matches(&format!("PUT /v1/assets/{asset} if e1")).count(), 2, "{log}");
        assert!(log.lines().filter(|l| l.starts_with("PUT")).last() == Some(&*format!("PUT /v1/assets/{asset}")), "{log}");
        // Deleted.
        assert!(matches!(&go(&f, Job::Delete(asset.clone()))[..], [Msg::Deleted(id)] if *id == asset));
        assert!(matches!(&go(&f, Job::List)[..], [Msg::Listed { items, .. }] if items.is_empty()));
    }

    /// A Studio signed in to the pretend server, its files in `dir`.
    fn signed_in(f: &Fake, dir: &Path, design: Option<PathBuf>) -> Studio {
        std::fs::write(
            dir.join("account.json"),
            json!({ "email": "kelly@example.com", "device": "device-token" }).to_string(),
        )
        .unwrap();
        let mut s = Studio::with_file(design, None);
        s.account.file = Some(crate::account::AccountFile::at(dir.join("account.json")));
        s.library.base = Some(f.base.clone());
        s.library.use_links(dir.join("my-designs.json"));
        s.library.copies = Some(dir.join("copies"));
        s
    }

    /// A design shows a trash can with the pointer over it, drawn over
    /// its picture (nothing moves), and it asks before deleting.
    #[test]
    fn a_design_is_deleted_by_its_trash_can_after_asking() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable};
        let dir = std::env::temp_dir().join(format!("zigzag-cloud-trash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = fake();
        let mut s = signed_in(&f, &dir, None);
        s.library.open = true;
        s.library.tab = crate::browse::Tab::Cloud;
        s.library.items = Some(
            ["Badge", "Patch"]
                .iter()
                .enumerate()
                .map(|(k, n)| Item {
                    id: format!("a{k}"),
                    name: n.to_string(),
                    etag: Some("e1".into()),
                    updated: 0,
                    size: 0,
                    has_preview: false,
                    shared: false,
                })
                .collect(),
        );
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200.0, 900.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), s);
        h.run_steps(3);
        let card = |h: &Harness<'_, Studio>, n: &str| h.get_by_label(n).accesskit_node().bounding_box().unwrap();
        let before = (card(&h, "Badge"), card(&h, "Patch"));
        h.get_by_label("Badge").hover();
        h.run_steps(2);
        assert_eq!((card(&h, "Badge"), card(&h, "Patch")), before, "nothing moves");
        h.get_by_label("Delete “Badge” from the cloud…").click();
        h.run_steps(3);
        assert_eq!(h.state().library.confirm_delete.as_ref().map(|i| i.name.as_str()), Some("Badge"));
        assert!(h.query_by_label("Delete “Badge” from the cloud?").is_some(), "asked first");
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(h.state().library.confirm_delete.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Until every job is done (each answer taken as the window would).
    fn settle(s: &mut Studio, ctx: &egui::Context) {
        for _ in 0..500 {
            s.take_library_news(ctx);
            if s.library.busy == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the cloud never finished");
    }

    /// A save whose stitches couldn't be planned still goes to the cloud,
    /// and says what isn't there.
    #[test]
    fn a_save_that_cant_be_planned_says_so() {
        let dir = std::env::temp_dir().join(format!("zigzag-cloud-unplanned-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("badge.svg");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"), &file).unwrap();
        let f = fake();
        let ctx = egui::Context::default();
        let mut s = signed_in(&f, &dir, Some(file.clone()));
        s.plan_now();
        s.ed.planner.failed = true;
        s.upload_to_library(&file, None, None, false);
        settle(&mut s, &ctx);
        assert!(s.ws.status.contains("not all of it: the stitches couldn't be planned"), "{}", s.ws.status);
        s.replan();
        s.upload_to_library(&file, None, None, false);
        settle(&mut s, &ctx);
        assert_eq!(s.ws.status, "Saved to the cloud.");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reference_privacy_keeps_the_local_file_fingerprint_and_fails_closed() {
        let source = "data:image/png;base64,PRIVATE_IMAGE";
        let raw = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><image width="50" height="50" href="{source}"/><path d="M0 0H10V10H0Z"/></svg>"#
        );
        let (uploaded, sum) = saved_upload_svg(raw.as_bytes()).unwrap();
        assert_eq!(sum, sum_of_bytes(raw.as_bytes()));
        assert!(!uploaded.contains(source));
        assert!(!uploaded.contains("<image"));
        assert_ne!(sum, sum_of_bytes(uploaded.as_bytes()));
        assert!(saved_upload_svg(b"<svg><image href='PRIVATE_IMAGE'").is_err());

        let dir =
            std::env::temp_dir().join(format!("zigzag-reference-cloud-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("image.svg");
        std::fs::write(&file, &raw).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let mut s = Studio::with_file(Some(file.clone()), None);
        s.library.use_links(dir.join("links.json"));
        assert_eq!(sum_of(&file), sum);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), raw);
        let item = Item {
            id: "test".into(),
            name: "test".into(),
            etag: Some("e1".into()),
            updated: 0,
            size: uploaded.len() as u64,
            has_preview: false,
            shared: false,
        };
        s.library.copies = Some(dir.join("cloud-copies"));
        s.library.links().set(&file, &item.id, "e1");
        s.opened_from_library(&item, uploaded.as_bytes());
        assert_eq!(s.ed.doc.path.as_deref(), Some(file.as_path()));
        assert!(
            s.library.links().get(&file).is_some(),
            "unchanged download keeps local link"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), raw);
        let cloud = distinct_copy_path(&file, "cloud");
        assert!(
            !cloud.exists(),
            "unchanged download must not make a duplicate"
        );
        let theirs = uploaded.replace("<path", "<path fill=\"blue\"");
        let placement = s.ed.doc.images().unwrap()[0].corners;
        let unrelated = file.with_extension("tmp");
        std::fs::write(&unrelated, "unrelated user file").unwrap();
        let mut newer = item.clone();
        newer.etag = Some("e2".into());
        s.opened_from_library(&newer, theirs.as_bytes());
        let kept = std::fs::read_to_string(&file).unwrap();
        assert!(kept.contains(source));
        assert!(kept.contains("blue"));
        assert_eq!(
            std::fs::read_to_string(&unrelated).unwrap(),
            "unrelated user file"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(s.ed.doc.path.as_deref(), Some(file.as_path()));
        assert_eq!(s.library.links().get(&file).unwrap().etag, "e2");
        assert_eq!(
            s.library.links().get(&file).unwrap().sum,
            sum_of_bytes(kept.as_bytes())
        );
        assert!(!cloud.exists());
        for (p, q) in s.ed.doc.images().unwrap()[0].corners.iter().zip(placement) {
            assert!((*p - q).len() < 0.001);
        }
        // Conflict: the local copy includes the unsaved reference transform.
        let id = s.ed.doc.images().unwrap()[0].id.clone();
        s.structural(|d| {
            d.transform_images(
                &[id],
                zigzag::geom::translation(zigzag::geom::P::new(40., 30.)),
            )
        })
        .unwrap();
        let mine = s.ed.doc.to_svg().unwrap();
        newer.etag = Some("e3".into());
        let remote = theirs.replace("blue", "green");
        s.opened_from_library(&newer, remote.as_bytes());
        assert!(s.library.conflict.is_some());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), kept);
        s.library.conflict = None;
        let backup = aside_path(&file);
        s.take_theirs(&file, &newer, remote.as_bytes(), true);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), mine);
        assert!(std::fs::read_to_string(&file).unwrap().contains(source));
        assert!(std::fs::read_to_string(&file).unwrap().contains("green"));
        assert!(s.library.links().get(&file).is_some());
        assert!(!cloud.exists());
        // Invalid remote input cannot change either local bytes or fingerprint.
        let original = std::fs::read(&file).unwrap();
        let link = s.library.links().get(&file).unwrap().clone();
        s.take_theirs(&file, &newer, b"<svg><path", true);
        assert!(s.library.error.is_some());
        assert_eq!(std::fs::read(&file).unwrap(), original);
        assert_eq!(s.library.links().get(&file).unwrap().sum, link.sum);
        s.library.error = None;
        // A raw saved file that cannot be sanitized must not be copied or
        // overwritten by the conflict path.
        let broken = "<svg><image href='PRIVATE_IMAGE'";
        std::fs::write(&file, broken).unwrap();
        s.take_theirs(&file, &item, uploaded.as_bytes(), true);
        assert!(s.library.error.is_some());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_saved_design_goes_up_with_each_save_and_comes_down_elsewhere() {
        let f = fake();
        let dir = std::env::temp_dir().join(format!("zigzag-my-designs-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("badge.svg");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"), &file).unwrap();
        let ctx = egui::Context::default();
        let mut s = signed_in(&f, &dir, Some(file.clone()));

        // Save to Cloud: the file stays where it is, linked.
        s.save_to_library();
        settle(&mut s, &ctx);
        let link = s.library.links().get(&file).cloned().expect("linked");
        assert_eq!(link.etag, "e1");
        assert!(s.in_library());
        // Saved again: it goes up over the version it was.
        let r = s.run_mcp_call("set_object", &json!({ "object": 0, "color": "#123456" }));
        assert!(!r.is_error);
        assert!(s.save(None));
        settle(&mut s, &ctx);
        assert_eq!(s.library.links().get(&file).unwrap().etag, "e2");
        let up = f.state.lock().unwrap()["assets"][&link.asset]["svg"].as_str().unwrap().to_string();
        assert!(up.to_lowercase().contains("123456"), "the save is what went up: {}", &up[..up.len().min(600)]);
        assert!(f.log.lock().unwrap().iter().any(|l| l.ends_with("if e1")));

        // Opened from the cloud here, it's the file it was saved from: no
        // second copy of it in ZigZag's folder.
        s.open_library();
        settle(&mut s, &ctx);
        let item = s.library.items.clone().unwrap()[0].clone();
        let device = s.library_device().unwrap();
        s.library_job(device, Job::Open(item));
        settle(&mut s, &ctx);
        assert_eq!(s.ed.doc.path.as_deref(), Some(file.as_path()));
        assert!(!dir.join("copies").exists(), "no copy made");
        assert_eq!(s.library.links().map.len(), 1);

        // Open in a tab already, with another tab in front: opening it from
        // the cloud goes to its tab, as it is (an unsaved change and all),
        // and asks the server for nothing.
        let r = s.run_mcp_call("set_object", &json!({ "object": 0, "color": "#0a0b0c" }));
        assert!(!r.is_error && s.ed.modified);
        let its_tab = s.active_tab();
        s.new_tab();
        assert_ne!(s.active_tab(), its_tab);
        let (tabs, asked) = (s.tab_count(), f.log.lock().unwrap().len());
        s.open_library();
        settle(&mut s, &ctx);
        let listed = f.log.lock().unwrap().len();
        assert!(listed > asked, "the list was asked for");
        let item = s.library.items.clone().unwrap()[0].clone();
        s.open_from_cloud(item);
        settle(&mut s, &ctx);
        assert_eq!(s.active_tab(), its_tab);
        assert_eq!(s.tab_count(), tabs, "no second tab of it");
        assert_eq!(s.ed.doc.path.as_deref(), Some(file.as_path()));
        assert!(s.ed.modified, "its unsaved change is still there");
        assert!(s.ed.doc.shapes.iter().any(|sh| sh.color == [0x0a, 0x0b, 0x0c]));
        assert!(!s.library.open, "the window closes");
        assert_eq!(f.log.lock().unwrap().len(), listed, "nothing fetched");
        // (Back as it was for what follows.)
        s.run_action(crate::commands::Action::Undo);
        let blank = (0..s.tab_count()).find(|&i| i != its_tab).unwrap();
        s.switch_tab(blank);
        s.close_tab(blank);
        s.ed.modified = false;

        // Changed and not saved, an upload sends the file as saved (what
        // its fingerprint is of), not the changes.
        let r = s.run_mcp_call("set_object", &json!({ "object": 0, "color": "#abcdef" }));
        assert!(!r.is_error && s.ed.modified);
        s.upload_to_library(&file, Some(link.asset.clone()), None, true);
        settle(&mut s, &ctx);
        let up = f.state.lock().unwrap()["assets"][&link.asset]["svg"].as_str().unwrap().to_string();
        assert!(!up.to_lowercase().contains("abcdef"), "unsaved changes stayed here");
        assert_eq!(s.library.links().get(&file).unwrap().sum, sum_of(&file));
        assert_eq!(s.library.links().get(&file).unwrap().etag, "e3");
        assert!(s.save(None));
        settle(&mut s, &ctx);

        // Another computer opens it: a copy of its own, linked, in a tab.
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let mut other = signed_in(&f, &elsewhere, None);
        other.open_library();
        settle(&mut other, &ctx);
        let item = other.library.items.clone().unwrap()[0].clone();
        let device = other.library_device().unwrap();
        other.library_job(device, Job::Open(item));
        settle(&mut other, &ctx);
        let copy = other.ed.doc.path.clone().expect("opened from a file");
        assert!(copy.starts_with(elsewhere.join("copies")), "{}", copy.display());
        // (As last saved here: the color saved after the upload above.)
        assert!(other.ed.doc.shapes.iter().any(|sh| sh.color == [0xab, 0xcd, 0xef]));
        // It saves there: version 3.
        assert!(other.save(None));
        settle(&mut other, &ctx);
        assert_eq!(other.library.links().get(&copy).unwrap().etag, "e5");

        // Back here, a save of the old version: asked, not written over.
        assert!(s.save(None));
        settle(&mut s, &ctx);
        assert_eq!(
            s.library.conflict,
            Some(Conflict { file: file.clone(), asset: link.asset.clone(), theirs: None })
        );
        // Keep Mine: up it goes, over theirs.
        s.library.conflict = None;
        s.upload_to_library(&file, Some(link.asset.clone()), None, true);
        settle(&mut s, &ctx);
        assert_eq!(s.library.links().get(&file).unwrap().etag, "e6");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Which to keep is asked only when both changed, and neither is
    /// thrown away: changed only here, yours goes up; theirs chosen, yours
    /// is kept beside it; yours chosen, it goes up over theirs.
    #[test]
    fn local_and_cloud_changes_are_reconciled_without_losing_either() {
        let f = fake();
        let dir = std::env::temp_dir().join(format!("zigzag-my-designs-both-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("badge.svg");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"), &file).unwrap();
        let ctx = egui::Context::default();
        let has = |s: &Studio, c: [u8; 3]| s.ed.doc.shapes.iter().any(|sh| sh.color == c);
        let up = |f: &Fake, asset: &str| f.state.lock().unwrap()["assets"][asset]["svg"].as_str().unwrap().to_lowercase();
        let recolor = |s: &mut Studio, hex: &str| {
            assert!(!s.run_mcp_call("set_object", &json!({ "object": 0, "color": hex })).is_error);
        };
        let mut s = signed_in(&f, &dir, Some(file.clone()));
        s.save_to_library();
        settle(&mut s, &ctx);
        let asset = s.library.links().get(&file).unwrap().asset.clone();

        // Another computer opens it, then saves while offline (the file
        // only, nothing goes up).
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let mut other = signed_in(&f, &elsewhere, None);
        other.open_library();
        settle(&mut other, &ctx);
        let item = other.library.items.clone().unwrap()[0].clone();
        let device = other.library_device().unwrap();
        other.library_job(device.clone(), Job::Open(item.clone()));
        settle(&mut other, &ctx);
        let copy = other.ed.doc.path.clone().unwrap();
        recolor(&mut other, "#111111");
        other.ed.doc.save(None).unwrap();
        other.ed.modified = false;
        // Opened from the cloud again, unchanged there: the offline save
        // is kept, not written over, and goes up.
        other.library_job(device.clone(), Job::Open(item.clone()));
        settle(&mut other, &ctx);
        assert!(other.library.conflict.is_none());
        assert!(has(&other, [0x11, 0x11, 0x11]), "the offline save is kept");
        assert_eq!(other.library.links().get(&copy).unwrap().etag, "e2");
        assert!(up(&f, &asset).contains("111111"));

        // Back on the first computer, a save of the old version: refused,
        // and theirs chosen. Yours is kept beside it, in a tab.
        recolor(&mut s, "#222222");
        assert!(s.save(None));
        settle(&mut s, &ctx);
        let c = s.library.conflict.take().expect("asked");
        assert!(c.theirs.is_none());
        s.resolve_conflict(c, false);
        settle(&mut s, &ctx);
        let aside = dir.join("badge (this computer).svg");
        assert!(std::fs::read_to_string(&aside).unwrap().to_lowercase().contains("222222"), "yours is kept");
        assert!(s.tab_with_path(&aside).is_some(), "in a tab of its own");
        assert_eq!(s.ed.doc.path.as_deref(), Some(file.as_path()), "theirs in front");
        assert!(has(&s, [0x11, 0x11, 0x11]) && !s.ed.modified);
        assert_eq!(s.library.links().get(&file).unwrap().etag, "e2");

        // Changed on both: unsaved here, saved from the first computer.
        recolor(&mut other, "#333333");
        recolor(&mut s, "#444444");
        assert!(s.save(None));
        settle(&mut s, &ctx);
        assert_eq!(s.library.links().get(&file).unwrap().etag, "e3");
        other.library_job(device, Job::Open(item));
        settle(&mut other, &ctx);
        let c = other.library.conflict.take().expect("asked, not chosen for you");
        assert!(c.theirs.is_some());
        assert!(has(&other, [0x33, 0x33, 0x33]), "nothing changed while asking");
        // Yours: kept in its tab, and its save goes up over theirs.
        other.resolve_conflict(c, true);
        assert!(has(&other, [0x33, 0x33, 0x33]) && other.ed.modified);
        assert!(other.save(None));
        settle(&mut other, &ctx);
        assert!(other.library.conflict.is_none(), "not asked again");
        assert_eq!(other.library.links().get(&copy).unwrap().etag, "e4");
        assert!(up(&f, &asset).contains("333333"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn signed_out_save_to_my_designs_asks_to_sign_in() {
        let mut s = Studio::with_file(None, None);
        s.save_to_library();
        assert!(s.settings_ui.open);
        assert_eq!(s.settings_ui.section, crate::settings::Section::Account);
        assert_eq!(s.library.busy, 0);
    }

    fn item(id: &str, name: &str, updated: u64, size: u64) -> Item {
        Item {
            id: id.into(),
            name: name.into(),
            etag: Some("e1".into()),
            updated,
            size,
            has_preview: false,
            shared: false,
        }
    }

    fn cloud_gallery(tag: &str, list: bool) -> (egui_kittest::Harness<'static, Studio>, Fake, PathBuf) {
        let dir = std::env::temp_dir().join(format!("zz-cloud-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = fake();
        let mut s = signed_in(&f, &dir, None);
        s.choose_machine(Some("brother-4x4"));
        let drives = zigzag::machine::usb::SimDrives::new();
        drives.plug(&dir.join("Drive"), "Test", "Brother SE600");
        s.wlan.sim_drives = Some(drives);
        s.wlan.list_drives_now();
        s.library.open = true;
        s.library.tab = crate::browse::Tab::Cloud;
        s.library.list = list;
        s.library.sort = Sort::Name;
        s.library.reversed = false;
        let svg = include_str!("../../examples/badge.svg");
        s.library.items = Some(["Star", "Badge", "Leaf"].into_iter().map(|name| {
            f.state.lock().unwrap()["assets"][name] = json!({"name": name, "etag":"e1", "svg":svg});
            item(name, name, 1, svg.len() as u64)
        }).collect());
        let mut h = egui_kittest::Harness::builder()
            .with_step_dt(1. / 60.)
            .with_size(Vec2::new(1200., 900.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), s);
        h.run_steps(4);
        (h, f, dir)
    }

    #[test]
    fn cloud_selection_sends_saved_versions_in_display_order_without_opening() {
        use egui_kittest::kittest::Queryable;
        let (mut h, f, dir) = cloud_gallery("send", false);
        let original = h.state().ed.doc.name.clone();
        h.get_by_label("Star").click();
        h.run_steps(3);
        h.get_by_label("Badge").click_modifiers(egui::Modifiers::SHIFT);
        h.run_steps(3);
        h.get_by_label("3 selected");
        h.get_by_label("As List").click();
        h.run_steps(3);
        h.get_by_label("Leaf").click_modifiers(egui::Modifiers::COMMAND);
        h.run_steps(3);
        h.get_by_label("2 selected");
        h.get_by_label("Star").click_secondary();
        h.run_steps(3);
        let actions = h.get_all_by_label("Send to Device…");
        assert_eq!(actions.count(), 2);
        h.get_all_by_label("Send to Device…").min_by_key(|n| n.rect().top() as i32).unwrap().click();
        h.run_steps(5);
        assert!(h.state().browse_send_open());
        h.get_by_label("2 designs");
        assert!(!f.log.lock().unwrap().iter().any(|line| line.starts_with("GET /v1/assets/")));
        h.get_by_label("Send Design").click();
        for _ in 0..200 {
            h.run_steps(1);
            if h.query_by_label("Eject").is_some() { break; }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let log = f.log.lock().unwrap().clone();
        let requests: Vec<_> = log.iter().filter(|line| line.starts_with("GET /v1/assets/")).collect();
        assert_eq!(requests, ["GET /v1/assets/Badge if \"e1\"", "GET /v1/assets/Star if \"e1\""]);
        for name in ["Badge", "Star"] {
            assert!(std::fs::read(dir.join(format!("Drive/{name}.pes"))).unwrap().starts_with(b"#PES"));
        }
        assert!(!dir.join("Drive/Leaf.pes").exists());
        assert!(!dir.join("copies").exists());
        assert_eq!(h.state().ed.doc.name, original);
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        h.get_by_label("2 selected");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cloud_drag_select_all_and_open_use_the_same_selection() {
        use egui_kittest::kittest::Queryable;
        let (mut h, _, dir) = cloud_gallery("drag", true);
        let from = h.get_by_label("Badge").rect().center();
        let to = h.get_by_label("Leaf").rect().center();
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        h.hover_at(to);
        h.run_steps(1);
        h.drop_at(to);
        h.run_steps(3);
        h.get_by_label("2 selected");
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(3);
        h.get_by_label("3 selected");
        h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::A);
        h.run_steps(3);
        assert!(h.query_by_label("Send to Device…").is_none());
        h.get_by_label("Star").click();
        h.run_steps(3);
        h.get_by_label("Open").click();
        h.run_steps(3);
        assert!(!h.state().library.open);
        settle(h.state_mut(), &egui::Context::default());
        assert_eq!(h.state().ed.doc.name, "Star");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cloud_double_click_opens_one_in_both_views_and_return_opens_the_selection() {
        use egui_kittest::kittest::Queryable;
        for (tag, list, many) in [("grid", false, false), ("list", true, false), ("return", true, true)] {
            let (mut h, f, dir) = cloud_gallery(tag, list);
            h.get_by_label("Badge").click();
            h.run_steps(2);
            assert!(h.state().library.open);
            assert!(f.log.lock().unwrap().is_empty());
            if many {
                h.get_by_label("Leaf").click_modifiers(egui::Modifiers::SHIFT);
                h.run_steps(3);
                h.key_press(egui::Key::Enter);
            } else {
                h.get_by_label("Badge").click();
            }
            for _ in 0..160 {
                h.run_steps(1);
                if !h.state().library.open && h.state().library.busy == 0
                    && h.state().library.pending_opens.is_empty() { break; }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!h.state().library.open);
            assert_eq!(h.state().ed.doc.name, if many { "Leaf" } else { "Badge" });
            assert!(dir.join("copies/Badge/Badge.svg").exists());
            assert_eq!(dir.join("copies/Leaf/Leaf.svg").exists(), many);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn designs_sort_by_recent_name_and_size_either_way() {
        let items = [
            item("a", "patch", 30, 500),
            item("b", "Badge", 10, 9000),
            item("c", "Zebra", 20, 100),
        ];
        let ids = |sort, rev| -> String { order(&items, sort, rev).iter().map(|&i| items[i].id.as_str()).collect() };
        assert_eq!(ids(Sort::Recent, false), "acb", "the one changed last first");
        assert_eq!(ids(Sort::Recent, true), "bca");
        assert_eq!(ids(Sort::Name, false), "bac", "whatever the case");
        assert_eq!(ids(Sort::Size, false), "bac", "the biggest first");
        assert_eq!(ids(Sort::Size, true), "cab");
        // Sorting by what it's sorted by turns it round; by another, not.
        let mut ui = LibraryUi::default();
        ui.sort_by(Sort::Name);
        assert_eq!((ui.sort, ui.reversed), (Sort::Name, false));
        ui.sort_by(Sort::Name);
        assert_eq!((ui.sort, ui.reversed), (Sort::Name, true));
        ui.sort_by(Sort::Size);
        assert_eq!((ui.sort, ui.reversed), (Sort::Size, false));
        // Worked out once, and again when the list or the order changes.
        ui.items = Some(items.to_vec());
        let first = ui.ordered();
        assert!(std::rc::Rc::ptr_eq(&first, &ui.ordered()));
        ui.sort_by(Sort::Size);
        assert_eq!(&*ui.ordered(), [2, 0, 1]);
    }

    #[test]
    fn when_a_design_changed_is_said_shortly_then_by_its_date() {
        let now = 1_795_824_000_000; // 2026-11-28
        assert_eq!(date_text(0), "1970-01-01");
        assert_eq!(date_text(now / 1000), "2026-11-28");
        assert_eq!(date_text(951_782_400), "2000-02-29");
        assert_eq!(when_text(now - 5_000, now), "just now");
        assert_eq!(when_text(now - 3 * 86_400_000, now), "3 days ago");
        assert_eq!(when_text(now - 40 * 86_400_000, now), "2026-10-19");
    }

    #[test]
    fn a_picture_is_made_small_keeping_its_shape_and_its_clear_parts() {
        let big = Raster::from_fn(1000, 500, |x, _| if x < 500 { [255, 0, 0, 255] } else { [0, 0, 0, 0] });
        let small = shrink(&big.encode_png()).unwrap();
        assert_eq!((small.width, small.height), (320, 160));
        assert_eq!(small.pixel(10, 10), [255, 0, 0, 255]);
        assert_eq!(small.pixel(300, 10)[3], 0);
        // One already small is kept as it is.
        let tiny = Raster::from_fn(40, 20, |_, _| [1, 2, 3, 255]);
        assert_eq!(shrink(&tiny.encode_png()).unwrap().width, 40);
    }

    /// What's taken in until `f` holds (pictures read from this computer
    /// aren't a job to wait out).
    fn until(s: &mut Studio, ctx: &egui::Context, what: &str, f: impl Fn(&Studio) -> bool) {
        for _ in 0..500 {
            // (As the window does each frame, for the designs in view:
            // here, all of them.)
            let n = s.library.items.as_ref().map_or(0, |i| i.len());
            s.want_library_pictures(&(0..n).collect::<Vec<_>>());
            s.take_library_news(ctx);
            if s.library.busy == 0 && f(s) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("never {what}");
    }

    #[test]
    fn the_list_and_its_pictures_are_kept_and_a_picture_is_fetched_once_a_version() {
        let dir = std::env::temp_dir().join(format!("zigzag-cloud-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = fake();
        f.state.lock().unwrap()["assets"]["a1"] =
            json!({ "name": "Badge", "etag": "e1", "svg": "<svg/>", "preview": "png" });
        let ctx = egui::Context::default();
        let previews = |f: &Fake| f.log.lock().unwrap().iter().filter(|l| l.ends_with("/preview")).count();
        let pictured = |s: &Studio, etag: &str| {
            s.library.thumbs.get("a1").and_then(|t| t.tex.as_ref()).is_some_and(|x| x.0 == etag)
        };
        let cache = dir.join("cache");
        let open = |base: &str| {
            let mut s = signed_in(&f, &dir, None);
            s.library.base = Some(base.into());
            s.library.cache = Some(cache.clone());
            s.open_library();
            s
        };
        // The first time: listed and fetched, the picture kept small.
        let mut s = open(&f.base);
        assert!(s.library.items.is_none(), "nothing kept yet");
        until(&mut s, &ctx, "pictured", |s| pictured(s, "e1"));
        assert_eq!(previews(&f), 1);
        let kept = thumb_file(&cache, "a1", "e1");
        let small = Raster::decode(&std::fs::read(&kept).unwrap()).unwrap();
        assert_eq!((small.width, small.height), (320, 213));
        until(&mut s, &ctx, "kept", |_| cache.join("list.json").exists());
        // Another day, the server out of reach: the list's there as the
        // window opens, and its picture as soon as it's read.
        let mut s = open("http://127.0.0.1:9");
        assert_eq!(s.library.items.as_ref().unwrap()[0].name, "Badge");
        until(&mut s, &ctx, "pictured from here", |s| pictured(s, "e1"));
        assert_eq!(previews(&f), 1);
        // In reach again: nothing's changed, so no picture is fetched.
        let mut s = open(&f.base);
        // (Its kept picture is on its way from here as the server's asked
        // what there is: still asked for, so the list coming back first
        // doesn't have it fetched too.)
        assert!(s.library.thumbs.is_empty(), "none in view yet: none read");
        s.want_library_pictures(&[0]);
        let t = &s.library.thumbs["a1"];
        assert!(t.reading && t.asked.as_deref() == Some("e1"));
        // (Refresh, with nothing else under way, leaves it asked for.)
        let busy = std::mem::take(&mut s.library.busy);
        s.refresh_library();
        s.library.busy += busy;
        assert!(s.library.thumbs_to_ask(&[0]).is_empty());
        until(&mut s, &ctx, "listed", |s| s.library.listed && pictured(s, "e1"));
        assert!(!s.library.thumbs["a1"].reading);
        assert_eq!(previews(&f), 1, "the kept one");
        // A new version: its picture is fetched (the old one shown until
        // then), and the old one's no longer kept.
        f.state.lock().unwrap()["assets"]["a1"]["etag"] = json!("e2");
        s.refresh_library();
        assert!(pictured(&s, "e1"));
        until(&mut s, &ctx, "pictured anew", |s| pictured(s, "e2"));
        assert_eq!(previews(&f), 2);
        until(&mut s, &ctx, "tidied", |_| !kept.exists());
        assert!(thumb_file(&cache, "a1", "e2").exists());
        // Someone else's list isn't shown.
        assert!(kept_list(&cache, "other@example.com").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_pictures_of_designs_in_view_are_asked_for() {
        let dir = std::env::temp_dir().join(format!("zigzag-cloud-view-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = fake();
        let mut s = signed_in(&f, &dir, None);
        s.library.cache = Some(dir.join("cache"));
        let pictured = |id: &str| Item { has_preview: true, ..item(id, id, 0, 0) };
        s.library.items = Some(vec![pictured("a"), pictured("b"), pictured("c")]);
        // The second one alone is in view: its picture is looked for, and
        // nothing is read or held for the others.
        s.want_library_pictures(&[1]);
        let asked: Vec<&String> = s.library.thumbs.keys().collect();
        assert_eq!(asked, ["b"]);
        assert!(s.library.thumbs["b"].reading);
        // Not asked for twice while it's on its way.
        assert!(s.library.thumbs_to_ask(&[1]).is_empty());
        // It isn't kept here: the server's to give, once it has listed
        // what there is (not before, and not the ones out of view).
        let ctx = egui::Context::default();
        for _ in 0..500 {
            s.take_library_news(&ctx);
            if s.library.thumbs["b"].missing {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(s.library.thumbs["b"].missing && !s.library.thumbs["b"].reading);
        assert!(s.library.missing_to_ask().len() == 1 && s.library.missing_to_ask().is_empty());
        assert_eq!(s.library.thumbs.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The window is one size on both its sides, signed in or out, as
    /// pictures or as a list, however much each has in it: switching
    /// sides doesn't move it.
    #[test]
    fn the_window_is_one_size_on_both_sides() {
        use egui_kittest::Harness;
        let dir = std::env::temp_dir().join(format!("zigzag-cloud-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = dir.join("files");
        std::fs::create_dir_all(files.join("Sub")).unwrap();
        for n in ["a.pes", "b.dst", "c.jef"] {
            std::fs::write(files.join(n), b"x").unwrap();
        }
        let f = fake();
        let mut s = signed_in(&f, &dir, None);
        s.browse.keep = Some(None);
        s.library.items = Some((0..30).map(|k| item(&format!("d{k}"), "Patch", now_ms(), 2_000)).collect());
        s.library.listed = true;
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200.0, 900.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), s);
        h.run_steps(2);
        h.state_mut().library.open = true;
        h.state_mut().browse_to(files.clone());
        for _ in 0..20 {
            h.run_steps(1);
            if h.state().browse.entries.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut sizes = Vec::new();
        for list in [false, true] {
            for tab in [crate::browse::Tab::Recent, crate::browse::Tab::Computer, crate::browse::Tab::Cloud] {
                h.state_mut().library.list = list;
                h.state_mut().library.tab = tab;
                h.run_steps(3);
                sizes.push((tab, list, h.state().library.drawn.unwrap().size()));
            }
        }
        // Signed out: the page asking to sign in.
        h.state_mut().account.file = Some(crate::account::AccountFile::at(dir.join("none.json")));
        h.run_steps(3);
        sizes.push((crate::browse::Tab::Cloud, false, h.state().library.drawn.unwrap().size()));
        let first = sizes[0].2;
        for (tab, list, size) in &sizes {
            assert!(
                (size.y - first.y).abs() < 0.5 && (size.x - first.x).abs() < 0.5,
                "{tab:?} list={list}: {size:?}, but {first:?} first ({sizes:?})"
            );
        }
    }

    #[test]
    fn the_window_lists_designs_as_pictures_or_a_list_sorted_from_its_headings() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable};
        let dir = std::env::temp_dir().join(format!("zigzag-cloud-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = fake();
        let mut s = signed_in(&f, &dir, None);
        s.library.open = true;
        s.library.tab = crate::browse::Tab::Cloud;
        s.library.items = Some(vec![
            item("a", "Patch", now_ms(), 2_000_000),
            item("b", "Badge", now_ms() - 3 * 86_400_000, 9_000_000),
        ]);
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200.0, 900.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), s);
        h.run_steps(3);
        let at = |h: &Harness<'_, Studio>, n: &str| h.get_by_label(n).accesskit_node().bounding_box().unwrap();
        // As pictures, the one changed last first: side by side.
        assert!(at(&h, "Patch").x0 < at(&h, "Badge").x0);
        assert!(h.query_by_label("Modified").is_none());
        // As a list: one under the other, with when each changed and its size.
        h.get_by_label("As List").click();
        h.run_steps(3);
        assert!(h.state().library.list);
        assert!(at(&h, "Patch").y1 <= at(&h, "Badge").y0 + 0.5);
        assert!(at(&h, "Patch").y1 - at(&h, "Patch").y0 < 40.0);
        // A heading sorts by its column; again, the other way round.
        h.get_by_label("Sort by Name").click();
        h.run_steps(3);
        assert_eq!(h.state().library.sort, Sort::Name);
        assert!(at(&h, "Badge").y0 < at(&h, "Patch").y0);
        h.get_by_label("Sort by Name").click();
        h.run_steps(3);
        assert!(h.state().library.reversed);
        assert!(at(&h, "Patch").y0 < at(&h, "Badge").y0);
        // A row has its trash can too, and asks first.
        h.get_by_label("Badge").hover();
        h.run_steps(2);
        h.get_by_label("Delete “Badge” from the cloud…").click();
        h.run_steps(3);
        assert_eq!(h.state().library.confirm_delete.as_ref().map(|i| i.id.as_str()), Some("b"));
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        // Back as pictures, sorted as it was left.
        h.get_by_label("As Pictures").click();
        h.run_steps(3);
        assert!(!h.state().library.list);
        assert!(at(&h, "Patch").x0 < at(&h, "Badge").x0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn links_are_kept_and_a_deleted_designs_are_forgotten() {
        let file = std::env::temp_dir().join(format!("zigzag-my-designs-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut l = Links::at(Some(file.clone()));
        l.set(Path::new("/x/a.svg"), "a1", "e1");
        l.set(Path::new("/x/b.svg"), "a2", "e7");
        let back = Links::at(Some(file.clone()));
        assert_eq!(back.get(Path::new("/x/b.svg")).map(|l| (l.asset.as_str(), l.etag.as_str())), Some(("a2", "e7")));
        l.forget_asset("a1");
        assert!(Links::at(Some(file.clone())).get(Path::new("/x/a.svg")).is_none());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_copy_is_named_safely_in_a_folder_of_its_own() {
        let root = Path::new("/r");
        assert_eq!(copy_path(root, "abc-1", "Camp badge"), Path::new("/r/abc-1/Camp badge.svg"));
        assert_eq!(copy_path(root, "../x", "../../etc/passwd"), Path::new("/r/x/_.._etc_passwd.svg"));
        assert_eq!(copy_path(root, "a", "///"), Path::new("/r/a/___.svg"));
        assert_eq!(copy_path(root, "a", ""), Path::new("/r/a/Design.svg"));
    }

    /// File › Share… keeps a file of its own for a design's page: it isn't
    /// one of the designs listed, public or made private again, and one
    /// kept in the list from before isn't shown either.
    #[test]
    fn a_shared_pages_file_is_not_listed_among_the_designs() {
        let dir = std::env::temp_dir().join(format!("zigzag-cloud-pages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = fake();
        {
            let mut st = f.state.lock().unwrap();
            st["assets"]["a1"] = json!({ "name": "untitled", "etag": "e1", "svg": "<svg/>" });
            st["assets"]["a2"] = json!({ "name": "untitled", "etag": "e2", "svg": "<svg/>", "access": "public" });
            st["assets"]["a3"] = json!({ "name": "untitled", "etag": "e3", "svg": "<svg/>" });
        }
        // What the server lists says which are shared: opening one still
        // finds it there.
        match &go(&f, Job::List)[..] {
            [Msg::Listed { items, .. }] => assert_eq!(items.iter().filter(|i| i.shared).count(), 1),
            _ => panic!("no list"),
        }
        let ctx = egui::Context::default();
        let cache = dir.join("cache");
        // A list kept before, with the page's file in it.
        let all: Vec<Item> = ["a1", "a2", "a3"].iter().map(|id| item(id, "untitled", 1, 1)).collect();
        let mut public = all.clone();
        public[1].shared = true;
        keep_list(&cache, "kelly@example.com", &public, 0, 0);
        let mut s = signed_in(&f, &dir, None);
        s.library.cache = Some(cache.clone());
        // (This computer shared a3's design, and made its page private.)
        s.share.store().shares.push(crate::share::Record {
            design: "d".into(),
            asset: "a3".into(),
            settings: crate::share::Settings {
                name: "untitled".into(),
                access: crate::share::Access::Private,
                days: 0,
                license: "CC-BY-4.0".into(),
                editable: true,
                proof: false,
            },
            url: None,
            expires: None,
            uploaded: 0,
            hidden: false,
            by: Some("kelly@example.com".into()),
            file: None,
            answer: None,
            status: None,
        });
        let ids = |s: &Studio| -> Vec<String> {
            s.library.items.iter().flatten().map(|i| i.id.clone()).collect()
        };
        s.open_library();
        assert_eq!(ids(&s), ["a1"], "what's kept, before the server answers");
        settle(&mut s, &ctx);
        assert!(s.library.listed);
        // (And what's kept from now on is what's listed: the designs.)
        assert_eq!(ids(&s), ["a1"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_designs_with_content_are_listed() {
        let v = json!({ "assets": [
            { "id": "1", "name": "A", "kind": "design", "format": "svg", "etag": "e", "access": "public", "hasPreview": true },
            { "id": "2", "name": "B", "kind": "machine", "format": "pes", "etag": "e" },
            { "id": "3", "name": "C", "kind": "design", "format": "svg", "etag": null },
        ]});
        let items = parse_list(&v);
        assert_eq!(items.len(), 1);
        assert!(items[0].shared && items[0].has_preview);
    }

    #[test]
    fn closing_cloud_retains_thumbnails_and_lru_caps_at_thumb_cap() {
        let ctx = egui::Context::default();
        let mut ui = LibraryUi::default();
        ui.open = true;
        let make_tex = |name: &str| {
            ctx.load_texture(
                name,
                egui::ColorImage::filled([2, 2], egui::Color32::RED),
                egui::TextureOptions::LINEAR,
            )
        };
        for i in 0..(THUMB_CAP + 5) {
            ui.thumb_tick += 1;
            let tick = ui.thumb_tick;
            ui.thumbs.insert(
                format!("id-{i}"),
                Thumb {
                    tex: Some((format!("e-{i}"), make_tex(&format!("t-{i}")))),
                    used: tick,
                    ..Thumb::default()
                },
            );
            ui.trim_thumbs();
        }
        assert_eq!(ui.thumbs.len(), THUMB_CAP);
        assert!(!ui.thumbs.contains_key("id-0"), "oldest thumbnail evicted");
        assert!(ui.thumbs.contains_key(&format!("id-{}", THUMB_CAP + 4)));
        // Closing the modal must NOT clear the resident thumbnail cache.
        ui.open = false;
        assert_eq!(ui.thumbs.len(), THUMB_CAP);
    }
}
