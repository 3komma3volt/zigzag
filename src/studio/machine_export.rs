//! File › Export, for your machine: its first row is the document's
//! machine with the file it reads ("JEF (Janome Memory Craft 550E)…",
//! ⌘E), so nobody has to know which format a machine takes. And Export's
//! save panel opens in the folder the last export went to: a USB stick
//! chosen once is where the next file goes, with a Return.
//!
//! (The Share and Export panel's list puts the machine first the same
//! way: see `chrome::export_list`.)

use std::path::{Path, PathBuf};

use crate::app::Studio;
use zigzag::tr;

impl Studio {
    /// The file the document's machine reads (or, for a document set up
    /// for none, the machine new documents start on): None with no machine,
    /// or one whose file isn't known, or the Skitch's raw stream (Send's).
    pub(crate) fn machine_format(&self) -> Option<&'static str> {
        let id = self
            .ed
            .doc
            .settings
            .machine
            .as_deref()
            .or(self.ws.machines.current.as_deref())?;
        self.ws.machines.find(id)?.format.filter(|f| *f != "pen")
    }

    /// Export's first row: the machine's file and the machine
    /// ("JEF (Janome Memory Craft 550E)…"); None when there's no such row.
    pub(crate) fn machine_export_label(&self) -> Option<String> {
        let ext = self.machine_format()?;
        let id = self
            .ed
            .doc
            .settings
            .machine
            .as_deref()
            .or(self.ws.machines.current.as_deref())?;
        let name = self.ws.machines.find(id)?.name.clone();
        Some(tr!("{format} ({machine})…", format = ext.to_uppercase(), machine = name))
    }

    /// Where Export's save panel opens: the folder the last export went
    /// to, while it's there (a stick plugged in); else the design's.
    pub(crate) fn export_dir(&self) -> Option<PathBuf> {
        self.prefs
            .export_folder
            .clone()
            .filter(|d| d.is_dir())
            .or_else(|| self.doc_dir())
    }

    /// An export was saved at `path`: its folder is where the next opens.
    pub(crate) fn remember_export_folder(&mut self, path: &Path) {
        let Some(dir) = path.parent().filter(|d| d.is_absolute()) else {
            return;
        };
        if self.prefs.export_folder.as_deref() != Some(dir) {
            self.prefs.export_folder = Some(dir.to_path_buf());
            self.prefs.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Action;
    use crate::file_dialog::Then;
    use serde_json::json;

    fn studio() -> Studio {
        let mut s = Studio::with_file(None, None);
        s.ed.doc.name = "Rose".into();
        let r = s.run_tool(
            "add_svg",
            &json!({ "svg": "<svg xmlns='http://www.w3.org/2000/svg'><rect x='-150' y='-100' width='300' height='200' fill='#c81e3c'/></svg>" }),
        );
        assert!(!r.is_error, "{r:?}");
        s.choose_machine(Some("janome-550e"));
        s
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zigzag-machine-first-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The row names the machine and its file, follows the machine, and
    /// isn't there without one whose file is known.
    #[test]
    fn the_row_is_the_machine_and_its_file() {
        let mut s = studio();
        assert_eq!(s.machine_format(), Some("jef"));
        assert_eq!(s.machine_export_label().as_deref(), Some("JEF (Janome Memory Craft 550E)…"));
        assert!(s.action_enabled(Action::ExportForMachine));
        s.choose_machine(Some("melco-summit"));
        assert!(s.machine_export_label().unwrap().starts_with("EXP ("));
        s.choose_machine(Some("viking-jade-35"));
        s.ws.machines.current = None;
        assert_eq!(s.machine_export_label(), None);
        assert!(!s.action_enabled(Action::ExportForMachine));
        // (⌘E is the row's, in the list every shortcut is found in.)
        assert!(crate::commands::all_actions().iter().any(|(a, _, sc)| {
            *a == Action::ExportForMachine && sc.is_some_and(|sc| sc.cmd && sc.key == eframe::egui::Key::E)
        }));
    }

    /// An export's folder is where the next one's panel opens, while it's
    /// there; a stick that's been pulled out falls back to the design's.
    #[test]
    fn the_panel_opens_where_the_last_export_went() {
        let mut s = studio();
        s.prefs.export_folder = None;
        assert_eq!(s.export_dir(), s.doc_dir());
        let stick = scratch("stick").join("NO NAME");
        std::fs::create_dir_all(&stick).unwrap();
        s.file_chosen(Then::Export("jef"), Some(stick.join("Rose.jef")), None);
        assert!(stick.join("Rose.jef").is_file(), "{}", s.ws.status);
        assert_eq!(s.prefs.export_folder.as_deref(), Some(stick.as_path()));
        assert_eq!(s.export_dir().as_deref(), Some(stick.as_path()));
        std::fs::remove_dir_all(&stick).unwrap();
        assert_eq!(s.export_dir(), s.doc_dir());
        let _ = std::fs::remove_dir_all(stick.parent().unwrap());
    }

    /// The window's own File menu (Windows, Linux) shows the row first in
    /// Export, with a line under it.
    #[test]
    fn the_drawn_menu_has_the_row() {
        use eframe::egui::Vec2;
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        let mut h = Harness::builder()
            .with_size(Vec2::new(900.0, 700.0))
            .build_ui_state(|ui, s: &mut Studio| s.menu_bar(ui), studio());
        h.get_by_label("File").click();
        h.run_steps(4);
        h.get_by_label("Export").click();
        h.run_steps(4);
        use egui_kittest::kittest::NodeT;
        let labels: Vec<String> = h
            .query_all_by_role(eframe::egui::accesskit::Role::Button)
            .filter_map(|n| n.accesskit_node().label())
            .filter(|l| l.contains("JEF"))
            .collect();
        assert_eq!(labels.first().map(String::as_str), Some("JEF (Janome Memory Craft 550E)… Ctrl+E"), "{labels:?}");
    }
}
