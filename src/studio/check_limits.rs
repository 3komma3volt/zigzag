//! Settings › Checks: where Issues draws the line. The person's limits
//! (how narrow a satin, how small a fill, how long a jump left uncut) for
//! every design, beside the machine's, which come from Settings › Machines.
//! None of them changes a stitch. They're kept in a stitch limits file of
//! their own (see `zigzag::limits`), which can be read from or written to
//! another, so a shop's limits can be handed to whoever digitizes for it.

use crate::app::Studio;
use crate::settings::{group, note, row, value};
use eframe::egui;
use zigzag::limits::{self, Limits};
use zigzag::{i18n::tr, tr};

impl Studio {
    /// The limits the checks go by: the person's, with the machine's
    /// longest stitch (its file format's). Every document is checked by
    /// them; one at the back is checked again when it's next in front.
    pub(crate) fn limits_now(&self) -> Limits {
        self.limits_for(&self.ed.doc)
    }

    /// [`Studio::limits_now`] for `doc`, which needn't be the one in
    /// front (a tab coming back at launch, before it's put there).
    pub(crate) fn limits_for(&self, doc: &zigzag::document::Document) -> Limits {
        let longest = doc
            .settings
            .machine
            .as_deref()
            .and_then(|id| self.ws.machines.find(id))
            .and_then(|p| p.format)
            .and_then(zigzag::formats::longest_stitch_mm);
        Limits { longest_stitch: longest.unwrap_or(limits::LONGEST_STITCH_MM), ..self.prefs.limits }
    }

    /// The longest stitch the document's machine sews, mm, where its
    /// format has a limit ZigZag knows.
    pub(crate) fn machine_longest_stitch(&self) -> Option<f64> {
        self.machine()
            .and_then(|p| p.format)
            .and_then(zigzag::formats::longest_stitch_mm)
    }

    /// Check by the limits as they are now (each frame: it's a comparison
    /// unless something changed them, the person or the machine).
    /// Limits changed in Settings › Checks are kept and the open designs
    /// checked against them once they've settled: not at each step of a
    /// drag or each letter typed, which would write the settings and plan
    /// the design again every frame. (Each frame.)
    pub(crate) fn settle_limits(&mut self, ctx: &egui::Context) {
        if !self.dock_ui.limits_unsettled {
            return;
        }
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.memory(|m| m.focused().is_some());
        if busy && self.settings_ui.open {
            return;
        }
        self.dock_ui.limits_unsettled = false;
        self.prefs.save();
    }

    pub(crate) fn apply_limits(&mut self) {
        // (Not what's still being dragged or typed.)
        if self.dock_ui.limits_unsettled {
            return;
        }
        if self.ed.set_limits(self.limits_now()) {
            let front = self.tabs.active;
            for (i, t) in self.tabs.list.iter_mut().enumerate() {
                if i != front {
                    t.dirty = true;
                }
            }
        }
    }

    pub(crate) fn settings_checks(&mut self, ui: &mut egui::Ui) {
        let mut prefs_limits = self.prefs.limits;
        let mut import = false;
        let mut export = false;
        // What these are for, before any of them.
        ui.add(
            egui::Label::new(
                egui::RichText::new(tr("Where Issues draws the line, for every design: what's past a limit is listed in Issues, and Fix Issues fixes it. Limits never change a stitch. Set them to what sews cleanly on your machine, fabric and thread."))
                    .color(crate::theme::pal_ui(ui).secondary),
            )
            .wrap(),
        );
        let first = std::cell::Cell::new(false);
        let heading = |ui: &mut egui::Ui, title: &str| {
            group(ui, title, first.replace(false));
        };
        for (title, fields) in limits::GROUPS {
            heading(ui, tr(title));
            for f in fields {
                let mut v = (f.get)(&prefs_limits);
                row(ui, tr(f.label), |ui, lid| {
                    let field = match f.unit {
                        // (A length, in the person's units.)
                        None => crate::units::drag_mm(&mut v, f.range.clone(), 0.05),
                        Some(unit) => egui::DragValue::new(&mut v)
                            .range(f.range.clone())
                            .speed(0.5)
                            .fixed_decimals(0)
                            .suffix(format!(" {unit}")),
                    };
                    let r = crate::theme::number(ui, field)
                        .labelled_by(lid)
                        .on_hover_text(tr(f.help));
                    if v != (f.get)(&Limits::default()) {
                        // (What it usually is, beside one that's been changed.)
                        let usual = (f.get)(&Limits::default());
                        let said = match f.unit {
                            None => format!("{} {}", crate::units::field_text(usual), crate::units::current().suffix()),
                            Some(unit) => format!("{usual:.0} {unit}"),
                        };
                        crate::theme::caption(ui, &tr!("usually {value}", value = said));
                    }
                    r
                });
                (f.set)(&mut prefs_limits, v);
            }
        }

        // The machine's: shown, not changed here.
        heading(ui, tr("Machine"));
        let machine = self.machine().map(|p| (p.name.clone(), p.format, p.min_stitch_mm));
        row(ui, tr("Machine"), |ui, lid| {
            let name = machine.as_ref().map_or_else(|| tr("None chosen").to_string(), |m| m.0.clone());
            value(ui, &name).labelled_by(lid);
        });
        let mm = |x: f64| format!("{} {}", crate::units::field_text(x), crate::units::current().suffix());
        row(ui, tr("Longest stitch"), |ui, lid| {
            let longest = self.machine_longest_stitch();
            let said = match (longest, machine.as_ref().and_then(|m| m.1)) {
                (Some(x), Some(format)) => tr!("{length} ({format} files)", length = mm(x), format = format.to_ascii_uppercase()),
                _ => tr!("{length} (the usual)", length = mm(limits::LONGEST_STITCH_MM)),
            };
            value(ui, &said)
                .labelled_by(lid)
                .on_hover_text(tr("Stitches longer than this are more than the machine sews as one. It comes from the file format your machine sews."));
        });
        row(ui, tr("Shortest stitch"), |ui, lid| {
            value(ui, &mm(self.ed.doc.settings.min_stitch_mm))
                .labelled_by(lid)
                .on_hover_text(tr("No stitch is sewn shorter than this: your machine's Min stitch, in Settings › Machines."));
        });
        note(ui, tr("These come from your machine, in Settings › Machines."));

        heading(ui, tr("Limits File"));
        let mut name = self.prefs.limits_name.clone().unwrap_or_default();
        row(ui, tr("Name"), |ui, lid| {
            ui.add(egui::TextEdit::singleline(&mut name).desired_width(200.0).hint_text(tr("My limits")))
                .labelled_by(lid)
                .on_hover_text(tr("What these limits are called in the file they're exported to: your shop's name, say."));
        });
        row(ui, "", |ui, _| {
            import = ui
                .button(tr("Import…"))
                .on_hover_text(tr("Check by the limits in a stitch limits file (.json): a shop's, or your own from another computer."))
                .clicked();
            export = ui
                .button(tr("Export…"))
                .on_hover_text(tr("Write these limits and your machine's to a stitch limits file, to give to whoever digitizes for you."))
                .clicked();
            let changed = prefs_limits.changed();
            if ui
                .add_enabled(changed > 0, egui::Button::new(tr("Reset to Defaults")))
                .on_hover_text(tr("Put every limit back to what it usually is"))
                .clicked()
            {
                prefs_limits = Limits::default();
                name.clear();
            }
        });
        note(ui, tr("A limits file is plain JSON (the stitch-limits format). zigzag check --limits FILE checks a design against one."));

        let name = Some(name.trim().to_string()).filter(|n| !n.is_empty());
        if prefs_limits != self.prefs.limits || name != self.prefs.limits_name {
            self.prefs.limits = prefs_limits;
            self.prefs.limits_name = name;
            // (Written, and the designs checked against them, once the
            // drag or the typing is over: see `settle_limits`.)
            self.dock_ui.limits_unsettled = true;
        }
        if import {
            self.file_dialog(
                crate::file_dialog::Request::open().filter(tr("Stitch Limits"), &["json"]),
                crate::file_dialog::Then::ImportLimits,
            );
        }
        if export {
            let file = format!("{}.json", self.prefs.limits_name.as_deref().unwrap_or("stitch-limits"));
            self.file_dialog(
                crate::file_dialog::Request::save().filter(tr("Stitch Limits"), &["json"]).file_name(file),
                crate::file_dialog::Then::ExportLimits,
            );
        }
    }

    /// Check by the limits in the file at `path` from now on.
    pub(crate) fn import_limits(&mut self, path: &std::path::Path) {
        let read = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| limits::File::parse(&t));
        match read {
            Ok(f) => {
                self.prefs.limits = f.limits;
                self.prefs.limits_name = f.name.clone();
                self.prefs.save();
                self.apply_limits();
                let name = f.name.unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
                self.ws.status = tr!("Checking by {name}'s limits.", name = name);
            }
            Err(e) => {
                self.ws.status = tr!("Couldn't read {file}: {error}.", file = path.display().to_string(), error = e);
            }
        }
    }

    /// The limits file these limits and the machine make.
    pub(crate) fn limits_file(&self) -> limits::File {
        let p = self.machine();
        limits::File {
            name: self.prefs.limits_name.clone(),
            limits: self.prefs.limits,
            machine: limits::Machine {
                name: p.map(|p| p.name.clone()),
                format: p.and_then(|p| p.format).map(str::to_string),
                longest_stitch: self.machine_longest_stitch(),
                shortest_stitch: p.and_then(|p| p.min_stitch_mm),
                hoops: p.map(|p| p.hoops.clone()).unwrap_or_default(),
            },
        }
    }

    /// Write the limits to `path`.
    pub(crate) fn export_limits(&mut self, path: &std::path::Path) {
        let text = serde_json::to_string_pretty(&self.limits_file().to_json()).unwrap_or_default();
        self.ws.status = match zigzag::safe_write::write(path, text.as_bytes()) {
            Ok(()) => tr!("Exported the limits to {file}.", file = path.display().to_string()),
            Err(e) => tr!("Couldn't write {file}: {error}.", file = path.display().to_string(), error = e.to_string()),
        };
    }
}

#[cfg(test)]
mod tests {
    use crate::app::tests::studio;
    use eframe::egui;

    #[test]
    fn the_persons_limits_decide_what_issues_says() {
        let mut h = studio(None);
        h.run_steps(3);
        // In a hoop with 2 mm to spare all round.
        let b = h.state().ed.design.bounds();
        h.state_mut().ed.doc.settings.hoop = (b.width() / 10.0 + 4.0, b.height() / 10.0 + 4.0);
        h.state_mut().ed.dirty = true;
        h.run_steps(5);
        let said = |h: &egui_kittest::Harness<'static, crate::app::Studio>| {
            h.state().ed.issues.iter().any(|i| i.message.starts_with("Close to the hoop's edge"))
        };
        assert!(said(&h), "3 mm asked for as usual: {:?}", h.state().ed.issues);
        let stitches = h.state().ed.design.stitch_count();
        // 1 mm is room enough: not said, and the stitches are the same.
        h.state_mut().prefs.limits.hoop_room = 1.0;
        h.run_steps(5);
        assert_eq!(h.state().ed.limits.hoop_room, 1.0);
        assert!(!said(&h));
        assert_eq!(h.state().ed.design.stitch_count(), stitches);
    }

    /// About Issue opens its section of the guide in the browser, with a
    /// pointer press and release over it as a mouse does (egui's own
    /// `open_url` goes nowhere in this build).
    #[test]
    fn how_to_fix_opens_the_guide_in_the_browser() {
        use egui_kittest::kittest::Queryable;
        let mut h = studio(None);
        h.run_steps(3);
        let b = h.state().ed.design.bounds();
        h.state_mut().ed.doc.settings.hoop = (b.width() / 10.0 + 4.0, b.height() / 10.0 + 4.0);
        h.state_mut().ed.dirty = true;
        h.run_steps(5);
        h.state_mut().run_action(crate::commands::Action::ShowIssues);
        h.run_steps(3);
        let at = h.get_all_by_label("About Issue").next().expect("an About Issue link").rect().center();
        h.hover_at(at);
        h.step();
        h.drag_at(at);
        h.step();
        h.drop_at(at);
        crate::agent::OPENED.lock().unwrap().clear();
        h.run_steps(3);
        let opened = crate::agent::OPENED.lock().unwrap().clone();
        assert!(
            opened.iter().any(|u| u.starts_with("https://zigzag.diy/guides/issues/#")),
            "{opened:?}"
        );
    }

    #[test]
    fn limits_go_out_to_a_file_and_back() {
        let dir = std::env::temp_dir().join(format!("zz-limits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("shop.json");
        let mut h = studio(None);
        h.state_mut().prefs.limits.narrowest_satin = 1.4;
        h.state_mut().prefs.limits_name = Some("Shop".into());
        h.state_mut().export_limits(&file);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"format\": \"stitch-limits\""), "{text}");
        h.state_mut().prefs.limits = Default::default();
        h.state_mut().prefs.limits_name = None;
        h.state_mut().import_limits(&file);
        assert_eq!(h.state().prefs.limits.narrowest_satin, 1.4);
        assert_eq!(h.state().ed.limits.narrowest_satin, 1.4);
        assert!(h.state().ws.status.contains("Shop"), "{}", h.state().ws.status);
        // Not one: said so, and nothing changes.
        std::fs::write(&file, "{\"format\":\"other\"}").unwrap();
        h.state_mut().import_limits(&file);
        assert!(h.state().ws.status.starts_with("Couldn't read"), "{}", h.state().ws.status);
        assert_eq!(h.state().prefs.limits.narrowest_satin, 1.4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_ignored_issue_stays_ignored_with_the_design() {
        let mut h = studio(None);
        h.state_mut().run_tool("set_object", &serde_json::json!({ "object": "sun", "kind": "satin" }));
        h.run_steps(5);
        let n = h.state().ed.issues.len();
        assert!(n > 0);
        let one = h.state().ed.issues[0].clone();
        assert!(h.state_mut().ed.ignore_issues(std::slice::from_ref(&one), true));
        assert_eq!(h.state().ed.issues.len(), n - 1);
        assert_eq!(h.state().ed.ignored, [one.clone()]);
        // Kept in the file, and read back.
        let svg = h.state().ed.doc.to_svg().unwrap();
        assert!(svg.contains(" ignore="), "saved");
        let back = zigzag::document::Document::from_svg(&svg, "t", None).unwrap();
        assert_eq!(back.settings.ignored, h.state().ed.doc.settings.ignored);
        // Planned again (a change elsewhere), it's still left out.
        h.state_mut().ed.dirty = true;
        h.run_steps(5);
        assert!(!h.state().ed.issues.contains(&one));
        // Undone, it's listed again.
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(3);
        assert!(h.state().ed.ignored.is_empty());
        assert_eq!(h.state().ed.issues.len(), n);
    }

    #[test]
    fn settings_has_a_checks_section() {
        let mut h = studio(None);
        h.state_mut().open_settings(crate::settings::Section::Checks);
        h.run_steps(4);
        use egui_kittest::kittest::Queryable;
        for name in ["Narrowest satin", "Room at edge", "Longest stitch", "Import…", "Export…"] {
            assert!(h.query_by_label(name).is_some(), "no {name}");
        }
    }
}




