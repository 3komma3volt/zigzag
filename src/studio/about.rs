//! About ZigZag: which version this is and where it lives.
//! (ZigZag's own window rather than the system's About panel, whose text
//! can't carry links.)

use crate::app::Studio;
use eframe::egui;
use zigzag::{i18n::tr, tr};

/// ZigZag's home: the source, the releases and the issues.
pub const GITHUB_URL: &str = "https://github.com/simpsoka/zigzag";
/// One of ZigZag's own releases: built with `ZIGZAG_OFFICIAL_BUILD` set, as
/// publish-release.sh and the release workflows do. Only these talk to
/// zigzag.diy and look for updates among ZigZag's releases. A copy built
/// from source, a fork's included, leaves both alone (see the README's
/// "Forks and the ZigZag name").
pub const OFFICIAL: bool = match option_env!("ZIGZAG_OFFICIAL_BUILD") {
    Some(v) => !v.is_empty(),
    None => false,
};
/// Whether this copy talks to zigzag.diy and looks for updates: one of
/// ZigZag's own releases, but never its tests, which would otherwise call
/// the live server from every developer's machine (a hundred requests a
/// run). A test that wants a server names one with `ZIGZAG_SERVER`.
pub const ONLINE: bool = OFFICIAL && !cfg!(test);
/// Help › Getting Started: the beginner's guide.
pub const GETTING_STARTED_URL: &str = "https://zigzag.diy/guides/getting-started/";
/// Help › Tools Glossary: every tool and stitch type, and how to use them.
pub const TOOLS_GLOSSARY_URL: &str = "https://zigzag.diy/guides/tools/";

impl Studio {
    /// The About window.
    pub(crate) fn about_window(&mut self, ctx: &egui::Context) {
        if !self.about {
            return;
        }
        use crate::dialog;
        let mut close = false;
        dialog::show(
            ctx,
            egui::Id::unique("about"),
            dialog::Place::Center,
            |ui| {
                dialog::heading(ui, "ZigZag");
                dialog::body(
                    ui,
                    &tr!(
                        "Version {version} · SVG to machine embroidery",
                        version = env!("CARGO_PKG_VERSION")
                    ),
                );
                ui.add_space(crate::theme::space::S);
                if ui
                    .link(egui::RichText::new("github.com/simpsoka/zigzag").size(13.0))
                    .on_hover_text(GITHUB_URL)
                    .clicked()
                {
                    crate::sew::open_url(GITHUB_URL);
                }
                dialog::buttons(ui, |ui| {
                    close = dialog::primary(ui, tr("OK"), true).clicked()
                        || ui.input(|i| {
                            i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape)
                        });
                });
            },
        );
        if close {
            self.about = false;
        }
    }
}
