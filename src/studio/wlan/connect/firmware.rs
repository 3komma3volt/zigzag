//! A manual update always targets the release and stick the user confirmed.
//! The server keeps the job through the reboot, including across Studio restarts.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) enum Phase {
    #[default]
    Idle,
    Updating,
    /// Asked for, and the stick hasn't been heard from since: on slow
    /// Wi-Fi, or unplugged. It goes on by itself once it's back.
    Waiting,
    Restarting,
    Failed,
}

#[derive(Clone, Default)]
pub(super) struct Status {
    pub phase: Phase,
    offered: Option<String>,
    checked: bool,
    failure: Option<(String, String)>,
    target: Option<String>,
    pub(super) queued: bool,
}

impl Status {
    pub fn read(v: &Value) -> Self {
        let job = &v["updateJob"];
        let offered = v["update"]["version"].as_str().filter(|s| {
            let mut parts = s.split('.');
            (0..3).all(|_| {
                parts.next().is_some_and(|p| {
                    (1..=4).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_digit())
                })
            }) && parts.next().is_none()
        });
        let phase = match job["state"].as_str() {
            _ if v["trial"] == true => Phase::Restarting,
            // (It updated by itself before it came to this.)
            Some("queued" | "staged") if !v["firmware"].is_null() && v["firmware"] == job["version"] => {
                Phase::Idle
            }
            Some("queued") if v["online"] == false => Phase::Waiting,
            Some("queued") => Phase::Updating,
            Some("staged") => Phase::Restarting,
            Some("failed") if offered.is_some() && job["version"] == v["update"]["version"] => {
                Phase::Failed
            }
            _ => Phase::Idle,
        };
        Self {
            phase,
            failure: (phase == Phase::Failed).then(|| {
                (
                    transfer::safe_code(job["error"].as_str().unwrap_or("failed")).to_owned(),
                    transfer::safe_code(job["id"].as_str().unwrap_or("unknown")).to_owned(),
                )
            }),
            target: job["version"].as_str().map(str::to_owned),
            offered: offered.map(str::to_owned),
            checked: v["firmwareChecked"] == true && v["update"].is_null(),
            queued: v["queued"].as_u64().unwrap_or_default() > 0,
        }
    }

    pub fn begin(&mut self) {
        self.phase = Phase::Updating;
        self.failure = None;
        self.target.clone_from(&self.offered);
    }

    pub fn active(&self) -> bool {
        matches!(self.phase, Phase::Updating | Phase::Waiting | Phase::Restarting)
    }

    pub fn progress(&self) -> Option<&'static str> {
        match self.phase {
            Phase::Updating => Some(tr("Updating…")),
            Phase::Waiting => Some(tr("Waiting for the stick to confirm…")),
            Phase::Restarting => Some(tr("Restarting…")),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(super) struct Install {
    pub id: String,
    version: String,
}

impl Install {
    pub fn submit(self, login: Login) -> Result<Reply, String> {
        let api = cloud::account::session(&login.base, &login.device)?;
        let path = format!("{DEVICES}/{}/update?version={}", self.id, self.version);
        let v = api.json("POST", &path, &json!({})).map_err(|e| e.say())?;
        let job = &v["job"];
        if job["type"] != "update"
            || job["version"] != self.version
            || !matches!(job["state"].as_str(), Some("queued" | "staged"))
        {
            return Err(bad_reply());
        }
        Ok(Reply::Updating)
    }
}

impl Stick {
    // A stale confirmation can never authorize a different device or release.
    pub(super) fn showing_update(&self, popup: &Option<Install>) -> bool {
        popup.as_ref().is_some_and(|c| {
            self.id == c.id
                && (self.ota.active()
                    || self.firmware.as_ref() == Some(&c.version)
                    || self.ota.offered.as_ref() == Some(&c.version))
        })
    }

    pub(super) fn firmware_row(
        &self,
        ui: &mut egui::Ui,
        error: Option<&str>,
        busy: bool,
        popup: &mut Option<Install>,
    ) -> Option<Install> {
        let enabled = self.online && !busy && error.is_none() && !self.ota.queued;
        let current = self.firmware.as_deref().unwrap_or("—");
        let failed = self.ota.phase == Phase::Failed;
        settings::row(ui, tr("Firmware"), |ui, label| {
            ui.label(current).labelled_by(label);
            let target = if self.ota.active() {
                self.ota.target.as_ref().or(self.ota.offered.as_ref())
            } else {
                self.ota.offered.as_ref()
            };
            if let Some(version) = target {
                let label = if let Some(progress) = self.ota.progress() {
                    progress.to_string()
                } else if failed {
                    format!("{}…", tr("Update Failed"))
                } else {
                    tr!("Update to {version}", version = version)
                };
                if ui
                    .add_enabled(
                        enabled || failed || self.ota.active(),
                        egui::Button::new(label),
                    )
                    .clicked()
                {
                    *popup = Some(Install {
                        id: self.id.clone(),
                        version: version.clone(),
                    });
                }
            } else if let Some(progress) = self.ota.progress() {
                ui.weak(progress);
            } else if self.online && error.is_none() && self.firmware.is_some() {
                if self.ota.checked {
                    ui.colored_label(crate::sew::GOOD, tr("Up to date"));
                } else {
                    ui.weak(tr("Couldn't look for updates"));
                }
            }
        });
        if !self.showing_update(popup) {
            return None;
        }
        let request = popup.as_ref()?;
        let version = &request.version;
        let done = current == version && self.online && !self.ota.active() && error.is_none();
        let ready = enabled && !self.ota.active() && self.ota.offered.as_ref() == Some(version);
        let mut close = false;
        let mut submit = None;
        use crate::dialog;
        let modal = dialog::show(
            ui.ctx(),
            egui::Id::unique(("connect-update", &self.id)),
            dialog::Place::Center,
            |ui| {
                ui.set_width(350.);
                let title = if error.is_some() {
                    tr("Couldn't look for updates").to_string()
                } else if let Some(progress) = self.ota.progress() {
                    progress.to_string()
                } else if done {
                    tr!("Updated to {version}", version = version)
                } else if failed {
                    tr("Update Failed").to_string()
                } else {
                    tr!("Update to {version}", version = version)
                };
                dialog::heading(ui, &title);
                ui.label(format!("{} · {} {}", self.name, tr("Firmware"), current));
                if (failed || self.ota.active()) && error.is_none() {
                    ui.weak(tr!("Update to {version}", version = version));
                }
                ui.add_space(8.);
                if let Some(message) = error {
                    dialog::body(ui, message);
                } else if done {
                    ui.colored_label(crate::sew::GOOD, tr("Up to date"));
                } else {
                    if let Some((reason, id)) = &self.ota.failure {
                        let message = match reason.as_str() {
                        "bad_signature" => tr!("The update's signature isn't valid, so it wasn't installed ({error}).", error = reason),
                        "rolled_back" => tr("The stick restarted with its previous firmware.").to_owned(),
                        "confirmation_timeout" | "expired" => tr("The stick did not confirm the update in time.").to_owned(),
                        _ => tr("The stick couldn't install the update. Check Wi-Fi and try again when the machine is idle.").to_owned(),
                    };
                        dialog::body(ui, &message);
                        ui.collapsing(tr("Details"), |ui| {
                            let text = format!(
                                "ZigZag Connect · {current} / {version}\ncode={reason}\njob={id}"
                            );
                            transfer::diagnostics(ui, text);
                        });
                    }
                    if !self.online && !self.ota.active() {
                        dialog::body(ui, tr("Offline"));
                    } else if self.ota.phase == Phase::Waiting {
                        dialog::body(
                            ui,
                            tr(
                                "On slow Wi-Fi this can take a few minutes. If the stick was unplugged, plug it back in and the update continues.",
                            ),
                        );
                    } else {
                        dialog::body(
                            ui,
                            tr(
                                "The stick will restart and briefly disconnect from USB. Keep it plugged in.",
                            ),
                        );
                    }
                }
                dialog::buttons(ui, |ui| {
                    if done || self.ota.active() || error.is_some() {
                        close =
                            dialog::primary(ui, if done { tr("Done") } else { tr("Close") }, true)
                                .clicked();
                    } else {
                        let action = if failed {
                            tr("Try Again")
                        } else {
                            tr("Update")
                        };
                        if dialog::primary(ui, action, ready).clicked() {
                            submit = Some(request.clone());
                        }
                        close = dialog::secondary(ui, tr("Cancel")).clicked();
                    }
                });
            },
        );
        if close || modal.should_close() {
            *popup = None;
        }
        submit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    fn sample() -> Value {
        json!({
            "id":"stick-1", "name":"Workshop", "online":true, "queued":0,
            "firmware":"0.2.6", "update":{"version":"0.2.7"}, "firmwareChecked":true
        })
    }

    #[test]
    fn confirmation_belongs_to_one_device_and_version() {
        let mut v = sample();
        let mut confirm = Some(Install {
            id: "stick-1".into(),
            version: "0.2.7".into(),
        });
        let stick = Stick::read(&v).unwrap();
        assert!(stick.showing_update(&confirm));
        for (key, value) in [
            ("id", json!("stick-2")),
            ("update", json!({"version":"0.2.8"})),
        ] {
            let mut changed = v.clone();
            changed[key] = value;
            assert!(!Stick::read(&changed).unwrap().showing_update(&confirm));
        }
        v["update"]["version"] = json!("0.2.7&force=1");
        assert!(Status::read(&v).offered.is_none());
        confirm.take();
        assert!(!stick.showing_update(&confirm));
    }

    #[test]
    fn update_waits_for_a_healthy_boot() {
        let mut v = sample();
        for (state, phase) in [
            ("queued", Phase::Updating),
            ("staged", Phase::Restarting),
            ("failed", Phase::Failed),
        ] {
            v["updateJob"] = json!({"version":"0.2.7", "state":state});
            assert_eq!(Status::read(&v).phase, phase);
            assert!(!Status::read(&v).checked);
        }
        v["trial"] = json!(true);
        assert_eq!(Status::read(&v).phase, Phase::Restarting);
        v["updateJob"]["state"] = json!("done");
        v["trial"] = json!(false);
        v["firmware"] = json!("0.2.7");
        v["update"] = Value::Null;
        let done = Status::read(&v);
        assert!(done.checked && !done.active());
        v["firmwareChecked"] = json!(false);
        assert!(!Status::read(&v).checked);
    }

    #[test]
    fn a_stick_not_heard_from_is_waited_for() {
        let mut v = sample();
        v["updateJob"] = json!({"version":"0.2.7", "state":"queued"});
        v["online"] = json!(false);
        let status = Status::read(&v);
        assert_eq!(status.phase, Phase::Waiting);
        assert!(status.active(), "it's still asked about, and nothing else is sent");
        let stick = v.clone();
        let mut popup = None;
        let mut h = egui_kittest::Harness::new_ui(move |ui| {
            Stick::read(&stick).unwrap().firmware_row(ui, None, false, &mut popup);
        });
        assert!(h.query_by_label("Updating…").is_none());
        h.get_by_label("Waiting for the stick to confirm…").click();
        h.run_steps(4);
        h.get_by_label_contains("plug it back in");
        // Back, it goes on; updated by itself, there's nothing to wait for.
        v["online"] = json!(true);
        assert_eq!(Status::read(&v).phase, Phase::Updating);
        for online in [true, false] {
            v["online"] = json!(online);
            v["firmware"] = json!("0.2.7");
            assert_eq!(Status::read(&v).phase, Phase::Idle);
        }
        // (A new build being tried isn't done yet.)
        v["trial"] = json!(true);
        assert_eq!(Status::read(&v).phase, Phase::Restarting);
    }

    #[test]
    fn confirm_cancel_and_transfer_lock() {
        let mut confirm = None;
        let mut h = egui_kittest::Harness::new_ui(move |ui| {
            let stick = Stick::read(&sample()).unwrap();
            assert!(
                stick
                    .firmware_row(ui, None, false, &mut confirm)
                    .is_none()
            );
        });
        h.get_by_label("Update to 0.2.7").click();
        h.run_steps(4);
        h.get_by_label("Update");
        h.get_by_label("Cancel").click();
        h.run_steps(4);
        assert!(h.query_by_label("Update").is_none());
        for (queued, busy, online) in [(1, false, true), (0, true, true), (0, false, false)] {
            let mut confirm = None;
            let mut h = egui_kittest::Harness::new_ui(move |ui| {
                let mut v = sample();
                v["queued"] = json!(queued);
                v["online"] = json!(online);
                let stick = Stick::read(&v).unwrap();
                assert!(
                    stick
                        .firmware_row(ui, None, busy, &mut confirm)
                        .is_none()
                );
            });
            h.get_by_label("Update to 0.2.7").click();
            h.run_steps(3);
            assert!(h.query_by_label("Update").is_none());
        }
    }

    #[test]
    fn failure_opens_details_before_a_retry() {
        let mut popup = None;
        let mut h = egui_kittest::Harness::new_ui(move |ui| {
            let mut v = sample();
            v["updateJob"] =
                json!({"version":"0.2.7","state":"failed","error":"rolled_back","id":"job-2"});
            let stick = Stick::read(&v).unwrap();
            assert!(
                stick
                    .firmware_row(ui, None, false, &mut popup)
                    .is_none()
            );
        });
        assert!(h.query_by_label("Try Again").is_none());
        h.get_by_label("Update Failed…").click();
        h.run_steps(5);
        h.get_by_label("Try Again");
        h.get_by_label("Details").click();
        h.run_steps(6);
        h.get_by_label("Copy diagnostics");
        h.get_by_label("Cancel").click();
        h.run_steps(4);
        assert!(h.query_by_label("Try Again").is_none());
    }

    #[test]
    fn loopback_manual_update_posts_only_the_confirmed_release() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let login = Login {
            base: format!("http://{}", server.server_addr().to_ip().unwrap()),
            device: "unit".into(),
        };
        let worker = std::thread::spawn(move || {
            for (url, code, reply) in [
                ("/v1/session", 200, json!({"token":"unit-test"})),
                (
                    "/v1/connect/devices/stick-1/update?version=0.2.7",
                    202,
                    json!({"job":{"id":"job-1","type":"update","version":"0.2.7","state":"queued"}}),
                ),
            ] {
                let req = server
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                assert_eq!(req.url(), url);
                assert_eq!(req.method(), &tiny_http::Method::Post);
                req.respond(
                    tiny_http::Response::from_string(reply.to_string()).with_status_code(code),
                )
                .unwrap();
            }
        });
        let request = Install {
            id: "stick-1".into(),
            version: "0.2.7".into(),
        };
        assert!(matches!(request.submit(login), Ok(Reply::Updating)));
        worker.join().unwrap();
    }
}
