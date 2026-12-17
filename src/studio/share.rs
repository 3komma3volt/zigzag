//! File › Share…: a page for the design at zigzag.diy/share/:id, with its
//! picture, stitch player and downloads (the share page, served by the
//! zigzag-front Worker from what ZigZag's server keeps).
//!
//! What the person chooses, as the server knows it (zigzag-server's
//! `storage.ts` › Share page):
//!
//! - **Who can see it.** Public (anyone, and search engines), a link that
//!   expires (a signed link to the page, up to a week), or private (only
//!   its owner; every link stops working).
//! - **License**: what others may do with it, CC BY 4.0 unless changed.
//! - **Editable**: whether others get the design itself, or only its
//!   picture and machine files. On unless turned off.
//! - **Proof**: nothing to download at all. A proof for a customer to
//!   check before it's sewn: its page shows the design, its size and
//!   threads and the stitch player, with Approve and Ask for changes. Only
//!   with the link (never public). The answer shows in the panel (and the
//!   status bar when it comes); signed in, the server emails it too.
//! - **Status**: an order's status on the page (Work in progress, Proof
//!   ready, …, with a line for the customer), changed as the order goes
//!   along; the link stays the same. None unless chosen. A proof's answer
//!   moves it, once there is one.
//!
//! Sharing needs no account. The first share makes a guest on the server
//! and keeps its secret in ZigZag's settings folder (`shares.json`, only
//! this user may read it): whoever has the secret can change and delete
//! what it shared, so it never leaves this computer except to the server,
//! and the dialog says that a share can only be managed from here.
//!
//! A share uploads three things: the design as ZigZag saves it (its
//! source, with every setting), its picture, and its stitch plan
//! (`formats::plan`), from which the server writes machine files byte for
//! byte as ZigZag would. Each design's share is remembered by the design's
//! own id (the one its chats are kept under), so sharing it again updates
//! the same page and link.

#[cfg(test)]
use std::process::Command;
use std::sync::mpsc;

use eframe::egui::{self, Vec2};

use crate::app::Studio;
use crate::icons::Icon;
use crate::theme::space;
use zigzag::{i18n::tr, tr};

/// ZigZag's server, for its own releases ([`crate::about::OFFICIAL`]).
/// `ZIGZAG_SERVER` points the app at another one (the dev deployment, or
/// one running locally), in any build.
pub use zigzag::cloud::SERVER;

/// The server to talk to: none in a copy built from source, or in tests
/// (see [`crate::about::ONLINE`]), unless `ZIGZAG_SERVER` names one.
pub(crate) fn server() -> Option<String> {
    std::env::var("ZIGZAG_SERVER")
        .ok()
        .filter(|s| {
            // (This computer only: not `http://localhost.example.com`.)
            let local = |host: &str| {
                s.strip_prefix(host)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
            };
            s.starts_with("https://") || local("http://localhost") || local("http://127.0.0.1")
        })
        .map(|s| s.trim_end_matches('/').to_string())
        .or_else(|| crate::about::ONLINE.then(|| SERVER.into()))
}

/// Said when something needs zigzag.diy in a copy that has no server.
pub(crate) fn no_server() -> String {
    tr("This copy of ZigZag was built from source, so it doesn't connect to zigzag.diy. Sharing, signing in and Cloud Designs are in ZigZag's own releases.").into()
}

pub use zigzag::cloud::share::*;
pub use zigzag::cloud::{Api, Cred, Refused, UploadParts, fingerprint};
#[allow(unused_imports)]
pub use zigzag::cloud::Upload;

/// `shares.json` in ZigZag's settings folder.
pub fn store_in_config() -> Store {
    // (Tests never touch this computer's shares.)
    if cfg!(test) {
        return Store::default();
    }
    match crate::dock::config_file("shares.json") {
        Some(p) => Store::at(p),
        None => Store::default(),
    }
}

// ── The panel ──────────────────────────────────────────────────────────────

/// The panel's two tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Share,
    Export,
}

/// The Share and Export panel (under the toolbar's button), and what
/// it's doing.
#[derive(Default)]
pub struct ShareUi {
    /// The panel is up, for the design with this id.
    pub open: Option<String>,
    pub tab: Tab,
    /// The settings as chosen: what a share uses.
    pub settings: Option<Settings>,
    /// The design's fingerprint when last looked at (the panel opening, a
    /// share starting or ending).
    pub now: u64,
    pub store: Option<Store>,
    /// Working: the server's answers come here.
    pub busy: Option<mpsc::Receiver<Msg>>,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// Delete was chosen: asking to be sure.
    pub confirm_delete: bool,
    /// Copy the link once the share under way is done.
    pub copy_when_done: bool,
    /// The name, being edited (the pencil).
    pub renaming: Option<String>,
    /// The status's note, being edited (the pencil).
    pub noting: Option<String>,
    /// The server, when not `server()` (tests).
    pub base: Option<String>,
    /// Make a new link even if the old one still works.
    pub fresh_link: bool,
    /// A change of settings made in the frame a status or delete job
    /// began: sent once that job is done (the design it's for).
    pub apply_after: Option<String>,
    /// Lettering fonts in the design that only this computer has (see
    /// `fonts::only_here`): opened elsewhere, its lettering changes.
    pub fonts_only_here: Vec<String>,
    /// The font catalogue was known when that was worked out (if not, it's
    /// worked out again once it is: it's what says which can be fetched).
    fonts_known: bool,
    /// Opened from File › Share…: sharing only (no Export tab), in the
    /// middle of the window.
    pub from_menu: bool,
    /// For a screenshot: open this setting's menu ("who", "license",
    /// "downloads"; see `capture`).
    pub peek: Option<&'static str>,
    /// The share in front was made from this account, not signed in here.
    pub locked: Option<String>,
    /// The toolbar button the panel hangs from.
    pub anchor: Option<egui::Rect>,
    /// The settings under the gear are showing (kept for the next time
    /// the panel opens).
    pub more: bool,
    /// The design's picture, and it being drawn (`start_share_picture`).
    picture: Option<egui::TextureHandle>,
    picture_job: Option<mpsc::Receiver<Option<egui::ColorImage>>>,
    /// The plan it was drawn of (`Editor::replans`).
    picture_for: u64,
    /// The frame it opened in (that click doesn't close it again).
    opened: u64,
    /// The account the job under way runs as (its email; None: this
    /// computer's guest): whose the share it makes is.
    busy_as: Option<String>,
    /// The design the job under way is for.
    busy_design: Option<String>,
    /// The file the design was in when the job under way began.
    busy_file: Option<String>,
    /// Asking the server what customers answered this computer's proofs.
    answers: Option<mpsc::Receiver<Msg>>,
    /// When that was last asked (None: ask now).
    answers_asked: Option<std::time::Instant>,
}

/// How often proofs still waiting for an answer are asked about.
const ANSWERS_EVERY: std::time::Duration = std::time::Duration::from_secs(10 * 60);

impl ShareUi {
    pub fn store(&mut self) -> &mut Store {
        self.store.get_or_insert_with(store_in_config)
    }

    pub(crate) fn reset_answers(&mut self) {
        self.answers = None;
        self.answers_asked = None;
    }
}

/// One option of a menu: its name, and under it (in the same row, so
/// the grey isn't taken for another option) what it means; a check by
/// the one that's chosen.
pub(crate) fn choice(ui: &mut egui::Ui, on: bool, title: &str, what: &str) -> bool {
    choice_w(ui, on, title, what, MENU_W)
}

/// [`choice`], in a narrow menu.
fn choice_narrow(ui: &mut egui::Ui, on: bool, title: &str, what: &str) -> bool {
    choice_w(ui, on, title, what, 200.0)
}

fn choice_w(ui: &mut egui::Ui, on: bool, title: &str, what: &str, w: f32) -> bool {
    let p = crate::theme::pal_ui(ui);
    let text_x = 30.0;
    let title_g =
        ui.painter()
            .layout_no_wrap(title.to_string(), egui::FontId::proportional(14.0), p.text);
    let what_g = (!what.is_empty()).then(|| {
        ui.painter().layout(
            what.to_string(),
            egui::FontId::proportional(12.0),
            p.secondary,
            w - text_x - 10.0,
        )
    });
    let h = 8.0 + title_g.size().y + what_g.as_ref().map_or(0.0, |g| 2.0 + g.size().y) + 8.0;
    let (rect, r) = ui.allocate_exact_size(Vec2::new(w, h), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, title));
    if r.hovered() {
        ui.painter().rect_filled(rect, 6.0, p.hover);
    }
    if on {
        let at = egui::Rect::from_center_size(
            egui::pos2(
                rect.left() + 15.0,
                rect.top() + 8.0 + title_g.size().y / 2.0,
            ),
            Vec2::splat(13.0),
        );
        crate::icons::paint(ui.painter(), at, Icon::Check, p.accent);
    }
    let mut y = rect.top() + 8.0;
    let th = title_g.size().y;
    ui.painter()
        .galley(egui::pos2(rect.left() + text_x, y), title_g, p.text);
    y += th + 2.0;
    if let Some(g) = what_g {
        ui.painter()
            .galley(egui::pos2(rect.left() + text_x, y), g, p.secondary);
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// How wide the share settings' menus are.
const MENU_W: f32 = 300.0;

/// A shared design's page, for those who haven't shared one yet. The
/// site forwards it to the design it names (zigzag-front, EXAMPLE_SHARE).
const EXAMPLE_URL: &str = "https://zigzag.diy/share/example";

/// A line between a menu's options.
pub(crate) fn divider(ui: &mut egui::Ui) {
    ui.add_space(2.0);
    ui.separator();
    ui.add_space(2.0);
}

/// A menu of options, with room around them.
pub(crate) fn options_menu(ui: &mut egui::Ui) {
    ui.set_width(MENU_W);
    ui.spacing_mut().item_spacing.y = 2.0;
}

/// One row of the Export list: the format in a chip (all chips one
/// width, so the words line up), then what it's for (`dim`: the brands).
pub(crate) fn format_row(
    ui: &mut egui::Ui,
    format: &str,
    text: &str,
    dim: bool,
    enabled: bool,
) -> egui::Response {
    let p = crate::theme::pal_ui(ui);
    let w = ui.available_width();
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, r) = ui.allocate_exact_size(Vec2::new(w, 32.0), sense);
    let label = format!("{format} {text}");
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
    if enabled && r.hovered() {
        ui.painter().rect_filled(rect, 6.0, p.hover);
    }
    let fade = |c: egui::Color32| if enabled { c } else { c.gamma_multiply(0.5) };
    let chip = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 8.0, rect.center().y - 10.0),
        Vec2::new(46.0, 20.0),
    );
    let chip_fill = if p.dark {
        egui::Color32::from_gray(64)
    } else {
        egui::Color32::from_gray(222)
    };
    ui.painter().rect_filled(chip, 4.0, fade(chip_fill));
    ui.painter().text(
        chip.center(),
        egui::Align2::CENTER_CENTER,
        format,
        egui::FontId::monospace(11.5),
        fade(p.text),
    );
    let g = ui.painter().layout(
        text.to_string(),
        egui::FontId::proportional(13.5),
        fade(if dim { p.secondary } else { p.text }),
        rect.right() - chip.right() - 20.0,
    );
    let at = egui::pos2(chip.right() + 12.0, rect.center().y - g.size().y / 2.0);
    ui.painter().galley(at, g, p.text);
    if enabled {
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        r
    }
}

/// The panel's blue button, as wide as the panel: an icon, then its
/// words, in the middle. `working`: what it started is under way, so a
/// spinner turns where its icon was (and `text` says so: "Sharing…").
fn accent_button(ui: &mut egui::Ui, icon: Icon, text: &str, enabled: bool, working: bool) -> egui::Response {
    let p = crate::theme::pal_ui(ui);
    let font = egui::FontId::proportional(14.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, egui::Color32::WHITE);
    let (icon_w, gap) = (14.0, 7.0);
    let h = 36.0;
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), sense);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, text));
    let fill = if working {
        p.accent.gamma_multiply(0.7)
    } else if !enabled {
        p.accent.gamma_multiply(0.45)
    } else if r.is_pointer_button_down_on() {
        p.accent.gamma_multiply(0.8)
    } else if r.hovered() {
        p.accent.gamma_multiply(0.9)
    } else {
        p.accent
    };
    ui.painter().rect_filled(rect, h / 2.0, fill);
    let left = rect.center().x - (icon_w + gap + galley.size().x) / 2.0;
    let at = egui::Rect::from_center_size(
        egui::pos2(left + icon_w / 2.0, rect.center().y),
        Vec2::splat(icon_w),
    );
    if working {
        egui::Spinner::new().size(icon_w).color(egui::Color32::WHITE).paint_at(ui, at);
    } else {
        crate::icons::paint(ui.painter(), at, icon, egui::Color32::WHITE);
    }
    let text_at = egui::pos2(at.right() + gap, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(text_at, galley, egui::Color32::WHITE);
    if enabled {
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        r
    }
}

/// The design's picture in the Share panel: its tile's height and color
/// (light in either theme, as on its page), and how wide it's drawn.
const PICTURE_H: f32 = 170.0;
const PICTURE_TILE: egui::Color32 = egui::Color32::from_gray(237);
const PICTURE_PX: u32 = 720;

/// How a shared design is seen now, in a line.
fn share_state(b: &Record, expired: bool) -> String {
    match b.settings.access {
        _ if b.hidden => tr("Taken down after reports: others can't see it").to_string(),
        Access::Public => tr("Anyone can find it, and search engines list it.").to_string(),
        Access::Link if expired => tr("The link has expired").to_string(),
        Access::Link if b.settings.proof => proof_state(b.answer.as_ref(), now_ms()),
        Access::Link => tr!(
            "Only with the link · {time_left}",
            time_left = b.expires.map_or(String::new(), |e| time_left(e, now_ms()))
        ),
        Access::Private => tr("Private: its page and links are off").to_string(),
    }
}

/// A round button in the panel's corner: an icon, and words if any (who
/// can see it), on a faint capsule. `what` names it for screen readers
/// (with its words: "Who can see it: Anyone").
fn pill(ui: &mut egui::Ui, icon: Icon, text: Option<&str>, what: &str, on: bool) -> egui::Response {
    let p = crate::theme::pal_ui(ui);
    let h = 28.0;
    let galley = text.map(|t| {
        ui.painter()
            .layout_no_wrap(t.to_string(), egui::FontId::proportional(13.0), p.text)
    });
    let (icon_w, pad, gap) = (14.0, 10.0, 6.0);
    let w = match &galley {
        Some(g) => pad * 2.0 + icon_w + gap + g.size().x,
        None => h,
    };
    let (rect, r) = ui.allocate_exact_size(Vec2::new(w, h), egui::Sense::click());
    let enabled = ui.is_enabled();
    let name = match text {
        Some(t) => format!("{what}: {t}"),
        None => what.to_string(),
    };
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, &name));
    let a = |light: u8, dark: u8| {
        if p.dark {
            egui::Color32::from_white_alpha(dark)
        } else {
            egui::Color32::from_black_alpha(light)
        }
    };
    let fill = if on || r.is_pointer_button_down_on() {
        a(36, 56)
    } else if r.hovered() && enabled {
        a(24, 38)
    } else {
        a(14, 24)
    };
    ui.painter().rect_filled(rect, h / 2.0, fill);
    let c = if enabled { p.text } else { p.tertiary };
    let icon_at = egui::Rect::from_center_size(
        match &galley {
            Some(_) => egui::pos2(rect.left() + pad + icon_w / 2.0, rect.center().y),
            None => rect.center(),
        },
        Vec2::splat(icon_w),
    );
    crate::icons::paint(ui.painter(), icon_at, icon, c);
    if let Some(g) = galley {
        let at = egui::pos2(icon_at.right() + gap, rect.center().y - g.size().y / 2.0);
        ui.painter().galley(at, g, c);
    }
    if enabled {
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        r
    }
}

/// Open a value's menu for a screenshot (see `ShareUi::peek`).
fn peek(ui: &egui::Ui, r: &egui::Response, open: bool) {
    let id = egui::Popup::default_response_id(r);
    if open && !egui::Popup::is_id_open(ui.ctx(), id) {
        egui::Popup::open_id(ui.ctx(), id);
    }
}

/// Underlined text to click (Update, New link).
fn underlined(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = crate::theme::pal_ui(ui);
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(12.0)
                .color(p.text)
                .underline(),
        )
        .sense(egui::Sense::click()),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A setting's value: underlined, with a chevron (a menu) or a pencil
/// (rename) beside it, so it reads as something to click. `what` names
/// it for screen readers ("License: CC BY 4.0").
fn value_link(ui: &mut egui::Ui, text: &str, icon: Icon, what: &str) -> egui::Response {
    let p = crate::theme::pal_ui(ui);
    let row = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(
                egui::RichText::new(text)
                    .size(13.0)
                    .color(p.text)
                    .underline(),
            );
            let (r, _) = ui.allocate_exact_size(Vec2::splat(13.0), egui::Sense::hover());
            crate::icons::paint(ui.painter(), r, icon, p.secondary);
        })
        .response;
    let r = ui
        .interact(row.rect, ui.scope_id().with(what), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let enabled = ui.is_enabled();
    r.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, format!("{what}: {text}"))
    });
    r
}

impl Studio {
    /// The toolbar's Share and Export button: the panel, or away with it.
    pub(crate) fn toggle_share_panel(&mut self) {
        // (The person's own design is what's shared, not a lesson's copy.)
        self.teach_own_design();
        if self.share.open.is_some() && !self.share.from_menu {
            self.share.open = None;
        } else {
            self.open_share();
            self.share.from_menu = false;
        }
    }

    /// What the design in front's share is remembered by: its id
    /// (`chats_id`), which a copy of its file keeps (Save As, or a copy
    /// made in the Finder: its chats come along). So a share also
    /// remembers its file, and a design whose id is shared from another
    /// file that's still there is a copy, with a share (and a page) of
    /// its own, under the id and its own file. A file that was moved or
    /// renamed (the one remembered is gone) is still the same design.
    pub(crate) fn share_id(&mut self) -> String {
        let id = self.chats_id();
        let path = self.ed.doc.path.as_ref().map(|p| p.display().to_string());
        let copies = format!("{id}@");
        let store = self.share.store();
        let same = |r: &Record| r.design == id || r.design.starts_with(&copies);
        // This file's own.
        if let Some(r) = store.shares.iter().find(|r| same(r) && r.file == path) {
            return r.design.clone();
        }
        // One whose file isn't known yet (shared before it was saved, or
        // by an older ZigZag) or isn't there any more: this is it, here now.
        if let Some(r) = store.shares.iter_mut().find(|r| {
            same(r)
                && r.file
                    .as_ref()
                    .is_none_or(|f| !std::path::Path::new(f).exists())
        }) {
            let design = r.design.clone();
            if path.is_some() {
                r.file = path;
                store.save();
            }
            return design;
        }
        if !store.shares.iter().any(same) {
            return id;
        }
        // A copy of a shared design.
        match path {
            Some(p) => format!("{id}@{:x}", fingerprint(&p)),
            None => format!("{id}@unsaved"),
        }
    }

    /// File › Share…: the panel, on its Share tab.
    pub(crate) fn open_share(&mut self) {
        let id = self.share_id();
        let now = self
            .ed.doc
            .to_svg_without_references()
            .map(|t| fingerprint(&t))
            .unwrap_or(0);
        let before = self.share.store().find(&id).cloned();
        // A proof: what its customer said, now.
        if before.as_ref().is_some_and(|b| b.settings.proof) {
            self.share.answers_asked = None;
        }
        self.share.settings = Some(match &before {
            Some(r) => r.settings.clone(),
            None => Settings::with_defaults(&self.ed.doc.name, self.prefs.share_defaults.as_ref()),
        });
        self.share.now = now;
        self.share.fonts_only_here = self.fonts_only_here();
        self.share.fonts_known = self.font_store.catalogue_known();
        self.share.tab = Tab::Share;
        // (The toolbar's button says otherwise straight after.)
        self.share.from_menu = true;
        self.share.error = None;
        self.share.notice = None;
        self.share.confirm_delete = false;
        self.share.renaming = None;
        self.share.noting = None;
        self.start_share_picture(true);
        self.share.opened = self
            .egui_ctx
            .as_ref()
            .map_or(0, |c| c.cumulative_frame_nr());
        self.share.open = Some(id);
    }

    /// What's uploaded for the design in front. (All of it at once:
    /// a share makes the picture and the plan off the UI thread, see
    /// `apply_share`.)
    #[cfg(test)]
    fn share_upload(&mut self) -> Result<Upload, String> {
        self.plan_now();
        let svg = self
            .ed.doc
            .to_svg_without_references()
            .map_err(|e| format!("Couldn't write the design: {e:#}"))?;
        Ok(self.upload_parts(svg).make())
    }

    /// The design in front as saved (`svg`), with what its picture and
    /// plan are made from.
    pub(crate) fn upload_parts(&self, svg: String) -> UploadParts {
        UploadParts::new(
            svg,
            (self.plan_is_current() && !self.ed.design.blocks.is_empty()).then(|| {
                (
                    self.ed.design.clone(),
                    self.ed.doc.settings.cloth,
                    self.ed.doc.settings.export_options(),
                )
            }),
        )
    }

    /// Start a job on its own thread; `make` puts it together there
    /// (what takes a while, like drawing the picture).
    fn start_share_job(&mut self, design: String, make: impl FnOnce() -> Job + Send + 'static) {
        // Drop any in-flight proof-answer poll so a stale reply cannot overwrite
        // status/answers updated by this job.
        self.share.answers = None;
        self.share.answers_asked = None;
        // Signed in: as the account; else as this computer's guest.
        let (cred, who) = match self.account.signed_in() {
            Some(a) => (Cred::Device(a.device), Some(a.email)),
            None => (Cred::Guest(self.share.store().guest.clone()), None),
        };
        let (tx, rx) = mpsc::channel();
        let ctx = self.egui_ctx.clone();
        let base = self.share.base.clone().or_else(server);
        let no_server = no_server();
        let _ = std::thread::Builder::new()
            .name("zigzag-share".into())
            .spawn(move || {
                let Some(base) = base else {
                    let _ = tx.send(Msg::Failed(no_server));
                    if let Some(c) = &ctx {
                        c.request_repaint();
                    }
                    return;
                };
                run(&base, cred, make(), &|m| {
                    let _ = tx.send(m);
                    if let Some(c) = &ctx {
                        c.request_repaint();
                    }
                });
            });
        self.share.busy = Some(rx);
        self.share.busy_as = who;
        self.share.busy_design = Some(design);
        self.share.busy_file = self.ed.doc.path.as_ref().map(|p| p.display().to_string());
        self.share.error = None;
        self.share.notice = None;
    }

    /// Share the design with settings `s` now (the panel's choices take
    /// effect as they're made), uploading it if it's new or changed.
    fn apply_share(&mut self, design: &str, s: &Settings, before: Option<&Record>) {
        // The design as it is now (not as it was when the panel opened):
        // what's compared, uploaded and remembered are the same thing.
        let planned = self.require_plan();
        let svg = match self.ed.doc.to_svg_without_references() {
            Ok(svg) => svg,
            Err(e) => {
                self.share.error = Some(tr!("Couldn't write the design: {error}", error = format!("{e:#}")));
                self.share_came_to_nothing(design);
                return;
            }
        };
        let now = fingerprint(&svg);
        // (A changed design goes up with its stitches or not at all. Taking
        // it private never waits for them, nor does a setting of one that's
        // there as it is.)
        if let Err(e) = planned
            && s.access != Access::Private
            && before.is_none_or(|b| b.uploaded != now)
        {
            self.share.error = Some(e.to_string());
            self.share_came_to_nothing(design);
            return;
        }
        self.share.now = now;
        // Always pass `UploadParts` lazily: if the design is unchanged and the
        // asset still exists, `parts.make()` never runs; if the server returns
        // 404, `share_to` recovers cleanly by uploading a fresh copy.
        let parts = self.upload_parts(svg);
        let (design, settings, before) = (design.to_string(), s.clone(), before.cloned());
        self.start_share_job(design.clone(), move || Job::ShareParts {
            design,
            settings,
            parts,
            fingerprint: now,
            before,
        });
    }

    /// A share didn't happen: the panel goes back to how the design is
    /// shared (so a choice that failed can be made again, and doesn't go
    /// along with the next), and nothing waits to be copied.
    fn share_came_to_nothing(&mut self, design: &str) {
        self.share.copy_when_done = false;
        if self.share.open.as_deref() == Some(design)
            && let Some(r) = self.share.store().find(design).cloned()
        {
            self.share.settings = Some(r.settings);
        }
    }

    /// The server's answers to a job under way.
    fn take_share_news(&mut self) {
        let Some(rx) = &self.share.busy else { return };
        let msgs: Vec<Msg> = rx.try_iter().collect();
        let done = msgs.iter().any(|m| !matches!(m, Msg::Guest(_)));
        let disconnected =
            msgs.is_empty() && matches!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        let mut failed = false;
        for m in msgs {
            match m {
                Msg::Guest(secret) => {
                    let s = self.share.store();
                    s.guest = Some(secret);
                    s.save();
                }
                Msg::Shared(r, note) => {
                    let current = self.share.store().find(&r.design).cloned();
                    let first = current.is_none();
                    let same_panel = self.share.open.as_deref() == Some(r.design.as_str());
                    let copy = std::mem::take(&mut self.share.copy_when_done);
                    if copy && let (Some(url), Some(ctx)) = (&r.url, &self.egui_ctx) {
                        ctx.copy_text(url.clone());
                    }
                    if same_panel {
                        self.share.notice = match note {
                            Note::NewPage => {
                                Some(tr("Its old page was gone, so this is a new one.").into())
                            }
                            Note::None if first && copy && r.url.is_some() => {
                                Some(tr("Shared, and the link is copied.").into())
                            }
                            Note::None => None,
                        };
                    }
                    self.ws.status = match &r.url {
                        Some(u) => tr!("Shared {name} at {url}", name = r.settings.name, url = u),
                        None => tr!("{name} isn't shared now.", name = r.settings.name),
                    };
                    // (The panel may be another design's by now.)
                    if same_panel {
                        self.share.now = r.uploaded;
                        self.share.settings = Some(r.settings.clone());
                    }
                    let mut r = r;
                    // Preserve any fresher customer answer/status fetched into the
                    // store while this share was in flight on the same server asset.
                    if note != Note::NewPage
                        && let Some(cur) = &current
                        && cur.asset == r.asset
                    {
                        let changed = cur.uploaded != r.uploaded;
                        if r.settings.proof {
                            if let Some(a) = &cur.answer {
                                let newer = r.answer.as_ref().is_none_or(|old| a.at > old.at);
                                if newer {
                                    r.answer = Some(Answer {
                                        current: a.current && !changed,
                                        ..a.clone()
                                    });
                                }
                            }
                        }
                        // (A share carries the status it started with: the
                        // record's now is newer, cleared or not.)
                        r.status = cur.status.clone();
                    }
                    // Whose it is: who the job ran as (not who's signed
                    // in now, which may have changed meanwhile).
                    r.by = self.share.busy_as.clone();
                    // And the file it's of (as known before, if it has
                    // none yet).
                    r.file = self.share.busy_file.clone().or_else(|| {
                        current.and_then(|b| b.file)
                    });
                    // The next share starts the way this one went (not private).
                    if r.settings.access != Access::Private {
                        let d = Some(r.settings.defaults());
                        if self.prefs.share_defaults != d {
                            self.prefs.share_defaults = d;
                            self.prefs.save();
                        }
                    }
                    let s = self.share.store();
                    s.put(r);
                    s.save();
                }
                Msg::Deleted(design) => {
                    let s = self.share.store();
                    s.shares.retain(|r| r.design != design.as_str());
                    s.save();
                    self.ws.status = tr("Deleted from zigzag.diy.").into();
                    let name = self.ed.doc.name.clone();
                    if self.share.open.as_deref() == Some(design.as_str()) {
                        if let Some(st) = &mut self.share.settings {
                            *st = Settings::new(&name);
                        }
                        self.share.notice = Some(tr("Deleted from zigzag.diy.").into());
                    }
                }
                Msg::Failed(why) => {
                    if self.share.open == self.share.busy_design {
                        self.share.error = Some(why);
                    }
                    failed = true;
                }
                // (Asked on a channel of their own.)
                Msg::Answers(_) => {}
                Msg::Status(design, st) => {
                    let s = self.share.store();
                    if let Some(r) = s.shares.iter_mut().find(|r| r.design == design) {
                        r.status = st;
                        s.save();
                    }
                    if self.share.open.as_deref() == Some(design.as_str()) {
                        self.share.notice = Some(tr("Status updated on its page.").into());
                    }
                }
            }
        }
        if failed || disconnected {
            if let Some(design) = self.share.busy_design.clone() {
                self.share_came_to_nothing(&design);
            }
            self.share.copy_when_done = false;
        }
        if done || disconnected {
            self.share.busy = None;
            self.share.busy_design = None;
        }
    }

    /// Ask what customers answered this computer's proofs (those waiting
    /// for an answer, shared as whoever is signed in now), every
    /// `ANSWERS_EVERY` and when a proof's panel opens.
    fn ask_proof_answers(&mut self) {
        if self.share.answers.is_some()
            || self
                .share
                .answers_asked
                .is_some_and(|t| t.elapsed() < ANSWERS_EVERY)
        {
            return;
        }
        self.share.answers_asked = Some(std::time::Instant::now());
        let (cred, who) = match self.account.signed_in() {
            Some(a) => (Cred::Device(a.device), Some(a.email)),
            None => match self.share.store().guest.clone() {
                // (Never a new guest just to ask.)
                Some(g) => (Cred::Guest(Some(g)), None),
                None => return,
            },
        };
        let proofs = self.share.store().proofs_to_ask(who.as_deref());
        if proofs.is_empty() {
            return;
        }
        let Some(base) = self.share.base.clone().or_else(server) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let ctx = self.egui_ctx.clone();
        let _ = std::thread::Builder::new()
            .name("zigzag-answers".into())
            .spawn(move || {
                run(&base, cred, Job::Answers(proofs), &|m| {
                    let _ = tx.send(m);
                    if let Some(c) = &ctx {
                        c.request_repaint();
                    }
                });
            });
        self.share.answers = Some(rx);
    }

    /// The server's answers about proofs: kept, and a new one said in
    /// the status bar.
    fn take_proof_answers(&mut self) {
        let Some(rx) = &self.share.answers else { return };
        let got = match rx.try_recv() {
            Ok(Msg::Answers(got)) => got,
            // (Signed out, or the server unreachable: asked again later.)
            Ok(Msg::Failed(_)) | Err(mpsc::TryRecvError::Disconnected) => Vec::new(),
            Ok(_) | Err(mpsc::TryRecvError::Empty) => return,
        };
        self.share.answers = None;
        let store = self.share.store();
        let (changed, news) = store.take_answers(got);
        if changed {
            store.save();
        }
        if let Some((name, a)) = news {
            self.ws.status = if a.approved {
                tr!("Your customer approved {name}.", name = name)
            } else {
                tr!(
                    "Your customer asked for changes to {name}: {message}",
                    name = name,
                    message = a.message
                )
            };
        }
    }

    /// The panel's foot. Not shared: Share, wide, which approves the
    /// settings. Shared: the link with Copy, under it what's going on (or
    /// what went wrong), and Update after edits or a new link once one
    /// expires, wide where Share was.
    #[allow(clippy::too_many_arguments)]
    fn share_foot(
        &mut self,
        ui: &mut egui::Ui,
        before: Option<&Record>,
        changed: bool,
        expired: bool,
        s: &mut Settings,
        apply: &mut bool,
        delete: &mut bool,
        copy: &mut Option<String>,
    ) {
        let p = crate::theme::pal_ui(ui);
        let busy = self.share.busy.is_some();
        if self.share.confirm_delete {
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                ui.label(tr("Delete it from zigzag.diy?"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // (Not while a share is under way: the two would cross.)
                    if ui.add_enabled(!busy, egui::Button::new(tr("Delete"))).clicked() {
                        *delete = true;
                    }
                    if ui.button(tr("Keep")).clicked() {
                        self.share.confirm_delete = false;
                    }
                });
            });
            return;
        }
        // The link, and a button to copy it (the same height).
        if let Some(u) = before
            .filter(|b| !b.hidden && !expired)
            .and_then(|b| b.url.clone())
        {
            ui.horizontal(|ui| {
                // (Room for the button's words, however long they are.)
                let copy_label = tr("Copy");
                let copy_w = (ui
                    .painter()
                    .layout_no_wrap(
                        copy_label.to_string(),
                        egui::TextStyle::Button.resolve(ui.style()),
                        p.text,
                    )
                    .size()
                    .x
                    + 2.0 * ui.spacing().button_padding.x)
                    .max(56.0);
                let w = ui.available_width() - copy_w - 8.0;
                let mut shown = u.clone();
                ui.add_sized(
                    Vec2::new(w, 28.0),
                    egui::TextEdit::singleline(&mut shown)
                        .font(egui::FontId::proportional(13.0))
                        .align(egui::Align2::LEFT_CENTER),
                )
                .on_hover_text(tr("The design's page"));
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new(copy_label).min_size(Vec2::new(56.0, 28.0)),
                    )
                    .clicked()
                {
                    *copy = Some(u.clone());
                }
            });
        }
        // What's going on: working, what went wrong, or what was done.
        // (`in_button`: a button under it says it's working, with the
        // spinner in it.)
        let line = |ui: &mut egui::Ui, in_button: bool| {
            if let Some(e) = &self.share.error {
                ui.add_space(space::XS);
                ui.add(egui::Label::new(egui::RichText::new(e).color(p.error).size(12.0)).wrap());
            } else if busy && in_button {
            } else if busy {
                ui.add_space(space::XS);
                ui.horizontal(|ui| {
                    ui.spinner();
                    crate::theme::caption(ui, if before.is_some() { tr("Saving…") } else { tr("Sharing…") });
                });
            } else if let Some(n) = &self.share.notice {
                ui.add_space(space::XS);
                crate::theme::caption(ui, n.clone());
            }
        };
        let Some(b) = before else {
            // Not shared: Get Share Link.
            // (While it's going up the button says so, and can't be
            // pressed again.)
            if accent_button(
                ui,
                Icon::Link,
                if busy { tr("Sharing…") } else { tr("Get Share Link") },
                !busy && !self.ed.doc.shapes.is_empty(),
                busy,
            )
            .on_hover_text(tr("Put it on zigzag.diy as set above, and copy its address"))
            .clicked()
            {
                self.share.copy_when_done = true;
                *apply = true;
            }
            line(ui, true);
            return;
        };
        if let Some(by) = &self.share.locked {
            ui.add_space(space::XS);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                crate::icons::paint(ui.painter(), r, Icon::Lock, p.secondary);
                crate::theme::caption(
                    ui,
                    tr!(
                        "Shared from {by}. Sign in as them in Settings › Account to change it.",
                        by = by
                    ),
                );
            });
            return;
        }
        let update = changed && b.settings.access != Access::Private;
        line(ui, update || expired);
        if update {
            ui.add_space(space::S);
            if accent_button(ui, Icon::Refresh, if busy { tr("Saving…") } else { tr("Update") }, !busy, busy)
                .on_hover_text(tr("Changed since it was shared: put this version up"))
                .clicked()
            {
                *apply = true;
            }
        } else if expired {
            ui.add_space(space::S);
            if accent_button(ui, Icon::Link, if busy { tr("Sharing…") } else { tr("New link") }, !busy, busy).clicked() {
                s.access = Access::Link;
                self.share.fresh_link = true;
                *apply = true;
            }
        }
        // A proof's changes asked for: what the customer said.
        if let Some(a) = Some(b)
            .filter(|b| b.settings.proof && b.settings.access == Access::Link && !b.hidden)
            .and_then(|b| b.answer.as_ref())
            .filter(|a| !a.approved && !a.message.is_empty())
        {
            ui.add_space(space::XS);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("“{}”", a.message))
                        .color(p.secondary)
                        .size(12.0),
                )
                .wrap(),
            );
        }
    }

    /// The design's picture, wide, on a light tile (as its page shows it).
    /// Drawn off the UI thread when the panel opens; nothing to show (no
    /// stitches yet) and there's no tile.
    fn share_picture(&mut self, ui: &mut egui::Ui) {
        if let Some(rx) = &self.share.picture_job {
            match rx.try_recv() {
                Ok(img) => {
                    self.share.picture_job = None;
                    self.share.picture = img.map(|img| {
                        ui.ctx()
                            .load_texture("share-picture", img, egui::TextureOptions::LINEAR)
                    });
                }
                Err(mpsc::TryRecvError::Empty) => {}
                // (Its drawing came to nothing: no tile, not a spinner
                // for good.)
                Err(mpsc::TryRecvError::Disconnected) => self.share.picture_job = None,
            }
        }
        // (Stitches planned since it was drawn, or only now there at all,
        // for a design just opened: drawn again, the last one showing
        // meanwhile.)
        if self.share.picture_job.is_none()
            && self.share.picture_for != self.ed.replans
            && !self.ed.planner.pending
            && !self.ed.design.blocks.is_empty()
        {
            self.start_share_picture(false);
        }
        let drawing = self.share.picture_job.is_some();
        if self.share.picture.is_none() && !drawing {
            return;
        }
        if drawing {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        let (rect, r) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), PICTURE_H), egui::Sense::hover());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tr("The design")));
        ui.painter().rect_filled(rect, 12.0, PICTURE_TILE);
        let inner = rect.shrink(10.0);
        match &self.share.picture {
            Some(t) => {
                let size = t.size_vec2();
                let k = (inner.width() / size.x).min(inner.height() / size.y);
                ui.painter().image(
                    t.id(),
                    egui::Rect::from_center_size(inner.center(), size * k),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            None => {
                let at = egui::Rect::from_center_size(inner.center(), Vec2::splat(18.0));
                egui::Spinner::new()
                    .color(egui::Color32::from_gray(140))
                    .paint_at(ui, at);
            }
        }
    }

    /// Draw the design's picture for the panel, on its own thread.
    fn start_share_picture(&mut self, fresh: bool) {
        if fresh {
            self.share.picture = None;
        }
        self.share.picture_job = None;
        self.share.picture_for = self.ed.replans;
        if self.ed.design.blocks.is_empty() {
            return;
        }
        let design = self.ed.design.clone();
        let (tx, rx) = mpsc::channel();
        self.share.picture_job = Some(rx);
        std::thread::spawn(move || {
            let opt = zigzag::formats::preview::PreviewOptions {
                hoop_mm: None,
                background: [PICTURE_TILE.r(), PICTURE_TILE.g(), PICTURE_TILE.b()],
                show_jumps: false,
                ..Default::default()
            };
            let img = zigzag::formats::preview::render_rgba(&design, &opt, PICTURE_PX)
                .ok()
                .map(|(w, h, px)| {
                    egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &px)
                });
            let _ = tx.send(img);
        });
    }

    /// The settings under the gear: everything but who can see it.
    fn share_settings(
        &mut self,
        ui: &mut egui::Ui,
        before: Option<&Record>,
        s: &mut Settings,
        apply: &mut bool,
        set_status: &mut Option<Option<(String, String)>>,
    ) {
        let shared = before.is_some();
        let now = before.map(|b| b.settings.access).unwrap_or(s.access);
        crate::theme::form(ui, "share-more", |fm| {
            fm.row(tr("Name"), |ui, lid| {
                if let Some(name) = &mut self.share.renaming {
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(200.0)).labelled_by(lid);
                    if !r.has_focus() && !r.lost_focus() {
                        r.request_focus();
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.share.renaming = None;
                    } else if r.lost_focus() {
                        let n = name.trim().to_string();
                        self.share.renaming = None;
                        if !n.is_empty() && n != s.name {
                            s.name = n;
                            *apply = before.is_some();
                        }
                    }
                } else if value_link(ui, &s.name, Icon::Pencil, tr("Name")).clicked() {
                    self.share.renaming = Some(s.name.clone());
                }
            });
            // A link: how long.
            if s.access == Access::Link || now == Access::Link {
                fm.row(tr("Link works"), |ui, _| {
                    let len = tr(LINK_DAYS.iter().find(|l| l.0 == s.days).map_or("forever", |l| l.2));
                    let how_long = value_link(ui, len, Icon::ChevronDown, tr("Link works"));
                    peek(ui, &how_long, self.share.peek == Some("length"));
                    egui::Popup::menu(&how_long).show(|ui| {
                        ui.set_width(200.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for (k, (d, title, _)) in LINK_DAYS.into_iter().enumerate() {
                            let what = if k == 0 { tr("Recommended") } else { "" };
                            if choice_narrow(ui, s.days == d, tr(title), what) && s.days != d {
                                s.days = d;
                                s.access = Access::Link;
                                // (A new link, for the new length.)
                                self.share.fresh_link = shared;
                                *apply = shared;
                            }
                        }
                    });
                });
            }
            // (A proof gives nothing to use: no license.)
            if !s.proof {
            fm.row(tr("License"), |ui, _| {
                let lic = value_link(ui, tr(license_name(&s.license)), Icon::ChevronDown, tr("License"))
                    .on_hover_text(tr("What others may do with it"));
                peek(ui, &lic, self.share.peek == Some("license"));
                egui::Popup::menu(&lic).show(|ui| {
                    options_menu(ui);
                    for (k, (id, name, what)) in LICENSES.into_iter().enumerate() {
                        if k > 0 {
                            divider(ui);
                        }
                        let what = if k == 0 { tr!("Recommended. {what}", what = tr(what)) } else { tr(what).to_string() };
                        if choice(ui, s.license == id, tr(name), &what) && s.license != id {
                            s.license = id.to_string();
                            *apply = before.is_some();
                        }
                    }
                });
            });
            }
            fm.row(tr("Downloads"), |ui, _| {
                let dl = value_link(
                    ui,
                    if s.proof {
                        tr("Nothing: a proof to approve")
                    } else if s.editable {
                        tr("Editable design and machine files")
                    } else {
                        tr("Machine files only")
                    },
                    Icon::ChevronDown,
                    tr("Downloads"),
                )
                .on_hover_text(tr("What others can download"));
                peek(ui, &dl, self.share.peek == Some("downloads"));
                egui::Popup::menu(&dl).show(|ui| {
                    options_menu(ui);
                    if choice(
                        ui,
                        s.editable && !s.proof,
                        tr("Editable design and machine files"),
                        tr("Recommended. Others can open it in ZigZag and change it, as well as sew it."),
                    ) && (!s.editable || s.proof)
                    {
                        s.editable = true;
                        s.proof = false;
                        *apply = before.is_some();
                    }
                    divider(ui);
                    if choice(ui, !s.editable && !s.proof, tr("Machine files only"), tr("Others can sew it, not change it."))
                        && (s.editable || s.proof)
                    {
                        s.editable = false;
                        s.proof = false;
                        *apply = before.is_some();
                    }
                    divider(ui);
                    if choice(
                        ui,
                        s.proof,
                        tr("Nothing: a proof to approve"),
                        tr("For a customer. They see it, its size and threads, and approve it or ask for changes. Only with the link."),
                    ) && !s.proof
                    {
                        s.proof = true;
                        if s.access == Access::Public {
                            s.access = Access::Link;
                        }
                        *apply = before.is_some();
                    }
                });
            });
            // Shared: the order's status on its page, and a line for the customer.
            if let Some(b) = before.filter(|b| b.settings.access != Access::Private) {
                let cur = b.status.clone();
                let key = cur.as_ref().map(|c| c.key.clone());
                fm.row(tr("Status"), |ui, _| {
                    let st = value_link(ui, tr(OrderStatus::name(key.as_deref())), Icon::ChevronDown, tr("Status"))
                        .on_hover_text(tr("What its page says about the order. The link stays the same."));
                    peek(ui, &st, self.share.peek == Some("status"));
                    egui::Popup::menu(&st).show(|ui| {
                        ui.set_width(220.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if choice_narrow(ui, key.is_none(), tr("None"), tr("Not on its page")) && key.is_some() {
                            *set_status = Some(None);
                        }
                        for (k, name) in STATUSES {
                            if choice_narrow(ui, key.as_deref() == Some(k), tr(name), "") && key.as_deref() != Some(k) {
                                // (A new status starts without the last one's note.)
                                *set_status = Some(Some((k.to_string(), String::new())));
                            }
                        }
                    });
                });
                if let Some(c) = &cur {
                    fm.row(tr("Note"), |ui, lid| {
                        if let Some(note) = &mut self.share.noting {
                            let r = ui
                                .add(egui::TextEdit::singleline(note).char_limit(140).desired_width(200.0).hint_text(tr("A line for your customer")))
                                .labelled_by(lid);
                            if !r.has_focus() && !r.lost_focus() {
                                r.request_focus();
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                self.share.noting = None;
                            } else if r.lost_focus() {
                                let n = note.trim().to_string();
                                self.share.noting = None;
                                if n != c.note {
                                    *set_status = Some(Some((c.key.clone(), n)));
                                }
                            }
                        } else {
                            let shown = if c.note.is_empty() { tr("Add a line for your customer") } else { c.note.as_str() };
                            if value_link(ui, shown, Icon::Pencil, tr("Note")).clicked() {
                                self.share.noting = Some(c.note.clone());
                            }
                        }
                    });
                }
            }
        });
        if shared {
            ui.add_space(space::S);
            if underlined(ui, tr("Delete from zigzag.diy…")).clicked() {
                self.share.confirm_delete = true;
            }
        }
    }

    pub fn share_window(&mut self, ctx: &egui::Context) {
        self.take_share_news();
        self.take_proof_answers();
        self.ask_proof_answers();
        let Some(design) = self.share.open.clone() else {
            return;
        };
        if !self.share.fonts_known && self.font_store.catalogue_known() {
            self.share.fonts_only_here = self.fonts_only_here();
            self.share.fonts_known = true;
        }
        // The panel is one design's: another in front (a tab changed, a
        // file opened) and it's gone, so nothing of this design goes to
        // that one's page.
        if design != self.share_id() {
            self.share.open = None;
            return;
        }
        let Some(mut s) = self.share.settings.take() else {
            return;
        };
        // (A screenshot of a setting's menu: the settings it's among, open.)
        if self.share.peek.is_some_and(|k| k != "who") {
            self.share.more = true;
        }
        // (Escape ends a rename, not the panel as well.)
        let was_renaming = self.share.renaming.is_some() || self.share.noting.is_some();
        let before = self.share.store().find(&design).cloned();
        // Shared from an account that isn't signed in here: only it can change it.
        let me = self.account.signed_in().map(|a| a.email);
        let locked = before
            .as_ref()
            .and_then(|b| b.by.clone())
            .filter(|by| me.as_ref() != Some(by));
        self.share.locked = locked.clone();
        let busy = self.share.busy.is_some() || locked.is_some();
        let changed = before
            .as_ref()
            .is_some_and(|b| b.uploaded != self.share.now);
        // What's chosen here takes effect at once (or once the job that
        // was started with it is done).
        let mut apply = !busy && self.share.apply_after.as_deref() == Some(design.as_str());
        if apply {
            self.share.apply_after = None;
        }
        let mut close = false;
        let mut copy: Option<String> = None;
        let mut delete = false;
        // A status chosen (Some(None): none).
        let mut set_status: Option<Option<(String, String)>> = None;
        let anchor = self.share.anchor;
        let mut area = egui::Area::new(egui::Id::unique("share-panel"))
            .order(egui::Order::Foreground)
            .constrain(true);
        let menu = self.share.from_menu;
        area = match anchor {
            // From the File menu: in the middle of the window. (Its top is
            // fixed, half a shared panel's height above the middle, so it
            // doesn't jump when the link appears under it.)
            Some(_) if menu => {
                let c = ctx.content_rect().center();
                area.pivot(egui::Align2::CENTER_TOP)
                    .fixed_pos(egui::pos2(c.x, (c.y - 170.0).max(60.0)))
            }
            Some(r) => area
                .pivot(egui::Align2::RIGHT_TOP)
                .fixed_pos(egui::pos2(r.right() + 6.0, r.bottom() + 6.0)),
            None => area
                .pivot(egui::Align2::CENTER_TOP)
                .fixed_pos(egui::pos2(ctx.content_rect().center().x, 90.0)),
        };
        let shown = area.show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(egui::Margin::same(16))
                .corner_radius(12.0)
                .show(ui, |ui| {
                    ui.set_width(380.0);
                    // Share or Export; who can see it and the settings in
                    // the corner (the design and its button are what's
                    // looked at); close.
                    let who_now = before.as_ref().map(|b| b.settings.access).unwrap_or(s.access);
                    ui.horizontal(|ui| {
                        ui.set_min_height(28.0);
                        if menu {
                            ui.label(
                                egui::RichText::new(tr("Share"))
                                    .size(15.0)
                                    .strong()
                                    .color(crate::theme::pal_ui(ui).text),
                            );
                        } else {
                            crate::theme::segmented(
                                ui,
                                "share-tab",
                                &mut self.share.tab,
                                &[(Tab::Share, tr("Share")), (Tab::Export, tr("Export"))],
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if crate::theme::icon_button(ui, Icon::Close, tr("Close"), false, 22.0).clicked() {
                                close = true;
                            }
                            if self.share.tab != Tab::Share {
                                return;
                            }
                            ui.add_space(2.0);
                            if pill(ui, Icon::Gear, None, tr("More"), self.share.more).clicked() {
                                self.share.more = !self.share.more;
                            }
                            ui.add_space(2.0);
                            ui.add_enabled_ui(!busy, |ui| {
                                // (Before it's shared, the choice waits for Share.)
                                let shared = before.is_some();
                                let now = who_now;
                                let (icon, label) = match now {
                                    Access::Public => (Icon::Globe, tr("Anyone")),
                                    Access::Link => (Icon::Link, tr("Anyone with the link")),
                                    Access::Private => (Icon::Lock, tr("Only you")),
                                };
                                let who = pill(ui, icon, Some(label), tr("Who can see it"), false);
                                peek(ui, &who, self.share.peek == Some("who"));
                                egui::Popup::menu(&who).show(|ui| {
                                    options_menu(ui);
                                    // (A proof is only for whoever it's sent to.)
                                    let anyone = ui
                                        .add_enabled_ui(!s.proof, |ui| {
                                            choice(ui, now == Access::Public, tr("Anyone"), if s.proof {
                                                tr("Not for a proof: it's only for the customer you send it to.")
                                            } else {
                                                tr("Anyone can find it, and search engines list it.")
                                            })
                                        })
                                        .inner;
                                    if anyone && !s.proof {
                                        s.access = Access::Public;
                                        apply = shared && now != Access::Public;
                                    }
                                    divider(ui);
                                    if choice(ui, now == Access::Link, tr("Anyone with the link"), tr("Only people you send it to. Forever, unless you choose a time.")) {
                                        s.access = Access::Link;
                                        apply = shared && now != Access::Link;
                                    }
                                    if shared {
                                        divider(ui);
                                        if choice(ui, now == Access::Private, tr("Only you"), tr("Its page and links stop working.")) {
                                            s.access = Access::Private;
                                            apply = now != Access::Private;
                                        }
                                    }
                                });
                            });
                        });
                    });
                    ui.add_space(space::M);
                    if self.share.tab == Tab::Export {
                        if self.export_list(ui) {
                            close = true;
                        }
                        return;
                    }

                    let expired = before.as_ref().is_some_and(|b| {
                        b.settings.access == Access::Link && b.expires.is_none_or(|e| e <= now_ms() + 60_000)
                    });

                    // The design, as its page will show it.
                    self.share_picture(ui);

                    // Who can see it, in words (shared: how it is now).
                    ui.add_space(space::S);
                    ui.horizontal_wrapped(|ui| {
                        let p = crate::theme::pal_ui(ui);
                        let (line, warn) = match &before {
                            Some(b) => (share_state(b, expired), b.hidden),
                            None => (
                                match s.access {
                                    Access::Public => tr("Anyone can find it, and search engines list it."),
                                    Access::Link => tr("Only people you send it to. Forever, unless you choose a time."),
                                    Access::Private => tr("Its page and links stop working."),
                                }
                                .to_string(),
                                false,
                            ),
                        };
                        ui.label(
                            egui::RichText::new(line)
                                .size(12.0)
                                .color(if warn { p.warning } else { p.secondary }),
                        );
                        // Never shared anything: what a share looks like.
                        if before.is_none()
                            && self.share.store().shares.is_empty()
                            && underlined(ui, tr("See an example"))
                                .on_hover_text(tr("A shared design's page on zigzag.diy"))
                                .clicked()
                        {
                            crate::sew::open_url(EXAMPLE_URL);
                        }
                    });

                    // The rest, under the gear: labelled, the value
                    // underlined (a menu, or the pencil to rename). The
                    // defaults are good.
                    if self.share.more {
                        ui.add_space(space::S);
                        let p = crate::theme::pal_ui(ui);
                        egui::Frame::new()
                            .fill(if p.dark {
                                egui::Color32::from_white_alpha(10)
                            } else {
                                egui::Color32::from_black_alpha(8)
                            })
                            .corner_radius(12.0)
                            .inner_margin(egui::Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add_enabled_ui(!busy, |ui| {
                                    self.share_settings(ui, before.as_ref(), &mut s, &mut apply, &mut set_status);
                                });
                            });
                    }

                    // Lettering another device can't set as it is here.
                    if s.editable && !s.proof && !self.share.fonts_only_here.is_empty() {
                        ui.add_space(space::S);
                        crate::theme::caption(ui, crate::fonts::only_here_note(&self.share.fonts_only_here));
                    }

                    // The foot: Share, or the link.
                    ui.add_space(space::M);
                    self.share_foot(ui, before.as_ref(), changed, expired, &mut s, &mut apply, &mut delete, &mut copy);

                    // Whose the share is.
                    if me.is_none() && self.share.locked.is_none() {
                        ui.add_space(space::S);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(tr("Shared without an account, so it can be changed only from this computer. Sign in in Settings › Account to change it anywhere."))
                                    .size(11.0)
                                    .color(crate::theme::pal_ui(ui).secondary),
                            )
                            .wrap(),
                        );
                    }
                });
        });
        if let Some(u) = copy {
            ctx.copy_text(u);
            self.share.notice = Some(tr("Link copied.").into());
            self.share.error = None;
        }
        if !busy {
            if apply && !delete && set_status.is_some() && before.is_some() {
                self.share.apply_after = Some(design.clone());
            }
            if let (Some(st), Some(b)) = (set_status, before.as_ref()) {
                let (design, asset) = (b.design.clone(), b.asset.clone());
                self.start_share_job(design.clone(), move || Job::Status {
                    design,
                    asset,
                    status: st,
                });
            } else if delete {
                self.share.confirm_delete = false;
                if let Some(b) = before.clone() {
                    let design = b.design.clone();
                    self.start_share_job(design, move || Job::Delete(b));
                }
            } else if apply {
                // (Private before it's shared is nothing to do.)
                if before.is_some() || s.access != Access::Private {
                    // A new link asked for: as if the old one had run out.
                    let mut before = before.clone();
                    if std::mem::take(&mut self.share.fresh_link)
                        && let Some(b) = &mut before
                    {
                        b.expires = None;
                    }
                    self.apply_share(&design, &s, before.as_ref());
                }
            }
        }
        self.share.settings = Some(s);
        // Away with a click elsewhere (not on the button that opened it,
        // nor in one of its own menus), or Escape.
        let outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer.interact_pos().is_some_and(|at| {
                    !shown.response.rect.contains(at) && !anchor.is_some_and(|a| a.contains(at))
                })
        });
        let escape = !was_renaming
            && self.share.renaming.is_none()
            && self.share.noting.is_none()
            && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let menus = egui::Popup::is_any_open(ctx);
        if close
            || escape && !menus
            || outside && !menus && ctx.cumulative_frame_nr() > self.share.opened + 1
        {
            self.share.open = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use serde_json::{Value, json};
    #[allow(unused_imports)]
    use std::path::PathBuf;
    #[allow(unused_imports)]
    use zigzag::trn;
    use std::sync::{Arc, Mutex};

    /// A pretend zigzag-server: the routes sharing uses, with what was
    /// asked of it written down.
    struct Fake {
        base: String,
        log: Arc<Mutex<Vec<String>>>,
        state: Arc<Mutex<Value>>,
    }

    fn fake() -> Fake {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!(
            "http://127.0.0.1:{}",
            server.server_addr().to_ip().unwrap().port()
        );
        let log: Arc<Mutex<Vec<String>>> = Arc::default();
        let state = Arc::new(Mutex::new(json!({ "assets": {}, "settings_doc": {} })));
        let (l, st) = (log.clone(), state.clone());
        std::thread::spawn(move || {
            for mut r in server.incoming_requests() {
                let mut body = Vec::new();
                let _ = std::io::Read::read_to_end(r.as_reader(), &mut body);
                let auth = r
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("Authorization"))
                    .map(|h| h.value.to_string())
                    .unwrap_or_default();
                let method = r.method().to_string();
                let url = r.url().to_string();
                l.lock().unwrap().push(format!("{method} {url}"));
                let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let mut s = st.lock().unwrap();
                let parts: Vec<&str> = url.trim_start_matches('/').split('/').collect();
                let (status, reply) = match (method.as_str(), parts.as_slice()) {
                    ("POST", ["v1", "guest"]) => {
                        (201, json!({ "secret": "s".repeat(43), "token": "tok" }))
                    }
                    ("POST", ["v1", "session"]) if b["guest"] == "s".repeat(43) => {
                        (200, json!({ "token": "tok" }))
                    }
                    // Email sign-in (zigzag-server's email.ts): the code is 123456.
                    ("POST", ["v1", "session"]) if b["device"] == "device-token" => {
                        (200, json!({ "token": "tok" }))
                    }
                    ("POST", ["v1", "email", "start"]) => (200, json!({ "sent": true })),
                    ("POST", ["v1", "email", "verify"]) if b["code"] == "123456" => {
                        // The guest's files are the account's now.
                        let claimed = if b["guest"] == "s".repeat(43) {
                            s["claimed"] = json!(true);
                            s["assets"].as_object().unwrap().len()
                        } else {
                            0
                        };
                        (
                            200,
                            json!({
                                "user": { "email": b["email"] },
                                "device": "device-token",
                                "claimed": claimed,
                                "token": "tok",
                            }),
                        )
                    }
                    ("POST", ["v1", "email", "verify"]) => (
                        401,
                        json!({ "error": { "code": "code", "message": "That code isn't right." } }),
                    ),
                    // Screen names (zigzag-server's names.ts): "taken-name" is someone's.
                    ("GET", ["v1", "me"]) => {
                        let sn = s["screen_name"]
                            .as_str()
                            .unwrap_or("dreamy-applique-575")
                            .to_string();
                        (
                            200,
                            json!({ "user": { "screenName": sn, "name": s["display_name"].clone() } }),
                        )
                    }
                    ("GET", ["v1", "screen-names", n]) => {
                        let n = n.to_string();
                        let valid = n.len() >= 3;
                        let available = valid && n != "taken-name";
                        let reason = if !valid {
                            Some("Too short")
                        } else if !available {
                            Some("Taken")
                        } else {
                            None
                        };
                        (
                            200,
                            json!({ "name": n, "valid": valid, "available": available, "reason": reason }),
                        )
                    }
                    ("PATCH", ["v1", "me"]) => {
                        if b["screenName"] == "taken-name" {
                            (
                                409,
                                json!({ "error": { "code": "taken", "message": "Taken." } }),
                            )
                        } else {
                            if let Some(n) = b["screenName"].as_str() {
                                s["screen_name"] = json!(n);
                            }
                            if let Some(n) = b["name"].as_str() {
                                s["display_name"] = json!(n);
                            }
                            (
                                200,
                                json!({ "user": { "screenName": s["screen_name"].clone(), "name": s["display_name"].clone() } }),
                            )
                        }
                    }
                    // Settings that follow you (account-settings.ts): newest per key wins.
                    ("GET", ["v1", "me", "settings"]) => {
                        let doc = s["settings_doc"].clone();
                        let mut settings = serde_json::Map::new();
                        let mut times = serde_json::Map::new();
                        for (k, e) in doc.as_object().into_iter().flatten() {
                            times.insert(k.clone(), e["t"].clone());
                            if !e["v"].is_null() {
                                settings.insert(k.clone(), e["v"].clone());
                            }
                        }
                        (
                            200,
                            json!({ "settings": settings, "times": times, "updated": 1 }),
                        )
                    }
                    ("PATCH", ["v1", "me", "settings"]) => {
                        for (k, c) in b["changes"].as_object().into_iter().flatten() {
                            let t = c["t"].as_u64().unwrap_or(0);
                            if s["settings_doc"][k]["t"].as_u64().unwrap_or(0) < t {
                                s["settings_doc"][k] = json!({ "v": c["value"].clone(), "t": t });
                            }
                        }
                        (200, json!({}))
                    }
                    ("POST", ["v1", "signout"]) => {
                        s["signed_out"] = json!(true);
                        (200, json!({ "ok": true }))
                    }
                    ("POST", ["v1", "session"]) => (
                        401,
                        json!({ "error": { "code": "guest", "message": "unknown" } }),
                    ),
                    _ if auth != "Bearer tok" => (
                        401,
                        json!({ "error": { "code": "auth", "message": "Sign in." } }),
                    ),
                    ("POST", ["v1", "assets"]) => {
                        let id = format!("a{}", s["assets"].as_object().unwrap().len() + 1);
                        s["assets"][&id] = json!({ "access": "private", "etag": null });
                        (201, json!({ "id": id }))
                    }
                    (_, ["v1", "assets", id, ..]) if s["assets"][*id].is_null() => (
                        404,
                        json!({ "error": { "code": "not_found", "message": "Not found." } }),
                    ),
                    ("GET", ["v1", "assets", _, "versions"]) => (200, json!({ "versions": [] })),
                    // What customers answered a proof (proofs.ts): newest first.
                    ("GET", ["v1", "assets", id, "answers"]) => {
                        let a = &s["assets"][*id];
                        (
                            200,
                            json!({ "proof": a["proof"].clone(), "status": a["status"].clone(), "answers": a["answers"].as_array().cloned().unwrap_or_default() }),
                        )
                    }
                    ("PUT", ["v1", "assets", id]) => {
                        s["assets"][*id]["etag"] = json!("e1");
                        s["assets"][*id]["svg"] = json!(String::from_utf8_lossy(&body));
                        (200, json!({ "etag": "e1" }))
                    }
                    ("PUT", ["v1", "assets", id, "preview"]) => {
                        s["assets"][*id]["preview"] = json!(body.starts_with(b"\x89PNG"));
                        (200, json!({}))
                    }
                    ("PUT", ["v1", "assets", id, "plan"]) => {
                        let ok = r
                            .headers()
                            .iter()
                            .any(|h| h.field.equiv("X-Design-Etag") && h.value.as_str() == "e1");
                        s["assets"][*id]["plan"] = json!(ok && body.starts_with(b"ZZPLAN"));
                        (200, json!({}))
                    }
                    ("PATCH", ["v1", "assets", id]) => {
                        let a = &mut s["assets"][*id];
                        for k in ["name", "access", "license", "editable", "proof"] {
                            a[k] = b[k].clone();
                        }
                        let url = (b["access"] == "public")
                            .then(|| format!("https://zigzag.diy/share/{id}"));
                        (200, json!({ "shareUrl": url, "hidden": false }))
                    }
                    // An order's status (proofs.ts): set, or cleared with null.
                    ("PUT", ["v1", "assets", id, "status"]) => {
                        let st = if b["status"].is_null() {
                            Value::Null
                        } else {
                            json!({ "status": b["status"].clone(), "note": b["note"].clone(), "at": 5 })
                        };
                        s["assets"][*id]["status"] = st.clone();
                        (200, json!({ "status": st }))
                    }
                    ("POST", ["v1", "assets", id, "signed"]) => {
                        let n = s["assets"][*id]["signed"].as_u64().unwrap_or(0) + 1;
                        s["assets"][*id]["signed"] = json!(n);
                        let exp = now_ms() + b["expiresIn"].as_u64().unwrap() * 1000;
                        (
                            201,
                            json!({ "url": format!("https://zigzag.diy/share/{id}?s={n}"), "expires": exp }),
                        )
                    }
                    ("POST", ["v1", "assets", id, "signed", "revoke"]) => {
                        s["assets"][*id]["revoked"] = json!(true);
                        (200, json!({ "ok": true }))
                    }
                    ("DELETE", ["v1", "assets", id]) => {
                        s["assets"].as_object_mut().unwrap().remove(*id);
                        (200, json!({ "ok": true }))
                    }
                    _ => (
                        404,
                        json!({ "error": { "code": "not_found", "message": "Not found." } }),
                    ),
                };
                drop(s);
                let _ = r.respond(
                    tiny_http::Response::from_string(reply.to_string()).with_status_code(status),
                );
            }
        });
        Fake { base, log, state }
    }

    fn go(f: &Fake, guest: Option<String>, job: Job) -> Vec<Msg> {
        let out = Mutex::new(Vec::new());
        run(&f.base, Cred::Guest(guest), job, &|m| {
            out.lock().unwrap().push(m)
        });
        out.into_inner().unwrap()
    }

    fn upload() -> Upload {
        Upload {
            svg: "<svg/>".into(),
            picture: Some(b"\x89PNG....".to_vec()),
            plan: Some(b"ZZPLAN..".to_vec()),
        }
    }

    fn shared(msgs: Vec<Msg>) -> (Option<String>, Record, Note) {
        let mut guest = None;
        for m in msgs {
            match m {
                Msg::Guest(s) => guest = Some(s),
                Msg::Shared(r, n) => return (guest, r, n),
                Msg::Failed(why) => panic!("{why}"),
                Msg::Deleted(_) => panic!("deleted"),
                Msg::Answers(_) => panic!("answers"),
                Msg::Status(..) => panic!("status"),
            }
        }
        panic!("no answer")
    }

    #[test]
    fn a_first_share_makes_a_guest_and_a_public_page() {
        let f = fake();
        let s = Settings::new("Bee");
        let job = Job::Share {
            design: "d1".into(),
            settings: s,
            upload: Some(upload()),
            fingerprint: 7,
            before: None,
        };
        let (guest, r, note) = shared(go(&f, None, job));
        assert_eq!(guest.as_deref(), Some("s".repeat(43).as_str()));
        assert_eq!(note, Note::None);
        assert_eq!(r.url.as_deref(), Some("https://zigzag.diy/share/a1"));
        assert_eq!((r.asset.as_str(), r.uploaded), ("a1", 7));
        let st = f.state.lock().unwrap();
        let a = &st["assets"]["a1"];
        assert_eq!(a["svg"], "<svg/>");
        assert_eq!(
            (a["preview"].clone(), a["plan"].clone()),
            (json!(true), json!(true))
        );
        assert_eq!(a["access"], "public");
        assert_eq!(a["license"], "CC-BY-4.0");
        assert_eq!(a["editable"], true);
    }

    #[test]
    fn every_setting_reaches_the_server() {
        let f = fake();
        let secret = Some("s".repeat(43));
        let mut s = Settings::new("Bee");
        let job = Job::Share {
            design: "d".into(),
            settings: s.clone(),
            upload: Some(upload()),
            fingerprint: 1,
            before: None,
        };
        let (_, r, _) = shared(go(&f, secret.clone(), job));

        // A link for three days, no editable design, another license.
        s.access = Access::Link;
        s.days = 3;
        s.editable = false;
        s.license = "CC-BY-NC-4.0".into();
        let job = Job::Share {
            design: "d".into(),
            settings: s.clone(),
            upload: None,
            fingerprint: 1,
            before: Some(r),
        };
        let (_, r, _) = shared(go(&f, secret.clone(), job));
        assert_eq!(r.url.as_deref(), Some("https://zigzag.diy/share/a1?s=1"));
        let left = r.expires.unwrap() - now_ms();
        assert!(
            (3 * 86_400_000 - 60_000..=3 * 86_400_000).contains(&left),
            "{left}"
        );
        {
            let st = f.state.lock().unwrap();
            let a = &st["assets"]["a1"];
            assert_eq!(
                a["access"], "private",
                "a link is a signed link to a private file"
            );
            assert_eq!(
                (a["editable"].clone(), a["license"].clone()),
                (json!(false), json!("CC-BY-NC-4.0"))
            );
        }
        // Nothing changed was uploaded again.
        assert_eq!(
            f.log
                .lock()
                .unwrap()
                .iter()
                .filter(|l| l.starts_with("PUT"))
                .count(),
            3
        );

        // The name changed: the link already sent keeps working.
        s.name = "Bumble".into();
        let job = Job::Share {
            design: "d".into(),
            settings: s.clone(),
            upload: None,
            fingerprint: 1,
            before: Some(r),
        };
        let (_, r, _) = shared(go(&f, secret.clone(), job));
        assert_eq!(r.url.as_deref(), Some("https://zigzag.diy/share/a1?s=1"));
        assert_eq!(f.state.lock().unwrap()["assets"]["a1"]["name"], "Bumble");

        // Private: no page, every link revoked.
        s.access = Access::Private;
        let job = Job::Share {
            design: "d".into(),
            settings: s,
            upload: None,
            fingerprint: 1,
            before: Some(r),
        };
        let (_, r, _) = shared(go(&f, secret, job));
        assert_eq!(r.url, None);
        assert_eq!(f.state.lock().unwrap()["assets"]["a1"]["revoked"], true);
    }

    #[test]
    fn a_changed_design_is_uploaded_again_to_the_same_page() {
        let f = fake();
        let secret = Some("s".repeat(43));
        let s = Settings::new("Bee");
        let job = Job::Share {
            design: "d".into(),
            settings: s.clone(),
            upload: Some(upload()),
            fingerprint: 1,
            before: None,
        };
        let (_, r, _) = shared(go(&f, secret.clone(), job));
        let mut u = upload();
        u.svg = "<svg id='2'/>".into();
        let job = Job::Share {
            design: "d".into(),
            settings: s,
            upload: Some(u),
            fingerprint: 2,
            before: Some(r),
        };
        let (_, r, _) = shared(go(&f, secret, job));
        assert_eq!((r.asset.as_str(), r.uploaded), ("a1", 2));
        assert_eq!(
            f.state.lock().unwrap()["assets"]["a1"]["svg"],
            "<svg id='2'/>"
        );
    }

    #[test]
    fn a_page_gone_from_the_server_is_made_again() {
        let f = fake();
        let secret = Some("s".repeat(43));
        let before = Record {
            design: "d".into(),
            asset: "gone".into(),
            settings: Settings::new("Bee"),
            url: Some("https://zigzag.diy/share/gone".into()),
            expires: None,
            uploaded: 1,
            hidden: false,
            by: None,
            file: None,
            answer: None,
            status: None,
        };
        let job = Job::Share {
            design: "d".into(),
            settings: Settings::new("Bee"),
            upload: Some(upload()),
            fingerprint: 1,
            before: Some(before),
        };
        let (_, r, note) = shared(go(&f, secret, job));
        assert_eq!(note, Note::NewPage);
        assert_eq!(r.asset, "a1");
        assert_eq!(f.state.lock().unwrap()["assets"]["a1"]["svg"], "<svg/>");
    }

    #[test]
    fn deleting_takes_it_off_the_server() {
        let f = fake();
        let secret = Some("s".repeat(43));
        let job = Job::Share {
            design: "d".into(),
            settings: Settings::new("Bee"),
            upload: Some(upload()),
            fingerprint: 1,
            before: None,
        };
        let (_, r, _) = shared(go(&f, secret.clone(), job));
        let msgs = go(&f, secret, Job::Delete(r));
        assert!(matches!(msgs.as_slice(), [Msg::Deleted(d)] if d == "d"));
        assert!(f.state.lock().unwrap()["assets"]["a1"].is_null());
    }

    #[test]
    fn a_forgotten_guest_says_so() {
        let f = fake();
        let job = Job::Share {
            design: "d".into(),
            settings: Settings::new("Bee"),
            upload: Some(upload()),
            fingerprint: 1,
            before: None,
        };
        let msgs = go(&f, Some("x".repeat(43)), job);
        assert!(
            matches!(msgs.as_slice(), [Msg::Failed(w)] if w.contains("only") || w.contains("aren't known"))
        );
    }

    #[test]
    fn no_server_says_so() {
        let job = Job::Share {
            design: "d".into(),
            settings: Settings::new("Bee"),
            upload: Some(upload()),
            fingerprint: 1,
            before: None,
        };
        let out = Mutex::new(Vec::new());
        run("http://127.0.0.1:9", Cred::Guest(None), job, &|m| {
            out.lock().unwrap().push(m)
        });
        let msgs = out.into_inner().unwrap();
        assert!(
            matches!(msgs.as_slice(), [Msg::Failed(w)] if w.starts_with("Couldn't reach zigzag.diy"))
        );
    }

    #[test]
    fn the_store_keeps_the_secret_and_every_setting() {
        let dir = std::env::temp_dir().join(format!("zigzag-share-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("shares.json");
        let mut s = Store::at(path.clone());
        s.guest = Some("secret".into());
        let mut settings = Settings::new("Bee");
        settings.access = Access::Link;
        settings.days = 3;
        settings.editable = false;
        settings.license = "CC0-1.0".into();
        settings.proof = true;
        let r = Record {
            design: "d".into(),
            asset: "a".into(),
            settings,
            url: Some("https://zigzag.diy/share/a?s=1".into()),
            expires: Some(5),
            uploaded: u64::MAX - 3,
            hidden: true,
            by: None,
            file: None,
            answer: Some(Answer {
                approved: false,
                message: "Greener leaves".into(),
                at: 7,
                current: false,
            }),
            status: Some(OrderStatus {
                key: "shipped".into(),
                note: "Tracking 123".into(),
                at: 9,
            }),
        };
        s.put(r.clone());
        s.save();
        let back = Store::at(path.clone());
        assert_eq!(back.guest.as_deref(), Some("secret"));
        assert_eq!(back.find("d"), Some(&r));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only this user may read the secret");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_proof_is_shared_by_link_with_nothing_to_download_and_hears_its_answer() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        let f = fake();
        let dir = std::env::temp_dir().join(format!("zigzag-share-proof-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let badge = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/badge.svg");
        let mut studio = Studio::with_file(Some(badge), None);
        studio.share.store = Some(Store::at(dir.join("shares.json")));
        studio.share.base = Some(f.base.clone());
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), studio);
        h.run_steps(2);
        let wait = |h: &mut Harness<'_, Studio>| {
            for _ in 0..200 {
                h.run_steps(1);
                if h.state().share.busy.is_none() && h.state().share.answers.is_none() {
                    h.run_steps(2);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("the server never answered");
        };

        // A proof: nothing to download, so no license, and never Anyone.
        h.state_mut().open_share();
        h.run_steps(2);
        // The settings are under the gear.
        if !h.state().share.more {
            h.get_by_label("More").click();
            h.run_steps(2);
        }
        assert!(h.query_by_label("License: CC BY 4.0").is_some());
        h.get_by_label("Downloads: Editable design and machine files").click();
        h.run_steps(2);
        h.get_by_label("Nothing: a proof to approve").click();
        h.run_steps(2);
        assert!(h.query_by_label("License: CC BY 4.0").is_none());
        assert!(h.query_by_label("Who can see it: Anyone with the link").is_some());
        h.get_by_label("Get Share Link").click();
        h.run_steps(1);
        wait(&mut h);
        assert_eq!(h.state().share.error, None);
        let r = h.state_mut().share.store().shares[0].clone();
        assert!(r.settings.proof);
        assert_eq!(r.settings.access, Access::Link);
        assert_eq!(r.url.as_deref(), Some("https://zigzag.diy/share/a1?s=1"));
        {
            let st = f.state.lock().unwrap();
            let a = &st["assets"]["a1"];
            assert_eq!((a["access"].clone(), a["proof"].clone()), (json!("private"), json!(true)));
        }
        // (Once "Shared, and the link is copied." has been said.)
        assert_eq!(h.state().share.notice.as_deref(), Some("Shared, and the link is copied."));
        h.state_mut().share.notice = None;
        h.run_steps(2);
        assert!(h.query_by_label("Proof · Waiting for your customer").is_some());

        // The customer asks for changes: heard, kept, and said once.
        let at = now_ms();
        f.state.lock().unwrap()["assets"]["a1"]["answers"] =
            json!([{ "answer": "changes", "message": "Greener leaves", "at": at, "current": true }]);
        h.state_mut().share.answers_asked = None;
        h.run_steps(1);
        wait(&mut h);
        assert!(h.query_by_label("Proof · Changes asked for today").is_some());
        assert!(h.query_by_label("“Greener leaves”").is_some());
        assert_eq!(
            h.state().ws.status,
            "Your customer asked for changes to badge: Greener leaves"
        );
        let kept = Store::at(dir.join("shares.json"));
        assert_eq!(kept.shares[0].answer.as_ref().map(|a| a.message.as_str()), Some("Greener leaves"));
        h.state_mut().ws.status.clear();
        h.state_mut().share.answers_asked = None;
        h.run_steps(1);
        wait(&mut h);
        assert_eq!(h.state().ws.status, "", "the same answer isn't news");

        // Approved: no more asking.
        f.state.lock().unwrap()["assets"]["a1"]["answers"] =
            json!([{ "answer": "approved", "message": null, "at": at + 1, "current": true }]);
        h.state_mut().share.answers_asked = None;
        h.run_steps(1);
        wait(&mut h);
        assert_eq!(h.state().ws.status, "Your customer approved badge.");
        assert!(h.query_by_label("Proof · Approved today").is_some());
        let asked = |f: &Fake| f.log.lock().unwrap().iter().filter(|l| l.ends_with("/answers")).count();
        let before = asked(&f);
        h.state_mut().share.answers_asked = None;
        h.run_steps(3);
        assert_eq!(asked(&f), before);

        // A status: none until chosen, then on the page, with a note; None clears it.
        assert!(h.query_by_label("Status: None").is_some());
        h.get_by_label("Status: None").click();
        h.run_steps(2);
        h.get_by_label("Stitching").click();
        h.run_steps(1);
        wait(&mut h);
        assert_eq!(
            f.state.lock().unwrap()["assets"]["a1"]["status"]["status"],
            json!("stitching")
        );
        assert_eq!(h.state_mut().share.store().shares[0].status.as_ref().map(|s| s.key.as_str()), Some("stitching"));
        h.get_by_label("Note: Add a line for your customer").click();
        h.run_steps(2);
        h.state_mut().share.noting = Some("On the machine today".into());
        h.run_steps(1);
        // (Done typing: Enter.)
        h.key_press(egui::Key::Enter);
        h.run_steps(1);
        wait(&mut h);
        assert_eq!(
            f.state.lock().unwrap()["assets"]["a1"]["status"]["note"],
            json!("On the machine today")
        );
        assert!(h.query_by_label("Note: On the machine today").is_some());
        // Kept through another share, and read back with the answers.
        let kept = Store::at(dir.join("shares.json"));
        assert_eq!(kept.shares[0].status.as_ref().map(|s| s.note.as_str()), Some("On the machine today"));
        h.get_by_label("Status: Stitching").click();
        h.run_steps(2);
        h.get_by_label("None").click();
        h.run_steps(1);
        wait(&mut h);
        assert!(f.state.lock().unwrap()["assets"]["a1"]["status"].is_null());
        assert!(h.query_by_label("Status: None").is_some());
        assert!(h.query_by_label("Note: Add a line for your customer").is_none());

        // Back to a share with downloads: no longer a proof.
        h.get_by_label("Downloads: Nothing: a proof to approve").click();
        h.run_steps(2);
        h.get_by_label("Machine files only").click();
        h.run_steps(1);
        wait(&mut h);
        assert_eq!(f.state.lock().unwrap()["assets"]["a1"]["proof"], json!(false));
        assert!(h.state_mut().share.store().shares[0].answer.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_proofs_state() {
        let day = 86_400_000;
        let a = |approved, at, current| Answer { approved, message: String::new(), at, current };
        assert_eq!(proof_state(None, 0), "Proof · Waiting for your customer");
        assert_eq!(proof_state(Some(&a(true, 10 * day, true)), 10 * day + 5), "Proof · Approved today");
        assert_eq!(proof_state(Some(&a(false, 0, true)), 3 * day), "Proof · Changes asked for 3 days ago");
        assert_eq!(
            proof_state(Some(&a(true, 0, false)), day),
            "Proof · Changed since they answered: waiting again"
        );
    }

    #[test]
    fn how_long_a_link_lasts() {
        let day = 86_400_000;
        assert_eq!(time_left(10 * day, 3 * day), "Expires in 7 days");
        assert_eq!(time_left(day + 3_600_000, 0), "Expires in 25 hours");
        assert_eq!(time_left(3_600_000, 0), "Expires in 1 hour");
        assert_eq!(time_left(5, 10), "Expired");
        assert_eq!(time_left(100 * 365 * day, 0), "Never expires");
    }

    #[test]
    fn licenses_match_the_servers() {
        let ids: Vec<&str> = LICENSES.iter().map(|l| l.0).collect();
        assert_eq!(ids[0], "CC-BY-4.0", "the default");
        assert_eq!(ids.len(), 6);
    }

    /// A design whose stitches couldn't be planned isn't shared without
    /// them, and says why; it can still be taken private.
    #[test]
    fn a_design_that_cant_be_planned_isnt_shared_without_its_stitches() {
        let badge = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"));
        let mut s = Studio::with_file(Some(badge), None);
        s.share.base = Some("http://127.0.0.1:9".into());
        s.plan_now();
        s.ed.planner.failed = true;
        let mut settings = Settings::with_defaults("Badge", None);
        settings.access = Access::Link;
        s.apply_share("d1", &settings, None);
        assert!(s.share.busy.is_none(), "nothing sent");
        assert!(s.share.error.as_deref().is_some_and(|e| e.contains("Couldn't update the stitches")), "{:?}", s.share.error);
        settings.access = Access::Private;
        s.apply_share("d1", &settings, None);
        assert!(s.share.busy.is_some() && s.share.error.is_none());
    }

    #[test]
    fn reference_privacy_share_excludes_sources() {
        let mut studio = Studio::with_file(None, None);
        let source = "data:image/png;base64,PRIVATE_IMAGE";
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><image width="50" height="50" href="{source}"/><path d="M0 0H10V10H0Z"/></svg>"#
        );
        studio.ed.doc = zigzag::document::Document::from_svg(&svg, "test", None).unwrap();
        let upload = studio.share_upload().unwrap();
        assert!(!upload.svg.contains(source));
        assert!(!upload.svg.contains("<image"));
        assert!(studio.ed.doc.to_svg().unwrap().contains(source));
    }

    /// Against a real zigzag-server (`wrangler dev`, say):
    /// `ZIGZAG_SERVER=http://localhost:8799 cargo test --features gui -- --ignored live_share`.
    /// A proof from the app against a server (`ZIGZAG_SERVER`, say a
    /// local `wrangler dev`), in two steps with a person between: the
    /// first shares the badge as a proof and writes what it needs to
    /// `ZIGZAG_LIVE_PROOF` (a file), printing the page's address; answer
    /// it there, then the second (same file) reads the answer back as the
    /// app does.
    #[test]
    #[ignore]
    fn live_proof() {
        let base = std::env::var("ZIGZAG_SERVER").expect("ZIGZAG_SERVER");
        let keep = PathBuf::from(std::env::var("ZIGZAG_LIVE_PROOF").expect("ZIGZAG_LIVE_PROOF"));
        if let Ok(t) = std::fs::read_to_string(&keep) {
            let v: Value = serde_json::from_str(&t).unwrap();
            let out = Mutex::new(Vec::new());
            let job = Job::Answers(vec![("live".into(), v["asset"].as_str().unwrap().into())]);
            run(&base, Cred::Guest(v["guest"].as_str().map(String::from)), job, &|m| {
                out.lock().unwrap().push(m)
            });
            let msgs = out.into_inner().unwrap();
            let [Msg::Answers(got)] = msgs.as_slice() else { panic!("no answers") };
            if let Some(st) = std::env::var("ZIGZAG_LIVE_STATUS").ok().filter(|s| !s.is_empty()) {
                let out = Mutex::new(Vec::new());
                let job = Job::Status {
                    design: "live".into(),
                    asset: v["asset"].as_str().unwrap().into(),
                    status: Some((st, "Out to the post office tomorrow".into())),
                };
                run(&base, Cred::Guest(v["guest"].as_str().map(String::from)), job, &|m| {
                    out.lock().unwrap().push(m)
                });
                if let [Msg::Status(_, st)] = out.into_inner().unwrap().as_slice() {
                    println!("STATUS {st:?}");
                }
            }
            println!("ANSWER {:?}", got);
            return;
        }
        let badge = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/badge.svg");
        let mut studio = Studio::with_file(Some(badge), None);
        let mut s = Settings::new("Badge proof");
        s.access = Access::Link;
        s.proof = true;
        let job = Job::Share {
            design: "live".into(),
            settings: s,
            upload: Some(studio.share_upload().unwrap()),
            fingerprint: 1,
            before: None,
        };
        let out = Mutex::new(Vec::new());
        run(&base, Cred::Guest(None), job, &|m| out.lock().unwrap().push(m));
        let (guest, r, _) = shared(out.into_inner().unwrap());
        std::fs::write(&keep, json!({ "guest": guest, "asset": r.asset }).to_string()).unwrap();
        println!("PAGE {}", r.url.unwrap());
    }

    /// Shares the badge from the app, as File › Share… does, and reads its
    /// page's details, design and a machine file back.
    #[test]
    #[ignore]
    fn live_share() {
        let base = std::env::var("ZIGZAG_SERVER").expect("ZIGZAG_SERVER");
        let badge = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/badge.svg");
        let mut studio = Studio::with_file(Some(badge), None);
        let upload = studio.share_upload().unwrap();
        assert!(upload.picture.is_some() && upload.plan.is_some());
        let svg = upload.svg.clone();
        let mut s = Settings::new("Badge");
        let job = Job::Share {
            design: "live".into(),
            settings: s.clone(),
            upload: Some(upload),
            fingerprint: 1,
            before: None,
        };
        let out = Mutex::new(Vec::new());
        run(&base, Cred::Guest(None), job, &|m| {
            out.lock().unwrap().push(m)
        });
        let (guest, r, _) = shared(out.into_inner().unwrap());
        let url = r.url.clone().expect("a public page");
        eprintln!("shared at {url}");
        let api = Api::new(&base);
        let d = api
            .call("GET", &format!("/v1/share/{}", r.asset), None, &[])
            .unwrap();
        assert_eq!(d["name"], "Badge");
        assert_eq!(d["license"]["id"], "CC-BY-4.0");
        assert_eq!(d["editable"], true);
        assert!(d["plan"]["stitches"].as_u64().unwrap() > 100, "{d}");
        assert!(d["urls"]["preview"].is_string());
        let fetch = |u: &str| Command::new("curl").args(["-sf", u]).output().unwrap();
        let design = fetch(d["urls"]["design"].as_str().unwrap());
        assert_eq!(String::from_utf8_lossy(&design.stdout), svg);
        let pes = fetch(d["urls"]["exports"]["pes"].as_str().unwrap());
        let ours = zigzag::formats::write_format_with(
            &studio.ed.design,
            "pes",
            &studio.ed.doc.settings.export_options(),
        )
        .unwrap();
        assert_eq!(
            pes.stdout, ours,
            "the server's PES is byte for byte the app's"
        );

        // A link for a day, no editable design.
        s.access = Access::Link;
        s.days = 1;
        s.editable = false;
        let job = Job::Share {
            design: "live".into(),
            settings: s,
            upload: None,
            fingerprint: 1,
            before: Some(r.clone()),
        };
        let out = Mutex::new(Vec::new());
        run(&base, Cred::Guest(guest.clone()), job, &|m| {
            out.lock().unwrap().push(m)
        });
        let (_, r2, _) = shared(out.into_inner().unwrap());
        let link = r2.url.clone().unwrap();
        assert!(link.contains("&s="), "{link}");
        let public = api.call("GET", &format!("/v1/share/{}", r.asset), None, &[]);
        assert_eq!(public.unwrap_err().status, 404, "not public any more");
        let q = &link[link.find('?').unwrap()..];
        let d = api
            .call("GET", &format!("/v1/share/{}{q}", r.asset), None, &[])
            .unwrap();
        assert_eq!(
            (d["editable"].clone(), d["urls"]["design"].clone()),
            (json!(false), Value::Null)
        );

        let out = Mutex::new(Vec::new());
        run(&base, Cred::Guest(guest), Job::Delete(r2), &|m| {
            out.lock().unwrap().push(m)
        });
        assert!(matches!(
            out.into_inner().unwrap().as_slice(),
            [Msg::Deleted(_)]
        ));
    }

    /// The panel, clicked through as someone would: Share, then a link
    /// instead, then the license, against the pretend server.
    #[test]
    fn the_panel_shares_and_changes_settings_as_theyre_chosen() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        let f = fake();
        let dir = std::env::temp_dir().join(format!("zigzag-share-panel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let badge = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/badge.svg");
        let mut studio = Studio::with_file(Some(badge), None);
        studio.share.store = Some(Store::at(dir.join("shares.json")));
        studio.share.base = Some(f.base.clone());
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), studio);
        h.run_steps(2);
        let wait = |h: &mut Harness<'_, Studio>| {
            for _ in 0..200 {
                h.run_steps(1);
                if h.state().share.busy.is_none() {
                    h.run_steps(2);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("the server never answered");
        };

        // Opening it shares nothing: a choice made now waits for Share.
        h.state_mut().open_share();
        h.run_steps(2);
        // The settings are under the gear.
        if !h.state().share.more {
            h.get_by_label("More").click();
            h.run_steps(2);
        }
        h.get_by_label("Downloads: Editable design and machine files")
            .click();
        h.run_steps(2);
        h.get_by_label("Machine files only").click();
        h.run_steps(2);
        assert!(h.state().share.busy.is_none());
        assert!(
            f.log.lock().unwrap().is_empty(),
            "nothing sent before Share"
        );
        assert!(h.query_by_label("Copy").is_none());

        // Share: anyone (the default), and that choice.
        h.get_by_label("Get Share Link").click();
        h.run_steps(1);
        wait(&mut h);
        assert_eq!(h.state().share.error, None);
        let r = h.state_mut().share.store().shares[0].clone();
        assert_eq!(r.settings.access, Access::Public);
        assert_eq!(r.url.as_deref(), Some("https://zigzag.diy/share/a1"));
        assert!(h.query_by_label("Who can see it: Anyone").is_some());
        assert!(h.query_by_label("Copy").is_some());
        {
            let st = f.state.lock().unwrap();
            let a = &st["assets"]["a1"];
            assert_eq!(
                (
                    a["access"].clone(),
                    a["plan"].clone(),
                    a["license"].clone(),
                    a["editable"].clone()
                ),
                (
                    json!("public"),
                    json!(true),
                    json!("CC-BY-4.0"),
                    json!(false)
                )
            );
        }

        // A link instead: forever, unless a time is chosen.
        h.get_by_label("Who can see it: Anyone").click();
        h.run_steps(2);
        h.get_by_label("Anyone with the link").click();
        h.run_steps(1);
        wait(&mut h);
        let r = h.state_mut().share.store().shares[0].clone();
        assert_eq!(
            (r.settings.access, r.settings.days),
            (Access::Link, FOREVER)
        );
        assert!(r.expires.unwrap() > now_ms() + 99 * 365 * 86_400_000);
        assert!(r.url.unwrap().contains("?s=1"));
        assert!(
            h.query_by_label("Who can see it: Anyone with the link")
                .is_some()
        );
        // A month: a new link, from the second dropdown on the same line.
        h.get_by_label("Link works: forever").click();
        h.run_steps(2);
        h.get_by_label("1 month").click();
        h.run_steps(1);
        wait(&mut h);
        let r = h.state_mut().share.store().shares[0].clone();
        assert_eq!(r.settings.days, 30);
        assert!(r.url.unwrap().contains("?s=2"));
        assert!(h.query_by_label("Link works: for 1 month").is_some());

        // The license.
        h.get_by_label("License: CC BY 4.0").click();
        h.run_steps(2);
        h.get_by_label("CC0 (public domain)").click();
        h.run_steps(1);
        wait(&mut h);
        assert_eq!(
            f.state.lock().unwrap()["assets"]["a1"]["license"],
            "CC0-1.0"
        );

        // The name, with the pencil.
        h.get_by_label("Name: badge").click();
        h.run_steps(2);
        // (The field has the focus: type into it.)
        h.event(egui::Event::Text("2".into()));
        h.run_steps(1);
        h.key_press(egui::Key::Enter);
        h.run_steps(1);
        wait(&mut h);
        assert_eq!(f.state.lock().unwrap()["assets"]["a1"]["name"], "badge2");
        assert_eq!(
            f.log
                .lock()
                .unwrap()
                .iter()
                .filter(|l| l.starts_with("PUT /v1/assets/a1"))
                .count(),
            3,
            "uploaded once"
        );

        // A change that doesn't reach the server isn't left looking made:
        // the panel shows how it's shared, and the choice can be made again.
        let base = h.state_mut().share.base.replace("http://127.0.0.1:9".into());
        h.get_by_label("License: CC0 (public domain)").click();
        h.run_steps(2);
        h.get_by_label("CC BY 4.0").click();
        h.run_steps(1);
        wait(&mut h);
        assert!(h.state().share.error.is_some());
        assert_eq!(
            h.state().share.settings.as_ref().unwrap().license,
            "CC0-1.0"
        );
        assert!(h.query_by_label("License: CC0 (public domain)").is_some());
        h.state_mut().share.base = base;

        // Escape ends a rename, and leaves the panel up.
        h.get_by_label("Name: badge2").click();
        h.run_steps(2);
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(h.state().share.renaming.is_none());
        assert!(h.state().share.open.is_some());

        // A copy of its file (Save As) keeps its id but is another design:
        // not shared yet, with a page of its own to come. And the panel,
        // which was the original's, goes when the copy is in front.
        let shared = h.state_mut().share_id();
        let original = h.state().ed.doc.path.clone();
        assert_eq!(
            h.state_mut().share.store().shares[0].file,
            original.as_ref().map(|p| p.display().to_string())
        );
        h.state_mut().ed.doc.path = Some(dir.join("copy.svg"));
        let copy = h.state_mut().share_id();
        assert_ne!(copy, shared);
        assert!(h.state_mut().share.store().find(&copy).is_none());
        h.run_steps(2);
        assert!(h.state().share.open.is_none());
        // The original is still its own.
        h.state_mut().ed.doc.path = original;
        assert_eq!(h.state_mut().share_id(), shared);
        // A file that was moved (the one remembered is gone) is the same
        // design, and is remembered where it is now.
        h.state_mut().share.store().shares[0].file =
            Some(dir.join("gone.svg").display().to_string());
        h.state_mut().ed.doc.path = Some(dir.join("moved.svg"));
        assert_eq!(h.state_mut().share_id(), shared);
        assert_eq!(
            h.state_mut().share.store().shares[0].file,
            Some(dir.join("moved.svg").display().to_string())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Settings › Account, clicked through: an address, the code, signed
    /// in; what this computer shared goes with it, and shares from then
    /// on are the account's. Signed out, those can't be changed here.
    #[test]
    fn signing_in_brings_this_computers_shares_and_signing_out_locks_them() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable};
        let f = fake();
        let dir = std::env::temp_dir().join(format!("zigzag-account-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let badge = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/badge.svg");
        let mut studio = Studio::with_file(Some(badge), None);
        studio.share.store = Some(Store::at(dir.join("shares.json")));
        studio.share.base = Some(f.base.clone());
        studio.account.file = Some(crate::account::AccountFile::at(dir.join("account.json")));
        studio.account.base = Some(f.base.clone());
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), studio);
        h.run_steps(2);
        let settle = |h: &mut Harness<'_, Studio>| {
            for _ in 0..200 {
                h.run_steps(1);
                if h.state().share.busy.is_none() && h.state().account.busy.is_none() {
                    h.run_steps(2);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("the server never answered");
        };

        // Shared first, as this computer's guest.
        h.state_mut().open_share();
        h.run_steps(2);
        h.get_by_label("Get Share Link").click();
        settle(&mut h);
        assert_eq!(h.state_mut().share.store().shares[0].by, None);
        h.state_mut().share.open = None;

        // Settings › Account: the address, then the code.
        h.state_mut()
            .open_settings(crate::settings::Section::Account);
        h.run_steps(2);
        h.state_mut().account.email = "kelly@example.com".into();
        h.run_steps(1);
        h.get_by_label("Sign In").click();
        settle(&mut h);
        assert!(
            matches!(&h.state().account.step, crate::account::Step::Code(e) if e == "kelly@example.com")
        );
        // Another code: not straight away (the server's wait), then once
        // the minute is up.
        assert!(h.get_by_label("Send Again").accesskit_node().is_disabled());
        h.state_mut().account.sent_at =
            Some(std::time::Instant::now() - crate::account::RESEND_WAIT);
        h.run_steps(2);
        h.get_by_label("Send Again").click();
        settle(&mut h);
        assert_eq!(h.state().account.error, None);
        assert!(h.state().account.notice.as_deref().unwrap().contains("new code"));
        assert!(
            matches!(&h.state().account.step, crate::account::Step::Code(e) if e == "kelly@example.com")
        );
        h.state_mut().account.code = "123 456".into();
        h.run_steps(1);
        h.get_by_label("Continue").click();
        settle(&mut h);
        assert_eq!(h.state().account.error, None);
        let a = h.state_mut().account.signed_in().unwrap();
        assert_eq!(
            (a.email.as_str(), a.device.as_str()),
            ("kelly@example.com", "device-token")
        );
        assert_eq!(
            f.state.lock().unwrap()["claimed"],
            true,
            "the guest's secret went along"
        );
        let store = h.state_mut().share.store();
        assert_eq!(store.guest, None, "the guest is gone");
        assert_eq!(store.shares[0].by.as_deref(), Some("kelly@example.com"));
        assert!(h.query_by_label("Sign Out").is_some());
        // Kept: a new launch is signed in too.
        let back = crate::account::AccountFile::at(dir.join("account.json"));
        assert_eq!(back.account, Some(a));
        h.state_mut().settings_ui.open = false;

        // Signed in, a change goes as the account.
        h.state_mut().open_share();
        h.run_steps(2);
        // The settings are under the gear.
        if !h.state().share.more {
            h.get_by_label("More").click();
            h.run_steps(2);
        }
        h.get_by_label("License: CC BY 4.0").click();
        h.run_steps(2);
        h.get_by_label("CC0 (public domain)").click();
        settle(&mut h);
        assert_eq!(h.state().share.error, None);
        assert_eq!(
            f.state.lock().unwrap()["assets"]["a1"]["license"],
            "CC0-1.0"
        );
        h.state_mut().share.open = None;

        // Signed out: the share is the account's, so it can't be changed here.
        h.state_mut()
            .open_settings(crate::settings::Section::Account);
        h.run_steps(2);
        h.get_by_label("Sign Out").click();
        settle(&mut h);
        assert!(h.state_mut().account.signed_in().is_none());
        assert_eq!(f.state.lock().unwrap()["signed_out"], true);
        assert!(!dir.join("account.json").exists());
        h.state_mut().settings_ui.open = false;
        h.state_mut().open_share();
        h.run_steps(2);
        assert_eq!(h.state().share.locked.as_deref(), Some("kelly@example.com"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A Studio signed in to the pretend server, its files in `dir`.
    fn signed_in_studio(f: &Fake, dir: &std::path::Path) -> Studio {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("account.json"),
            json!({ "email": "kelly@example.com", "device": "device-token" }).to_string(),
        )
        .unwrap();
        let mut studio = Studio::with_file(None, None);
        studio.share.store = Some(Store::at(dir.join("shares.json")));
        studio.share.base = Some(f.base.clone());
        studio.account.file = Some(crate::account::AccountFile::at(dir.join("account.json")));
        studio.account.base = Some(f.base.clone());
        studio.sync.file = Some(crate::sync::SyncFile::at(dir.join("sync.json")));
        studio.sync.base = Some(f.base.clone());
        studio
    }

    fn settle(h: &mut egui_kittest::Harness<'_, Studio>) {
        // (Windows takes seconds to say a server that's gone isn't there.)
        for _ in 0..3000 {
            h.run_steps(1);
            let s = h.state();
            if s.account.busy.is_none() && s.sync.busy.is_none() {
                h.run_steps(2);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the server never answered");
    }

    /// Signed in, Settings › Account shows the screen name made for you,
    /// and Change opens it to type a new one: a taken one says so, a free
    /// one is taken.
    #[test]
    fn screen_names_are_checked_and_saved() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        let f = fake();
        let dir = std::env::temp_dir().join(format!("zigzag-names-{}", std::process::id()));
        let mut studio = signed_in_studio(&f, &dir);
        studio.open_settings(crate::settings::Section::Account);
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), studio);
        settle(&mut h);
        assert!(
            h.query_by_label("dreamy-applique-575").is_some(),
            "shown, not in a field"
        );
        assert!(!h.state().account.editing);

        // Change: a field; a taken name says so and nothing is saved.
        h.get_by_label("Change").click();
        h.run_steps(2);
        assert!(h.state().account.editing);
        h.state_mut().account.screen_name = "taken-name".into();
        h.run_steps(1);
        h.get_by_label("Save").click();
        settle(&mut h);
        assert_eq!(h.state().account.error.as_deref(), Some("Taken"));
        assert!(h.state().account.editing);
        assert!(f.state.lock().unwrap()["screen_name"].is_null());

        // A free one: taken, and shown again as text.
        h.state_mut().account.screen_name = "kelly-stitches".into();
        h.run_steps(1);
        h.get_by_label("Save").click();
        settle(&mut h);
        assert_eq!(f.state.lock().unwrap()["screen_name"], "kelly-stitches");
        assert!(!h.state().account.editing);
        assert!(h.query_by_label("kelly-stitches").is_some());

        // Cancel puts it back.
        h.get_by_label("Change").click();
        h.run_steps(2);
        h.state_mut().account.screen_name = "something-else".into();
        h.get_by_label("Cancel").click();
        h.run_steps(2);
        assert!(!h.state().account.editing);
        assert_eq!(h.state().account.screen_name, "kelly-stitches");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Signed in: what's newer on the account comes here; a change here
    /// goes up with its time; something older there doesn't overwrite it.
    #[test]
    fn settings_follow_the_account_newest_wins() {
        use egui_kittest::Harness;
        let f = fake();
        let dir = std::env::temp_dir().join(format!("zigzag-sync-{}", std::process::id()));
        {
            let mut st = f.state.lock().unwrap();
            st["settings_doc"] = json!({
                "threads.chart": { "v": "janome", "t": 1000 },
                "palettes": { "v": { "palettes": [{ "name": "Spring", "colors": ["#ff0000", "#00ff00"] }] }, "t": 1000 },
                "lettering.font": { "v": "Old Font", "t": 1000 },
            });
        }
        let mut studio = signed_in_studio(&f, &dir);
        // Changed here after the account's copy (time 1000): ours stays.
        studio.prefs.last_font = Some("Newer Font".into());
        {
            let sf = studio.sync.file();
            sf.times.insert("lettering.font".into(), 5000);
        }
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200.0, 800.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), studio);
        settle(&mut h);
        assert!(h.state().sync.pulled);
        assert_eq!(h.state().prefs.thread_chart, crate::threads::Brand::Janome);
        assert_eq!(h.state().brand, crate::threads::Brand::Janome);
        assert_eq!(h.state().palettes.mine.len(), 1);
        assert_eq!(h.state().palettes.mine[0].name, "Spring");
        assert_eq!(
            h.state().prefs.last_font.as_deref(),
            Some("Newer Font"),
            "older there, kept here"
        );

        // The first look sends up what's only here, or newer here.
        h.state_mut().sync.last_look = None;
        settle(&mut h);
        {
            let st = f.state.lock().unwrap();
            assert_eq!(st["settings_doc"]["lettering.font"]["v"], "Newer Font");
            assert!(
                st["settings_doc"]["machines"].is_object(),
                "machines went up"
            );
            assert_eq!(
                st["settings_doc"]["palettes"]["t"], 1000,
                "unchanged here: not sent back"
            );
        }

        // A change here goes up with its time.
        h.state_mut()
            .set_thread_chart(crate::threads::Brand::Brother);
        h.state_mut().sync.last_look = None;
        settle(&mut h);
        {
            let st = f.state.lock().unwrap();
            assert_eq!(st["settings_doc"]["threads.chart"]["v"], "brother");
            assert!(st["settings_doc"]["threads.chart"]["t"].as_u64().unwrap() > 1000);
        }
        // Kept: what was seen and when, for the next launch.
        let back = crate::sync::SyncFile::at(dir.join("sync.json"));
        assert!(back.times["threads.chart"] > 1000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A change that didn't get to the server (offline) is still a change:
    /// tried again after a wait, and after a restart.
    #[test]
    fn a_setting_that_didnt_go_up_goes_up_later() {
        use egui_kittest::Harness;
        let f = fake();
        let dir = std::env::temp_dir().join(format!("zigzag-sync-later-{}", std::process::id()));
        let studio = signed_in_studio(&f, &dir);
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200.0, 800.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), studio);
        settle(&mut h);
        h.state_mut().sync.last_look = None;
        settle(&mut h);
        assert!(h.state().sync.retry_at.is_none());

        // No server: the change stays here, and the next try waits.
        h.state_mut().sync.base = Some("http://127.0.0.1:9".into());
        h.state_mut()
            .set_thread_chart(crate::threads::Brand::Janome);
        h.state_mut().sync.last_look = None;
        settle(&mut h);
        assert!(h.state().sync.retry_at.is_some(), "waits before trying again");
        assert_ne!(
            f.state.lock().unwrap()["settings_doc"]["threads.chart"]["v"],
            "janome"
        );

        // Quit and launched again, the server back: it goes up.
        h.state_mut().sync.file = Some(crate::sync::SyncFile::at(dir.join("sync.json")));
        h.state_mut().sync.base = Some(f.base.clone());
        h.state_mut().sync.retry_at = None;
        h.state_mut().sync.last_look = None;
        settle(&mut h);
        assert_eq!(
            f.state.lock().unwrap()["settings_doc"]["threads.chart"]["v"],
            "janome"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A pull that fails is asked for again (and pushing isn't held up
    /// for the rest of the session).
    #[test]
    fn a_pull_that_fails_is_tried_again() {
        use egui_kittest::Harness;
        let f = fake();
        let dir = std::env::temp_dir().join(format!("zigzag-sync-pull-{}", std::process::id()));
        let mut studio = signed_in_studio(&f, &dir);
        studio.sync.base = Some("http://127.0.0.1:9".into());
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200.0, 800.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), studio);
        settle(&mut h);
        assert!(!h.state().sync.pulled);
        assert!(h.state().sync.want_pull && h.state().sync.retry_at.is_some());
        h.state_mut().sync.base = Some(f.base.clone());
        h.state_mut().sync.retry_at = None;
        settle(&mut h);
        assert!(h.state().sync.pulled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The first time a computer syncs, its own palettes stay beside the
    /// account's (and go up); after that, an edit here that a pull hasn't
    /// seen yet isn't overwritten by something older on the account.
    #[test]
    fn a_pull_keeps_whats_only_here() {
        use egui_kittest::Harness;
        let f = fake();
        let dir = std::env::temp_dir().join(format!("zigzag-sync-keep-{}", std::process::id()));
        f.state.lock().unwrap()["settings_doc"] = json!({
            "palettes": { "v": { "palettes": [{ "name": "Spring", "colors": ["#ff0000"] }] }, "t": 1000 },
            "lettering.font": { "v": "Old Font", "t": 1000 },
        });
        let mut studio = signed_in_studio(&f, &dir);
        studio.palettes.mine.push(crate::palettes::UserPalette {
            name: "Mine".into(),
            colors: vec![[0, 0, 255]],
        });
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200.0, 800.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), studio);
        settle(&mut h);
        let names = |s: &Studio| -> Vec<String> {
            s.palettes.mine.iter().map(|p| p.name.clone()).collect()
        };
        assert_eq!(names(h.state()), ["Spring", "Mine"]);
        h.state_mut().sync.last_look = None;
        settle(&mut h);
        assert_eq!(
            f.state.lock().unwrap()["settings_doc"]["palettes"]["v"]["palettes"]
                .as_array()
                .map(Vec::len),
            Some(2),
            "both went up"
        );

        // Changed here, then a pull of something newer than the last sync
        // but made before this edit: ours stays, and goes up.
        assert_eq!(h.state().prefs.last_font.as_deref(), Some("Old Font"));
        h.state_mut().prefs.last_font = Some("Mine Font".into());
        f.state.lock().unwrap()["settings_doc"]["lettering.font"] =
            json!({ "v": "Other Font", "t": 2000 });
        h.state_mut().sync.want_pull = true;
        settle(&mut h);
        assert_eq!(h.state().prefs.last_font.as_deref(), Some("Mine Font"));
        h.state_mut().sync.last_look = None;
        settle(&mut h);
        assert_eq!(
            f.state.lock().unwrap()["settings_doc"]["lettering.font"]["v"],
            "Mine Font"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn poll_share_isolates_designs_and_preserves_fresher_proof_answers() {
        let dir = std::env::temp_dir().join(format!("zigzag-share-iso-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut studio = Studio::with_file(None, None);
        let mut store = Store::at(dir.join("shares.json"));
        let mut s = Settings::new("Design A");
        s.access = Access::Link;
        s.proof = true;
        let fresher_answer = Answer {
            approved: true,
            message: "Looks great".into(),
            at: 500,
            current: true,
        };
        let fresher_status = OrderStatus {
            key: "approved".into(),
            note: "Ready".into(),
            at: 500,
        };
        store.put(Record {
            design: "design-a".into(),
            asset: "asset-1".into(),
            settings: s.clone(),
            url: Some("https://zigzag.diy/share/asset-1".into()),
            expires: None,
            uploaded: 10,
            hidden: false,
            by: None,
            file: None,
            answer: Some(fresher_answer.clone()),
            status: Some(fresher_status.clone()),
        });
        studio.share.store = Some(store);
        // Simulate panel now open on Design B while Design A's share job completes with stale answer/status.
        studio.share.open = Some("design-b".into());
        studio.share.busy_design = Some("design-a".into());
        studio.share.settings = Some(Settings::new("Design B"));
        let (tx, rx) = mpsc::channel();
        studio.share.busy = Some(rx);
        tx.send(Msg::Shared(
            Record {
                design: "design-a".into(),
                asset: "asset-1".into(),
                settings: s,
                url: Some("https://zigzag.diy/share/asset-1".into()),
                expires: None,
                uploaded: 10,
                hidden: false,
                by: None,
                file: None,
                answer: None,
                status: None,
            },
            Note::None,
        ))
        .unwrap();
        drop(tx);
        studio.take_share_news();
        assert_eq!(studio.share.notice, None, "Design B panel must not get Design A's notice");
        assert_eq!(studio.share.settings.as_ref().unwrap().name, "Design B");
        let saved = studio.share.store().find("design-a").unwrap().clone();
        assert_eq!(saved.answer, Some(fresher_answer), "fresher store answer preserved");
        assert_eq!(saved.status, Some(fresher_status), "fresher store status preserved");
        // reset_answers clears cached poll state cleanly on account switch.
        studio.share.answers_asked = Some(std::time::Instant::now());
        studio.share.reset_answers();
        assert!(studio.share.answers_asked.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
