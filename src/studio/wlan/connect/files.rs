//! File actions always use the paired stick's ID and the exact listed paths.
//! A confirmed batch is a fixed snapshot. Never wildcard, format, or replay a DELETE.
use super::*;
use crate::dialog;
use std::collections::{BTreeSet, VecDeque};

#[derive(Clone, Debug, Eq, PartialEq)]
struct File {
    path: String,
    bytes: u64,
    sha256: Option<String>,
}

fn listing(value: &Value) -> Result<Vec<File>, String> {
    let mut files = Vec::new();
    for item in value["files"].as_array().ok_or_else(bad_reply)? {
        let path = item["path"].as_str().ok_or_else(bad_reply)?;
        if path.len() > 95
            || path
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == "..")
            || path
                .chars()
                .any(|c| c.is_control() || "\\:*?\"<>|".contains(c))
            || files
                .iter()
                .any(|f: &File| f.path.eq_ignore_ascii_case(path))
        {
            return Err(bad_reply());
        }
        files.push(File {
            path: path.into(),
            bytes: item["size"].as_u64().ok_or_else(bad_reply)?,
            sha256: item["sha256"]
                .as_str()
                .filter(|s| {
                    s.len() == 64
                        && s.bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                })
                .map(str::to_owned),
        });
    }
    files.sort_by_cached_key(|f| f.path.to_lowercase());
    Ok(files)
}

enum Event {
    Deleted(String),
    Finished(Result<Vec<File>, String>),
}

fn manage(
    login: &Login,
    id: &str,
    remove: &[File],
    mut deleted: impl FnMut(&File) -> Result<(), String>,
) -> Result<Vec<File>, String> {
    let api = cloud::account::session(&login.base, &login.device)?;
    let base = format!("{DEVICES}/{id}");
    let refresh = || listing(&get(&api, &format!("{base}/files?verify=1"))?);
    if remove.is_empty() {
        return refresh();
    }
    let changed = || tr("The file list changed. Refresh and try again.").to_owned();
    // Catch stale selections cheaply before a batch. The cached list may
    // omit digests. The stick still verifies every file under exclusive ownership.
    let files = listing(&get(&api, &format!("{base}/files"))?)?;
    if !remove.iter().all(|f| {
        f.sha256.is_some()
            && files.iter().any(|now| {
                now.path == f.path
                    && now.bytes == f.bytes
                    && (now.sha256.is_none() || now.sha256 == f.sha256)
            })
    }) {
        return Err(changed());
    }
    for f in remove {
        let digest = f.sha256.as_deref().ok_or_else(changed)?;
        // A distinct route prevents older servers from silently ignoring the condition.
        let url = format!(
            "{base}/verified-delete?path={}&if_sha256={digest}",
            cloud::encode(&f.path)
        );
        let reply = api
            .call("DELETE", &url, None, &[])
            .map_err(|e| match e.status {
                404 | 412 => changed(),
                _ => e.say(),
            })?;
        if reply["ok"] != true {
            return Err(bad_reply());
        }
        deleted(f)?;
    }
    refresh()
}

// Indices are valid only within one listing. Clear them before any request.
#[derive(Default)]
struct Selection {
    anchor: Option<usize>,
    indices: BTreeSet<usize>,
}

impl Selection {
    fn click(&mut self, index: usize, modifiers: egui::Modifiers) {
        if !modifiers.command {
            self.indices.clear();
        }
        if modifiers.shift
            && let Some(anchor) = self.anchor
        {
            self.indices.extend(anchor.min(index)..=anchor.max(index));
            return;
        }
        self.anchor = Some(index);
        if !self.indices.remove(&index) {
            self.indices.insert(index);
        }
    }
}

struct Removal {
    files: Vec<File>,
    all: bool,
}

#[derive(Default)]
pub(super) struct Files {
    rows: Option<Vec<File>>,
    selected: Selection,
    confirm: Option<Removal>,
    pending: Option<mpsc::Receiver<Event>>,
    remaining: VecDeque<String>,
    error: Option<String>,
    opened: bool,
}

impl Files {
    pub(super) fn dismiss(&mut self) {
        self.confirm = None;
        self.selected = Selection::default();
        self.opened = false;
    }

    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    fn start(&mut self, ctx: &egui::Context, login: &Login, id: &str, remove: Vec<File>) {
        if self.busy() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.selected = Selection::default();
        self.pending = Some(rx);
        if remove.is_empty() {
            self.rows = None;
        }
        self.remaining = remove.iter().map(|f| f.path.clone()).collect();
        self.error = None;
        let login = Login {
            base: login.base.clone(),
            device: login.device.clone(),
        };
        let id = id.to_owned();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = manage(&login, &id, &remove, |f| {
                tx.send(Event::Deleted(f.path.clone()))
                    .map_err(|_| tr("Stopped").to_owned())?;
                ctx.request_repaint();
                Ok(())
            });
            let _ = tx.send(Event::Finished(result));
            ctx.request_repaint();
        });
    }

    pub(super) fn poll(&mut self) {
        while let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Event::Deleted(path)) => {
                    if let Some(rows) = &mut self.rows {
                        rows.retain(|f| f.path != path);
                    }
                    self.remaining.pop_front();
                }
                Ok(Event::Finished(result)) => {
                    self.pending = None;
                    self.remaining.clear();
                    match result {
                        Ok(rows) => self.rows = Some(rows),
                        Err(e) => self.error = Some(e),
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.pending = None;
                    self.remaining.clear();
                    self.error = Some(bad_reply());
                }
            }
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        stick: &Stick,
        login: &Login,
        refresh: bool,
        transferring: bool,
    ) {
        let available = stick.online && !stick.ota.active() && !stick.ota.queued && !transferring;
        let enabled = available && !self.busy();
        let clicked = settings::row(ui, tr("Files"), |ui, _| {
            ui.add_enabled(stick.online, egui::Button::new(tr("Manage files…")))
                .clicked()
        });
        self.opened |= clicked;
        if !self.opened {
            return;
        }
        if !available {
            self.confirm = None;
        }
        let Some(removal) = &self.confirm else {
            let mut load =
                enabled && (clicked || refresh || (self.rows.is_none() && self.error.is_none()));
            let mut close = false;
            let modal = dialog::show(
                ui.ctx(),
                egui::Id::unique(("stick-files", &stick.id)),
                dialog::Place::Center,
                |ui| {
                    load |= list::header(ui, tr("Files on stick"), &stick.name, enabled && !load);
                    if !stick.online {
                        ui.weak(tr("Offline"));
                    } else if !available {
                        ui.weak(tr("The machine is not ready."));
                    } else if !load && let Some(e) = &self.error {
                        ui.colored_label(pal_ui(ui).error, e);
                    }
                    let can_delete = enabled && !load && self.error.is_none();
                    let rows = if load {
                        &[][..]
                    } else {
                        self.rows.as_deref().unwrap_or_default()
                    };
                    list::Columns::Files.show(ui, |ui| {
                        for (i, file) in rows.iter().enumerate() {
                            let row = list::Row::File {
                                selected: self.selected.indices.contains(&i),
                                deleting: self.remaining.front() == Some(&file.path),
                            };
                            let size = format!("{:.1} KB", file.bytes as f64 / 1024.);
                            if row.show(ui, i, &file.path, &size)
                                && can_delete
                                && file.sha256.is_some()
                            {
                                self.selected.click(i, ui.input(|input| input.modifiers));
                            }
                        }
                        let loading = rows.is_empty() && (load || self.pending.is_some());
                        list::fill_files(ui, rows.len(), loading, can_delete && rows.is_empty());
                    });
                    let verified = rows.iter().all(|f| f.sha256.is_some());
                    if !verified {
                        ui.weak(tr("Unverified files cannot be deleted."));
                    }
                    if rows.len() >= 200 {
                        ui.weak(tr("Only the first 200 files are listed."));
                    }
                    dialog::buttons(ui, |ui| {
                        close = dialog::secondary(ui, tr("Close")).clicked();
                        dialog::apart(ui, |ui| {
                            let selected = &self.selected.indices;
                            if ui
                                .add_enabled(
                                    can_delete
                                        && !selected.is_empty()
                                        && selected.iter().all(|&i| rows[i].sha256.is_some()),
                                    egui::Button::new(tr("Delete…")),
                                )
                                .clicked()
                            {
                                self.confirm = Some(Removal {
                                    files: selected.iter().map(|&i| rows[i].clone()).collect(),
                                    all: false,
                                });
                            }
                            if ui
                                .add_enabled(
                                    can_delete && verified && !rows.is_empty(),
                                    egui::Button::new(tr("Delete All…")),
                                )
                                .clicked()
                            {
                                self.confirm = Some(Removal {
                                    files: rows.to_vec(),
                                    all: true,
                                });
                            }
                            if !load && selected.len() > 1 {
                                ui.weak(tr!("{n} selected", n = selected.len()));
                            }
                        });
                    });
                },
            );
            if close || modal.should_close() {
                self.dismiss();
            } else if load {
                self.start(ui.ctx(), login, &stick.id, vec![]);
            }
            return;
        };
        let mut cancel = false;
        let mut delete = false;
        let modal = dialog::show(
            ui.ctx(),
            egui::Id::unique(("delete-stick-files", &stick.id)),
            dialog::Place::Center,
            |ui| {
                ui.set_width(340.);
                dialog::heading(ui, tr("Delete from stick?"));
                ui.strong(&stick.name);
                let count = removal.files.len();
                if removal.all && count > 1 {
                    ui.label(tr!(
                        "All {count} listed files will be deleted.",
                        count = count
                    ));
                } else {
                    if count > 1 {
                        ui.label(tr!("{n} selected", n = count));
                    }
                    egui::ScrollArea::vertical()
                        .max_height(140.)
                        .show(ui, |ui| {
                            for file in &removal.files {
                                ui.label(&file.path);
                            }
                        });
                }
                dialog::body(
                    ui,
                    tr("This cannot be undone. Keep the machine idle until deletion finishes."),
                );
                dialog::buttons(ui, |ui| {
                    let action = if removal.all {
                        tr("Delete All")
                    } else {
                        tr("Delete")
                    };
                    delete = dialog::primary(ui, action, enabled).clicked();
                    cancel = dialog::secondary(ui, tr("Cancel")).clicked();
                });
            },
        );
        if cancel || modal.should_close() {
            self.confirm = None;
        } else if delete && let Some(removal) = self.confirm.take() {
            self.start(ui.ctx(), login, &stick.id, removal.files);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> Value {
        json!({"path":path,"size":4,"sha256":"a".repeat(64)})
    }

    #[test]
    fn ranges_are_anchored_and_confirmation_lists_only_selected_files() {
        use egui_kittest::kittest::Queryable;
        let mut files = Files {
            opened: true,
            rows: Some(
                listing(
                    &json!({"files":[entry("A.pes"),entry("B.pes"),entry("C.pes"),entry("D.pes")]}),
                )
                .unwrap(),
            ),
            ..Default::default()
        };
        let stick = Stick {
            id: "test".into(),
            name: "Studio".into(),
            online: true,
            ..Default::default()
        };
        let login = Login {
            base: "http://127.0.0.1:0".into(),
            device: "test".into(),
        };
        let mut h =
            egui_kittest::Harness::new_ui(move |ui| files.show(ui, &stick, &login, false, false));
        h.run_steps(5);
        h.get_by_label("C.pes").click();
        h.run_steps(3);
        for (path, modifiers, count) in [
            ("A.pes", egui::Modifiers::SHIFT, 3),
            ("D.pes", egui::Modifiers::SHIFT, 2),
            ("A.pes", egui::Modifiers::COMMAND, 3),
            ("C.pes", egui::Modifiers::COMMAND, 2),
        ] {
            h.get_by_label(path).click_modifiers(modifiers);
            h.run_steps(3);
            h.get_by_label(&format!("{count} selected"));
        }
        h.get_by_label("Delete…").click();
        h.run_steps(5);
        h.get_by_label("A.pes");
        h.get_by_label("D.pes");
        assert!(h.query_by_label("B.pes").is_none());
        assert!(h.query_by_label("C.pes").is_none());
        h.get_by_label("Delete");
        assert!(h.query_by_label("Delete All").is_none());
        h.get_by_label("Cancel").click();
        h.run_steps(5);
        h.get_by_label("2 selected");
        h.get_by_label("B.pes").click();
        h.run_steps(3);
        assert!(h.query_by_label("2 selected").is_none());
    }

    #[test]
    fn loading_rows_keep_the_footer_in_place() {
        use egui_kittest::kittest::Queryable;
        let (tx, rx) = mpsc::channel();
        let mut files = Files {
            opened: true,
            pending: Some(rx),
            ..Default::default()
        };
        let stick = Stick {
            id: "test".into(),
            name: "Studio".into(),
            online: true,
            ..Default::default()
        };
        let login = Login {
            base: "http://127.0.0.1:0".into(),
            device: "test".into(),
        };
        let mut h = egui_kittest::Harness::new_ui(move |ui| {
            files.poll();
            files.show(ui, &stick, &login, false, false);
        });
        h.run_steps(5);
        let footer = h.get_by_label("Close").rect();
        assert_eq!(
            h.query_all_by_role(egui::accesskit::Role::ProgressIndicator)
                .count(),
            9
        );
        assert_eq!(
            h.query_all_by_role(egui::accesskit::Role::ListItem).count(),
            0
        );
        tx.send(Event::Finished(listing(
            &json!({"files":[entry("One.pes")]}),
        )))
        .unwrap();
        h.run_steps(5);
        h.get_by_label("One.pes");
        assert_eq!(
            h.query_all_by_role(egui::accesskit::Role::ProgressIndicator)
                .count(),
            0
        );
        assert_eq!(footer, h.get_by_label("Close").rect());
    }

    #[test]
    fn deletion_advances_one_row_at_a_time_and_stops_on_failure() {
        let (tx, rx) = mpsc::channel();
        let mut files = Files {
            rows: Some(
                listing(&json!({"files":[entry("A.pes"),entry("B.pes"),entry("C.pes")]})).unwrap(),
            ),
            pending: Some(rx),
            remaining: ["A.pes".to_owned(), "C.pes".to_owned()].into(),
            ..Default::default()
        };
        tx.send(Event::Deleted("A.pes".into())).unwrap();
        files.poll();
        assert_eq!(files.remaining.front().unwrap(), "C.pes");
        tx.send(Event::Finished(Err("stopped".into()))).unwrap();
        files.poll();
        assert!(!files.busy() && files.remaining.is_empty());
        assert_eq!(
            files
                .rows
                .unwrap()
                .iter()
                .map(|f| f.path.as_str())
                .collect::<Vec<_>>(),
            ["B.pes", "C.pes"]
        );
    }

    #[test]
    fn cancel_deleting_one_or_all_keeps_files() {
        use egui_kittest::kittest::Queryable;
        let mut files = Files {
            opened: true,
            rows: Some(listing(&json!({"files":[entry("One.pes"),entry("Two.pes")]})).unwrap()),
            ..Default::default()
        };
        let stick = Stick {
            id: "test".into(),
            name: "Studio".into(),
            online: true,
            ..Default::default()
        };
        let login = Login {
            base: "http://127.0.0.1:0".into(),
            device: "test".into(),
        };
        let mut h =
            egui_kittest::Harness::new_ui(move |ui| files.show(ui, &stick, &login, false, false));
        h.run_steps(5);
        let first = h.get_by_label("One.pes").rect();
        let last = h.get_by_label("Two.pes").rect();
        assert_eq!(first.width(), last.width());
        assert!(first.width() >= 400.);
        assert!(h.get_by_label("Refresh").rect().bottom() < first.top());
        assert!(h.get_by_label("Delete All…").rect().top() > last.bottom());
        h.get_by_label("Delete…").click();
        h.run_steps(4);
        assert!(h.query_by_label("Delete from stick?").is_none());
        h.get_by_label("Two.pes").click();
        h.run_steps(3);
        for action in ["Delete…", "Delete All…"] {
            h.get_by_label(action).click();
            h.run_steps(5);
            h.get_by_label("Delete from stick?");
            if action == "Delete…" {
                h.get_by_label("Two.pes");
                assert!(h.query_by_label("One.pes").is_none());
            } else {
                h.get_by_label("All 2 listed files will be deleted.");
            }
            h.get_by_label("Cancel").click();
            h.run_steps(5);
            h.get_by_label("One.pes");
            h.get_by_label("Two.pes");
        }
    }

    #[test]
    fn check_paths_and_show_real_subfolders() {
        let file = entry("EMB/Embf/A + B.jef");
        assert_eq!(
            listing(&json!({"files":[file]})).unwrap()[0].path,
            "EMB/Embf/A + B.jef"
        );
        for path in ["", "/a", "a/../b", "a//b", "a/*", "a\\b", "a\nb"] {
            assert!(listing(&json!({"files":[entry(path)]})).is_err());
        }
        assert!(listing(&json!({"files":[entry("B.pes"),entry("b.PES")]})).is_err());
    }

    #[test]
    fn deletes_only_confirmed_paths_then_reads_back_the_stick() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let login = Login {
            base: format!("http://{}", server.server_addr().to_ip().unwrap()),
            device: "test".into(),
        };
        let listed = json!({"files":[entry("EMB/Embf/A + B.jef"),entry("Waves.pes")]});
        let remove = listing(&listed).unwrap();
        let worker = std::thread::spawn(move || {
            let api = "/v1/connect/devices/unit/files";
            let verified = "/v1/connect/devices/unit/files?verify=1";
            let url = |path: &str| {
                format!(
                    "/v1/connect/devices/unit/verified-delete?path={path}&if_sha256={}",
                    "a".repeat(64)
                )
            };
            let auth = json!({"token":"local"});
            let left = json!({"files":[entry("New.pes")]});
            for (method, url, reply) in [
                ("POST", "/v1/session", auth.clone()),
                (
                    "GET",
                    api,
                    json!({"files":[{"path":"EMB/Embf/A + B.jef","size":4},entry("Waves.pes"),entry("New.pes")]}),
                ),
                (
                    "DELETE",
                    url("EMB%2FEmbf%2FA%20%2B%20B.jef").as_str(),
                    json!({"ok":true}),
                ),
                ("DELETE", url("Waves.pes").as_str(), json!({"ok":true})),
                ("GET", verified, left.clone()),
                ("POST", "/v1/session", auth.clone()),
                ("GET", api, left.clone()),
                ("POST", "/v1/session", auth),
                ("GET", api, left),
                ("DELETE", url("New.pes").as_str(), json!({"ok":true})),
                ("GET", verified, json!({"files":[]})),
            ] {
                let req = server
                    .recv_timeout(Duration::from_secs(6))
                    .unwrap()
                    .unwrap();
                assert_eq!((req.method().as_str(), req.url()), (method, url));
                req.respond(tiny_http::Response::from_string(reply.to_string()))
                    .unwrap();
            }
        });
        let mut done = vec![];
        let left = manage(&login, "unit", &remove, |f| {
            done.push(f.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!(done, remove);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].path, "New.pes");
        assert!(manage(&login, "unit", &remove, |_| panic!("stale file deleted")).is_err());
        assert!(
            manage(&login, "unit", &left, |_| Ok(()))
                .unwrap()
                .is_empty()
        );
        worker.join().unwrap();
    }

    #[test]
    fn same_size_replacement_is_not_deleted() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let login = Login {
            base: format!("http://{}", server.server_addr().to_ip().unwrap()),
            device: "sample".into(),
        };
        let remove = listing(&json!({"files":[entry("Badge.pes")]})).unwrap();
        let worker = std::thread::spawn(move || {
            for (verb, value) in [
                ("POST", json!({"token":"test"})),
                (
                    "GET",
                    json!({"files":[{"path":"Badge.pes","size":4,"sha256":"b".repeat(64)}]}),
                ),
            ] {
                let req = server
                    .recv_timeout(Duration::from_secs(4))
                    .unwrap()
                    .unwrap();
                assert_eq!(req.method().as_str(), verb);
                req.respond(tiny_http::Response::from_string(value.to_string()))
                    .unwrap();
            }
            server
        });
        let result = manage(&login, "unit", &remove, |_| panic!("deleted replacement"));
        assert_eq!(
            result.unwrap_err(),
            tr("The file list changed. Refresh and try again.")
        );
        let server = worker.join().unwrap();
        assert!(server.try_recv().unwrap().is_none());
    }

    #[test]
    fn older_sticks_list_files_but_cannot_delete() {
        use egui_kittest::kittest::Queryable;
        let rows = listing(&json!({"files":[{"path":"A.pes","size":4},{"path":"B.pes","size":4,"sha256":"invalid"}]})).unwrap();
        assert!(rows.iter().all(|f| f.sha256.is_none()));
        let mut files = Files {
            opened: true,
            rows: Some(rows),
            ..Default::default()
        };
        let stick = Stick {
            id: "test".into(),
            online: true,
            ..Default::default()
        };
        let login = Login {
            base: "http://127.0.0.1:0".into(),
            device: "test".into(),
        };
        let mut h =
            egui_kittest::Harness::new_ui(move |ui| files.show(ui, &stick, &login, false, false));
        h.run_steps(4);
        h.get_by_label("Unverified files cannot be deleted.");
        h.get_by_label("A.pes").click();
        h.run_steps(3);
        for action in ["Delete…", "Delete All…"] {
            h.get_by_label(action).click();
            h.run_steps(3);
            assert!(h.query_by_label("Delete from stick?").is_none());
        }
    }
}
