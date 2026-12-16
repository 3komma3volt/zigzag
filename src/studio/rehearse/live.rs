//! Local hardware testing. Discovery is opt-in and never selects a machine.
//! Each operation owns its UDP socket. The UI never waits for network I/O.
use super::{
    Preview, Step, Studio, caption, card, encode, hoop_name, n, pal_ui, primary, section_label,
};
use anyhow::{Result, ensure};
use eframe::egui;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use zigzag::{
    design::Design,
    geom::Bounds,
    i18n::tr,
    machine::mypatterns::live::{Client, Event, Machine},
};

pub(super) fn label() -> &'static str {
    tr("Wi-Fi (experimental)")
}

#[derive(Default)]
struct Progress {
    notes: VecDeque<String>,
    acknowledged: usize,
}

enum Request {
    Discover,
    Inspect(Client),
    Send(Client, Machine, (u16, u16), Arc<[u8]>),
}
enum Reply {
    Found(Vec<Client>),
    Inspected(Machine),
    Stored(Machine),
}

struct Worker {
    stop: Arc<AtomicBool>,
    task: Option<JoinHandle<Result<Reply>>>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct File {
    design: Design,
    bounds: Bounds,
    cloth: [u8; 3],
    hoop: (u16, u16),
    bytes: Arc<[u8]>,
}

#[derive(Default)]
pub(super) struct Hardware {
    pub(super) active: bool,
    // Only an empty, successful discovery can schedule another search.
    looking_since: Option<Instant>,
    searched_at: Option<Instant>,
    candidates: Vec<Client>,
    chosen: Option<Client>,
    device: Option<Machine>,
    reviewed: Option<File>,
    task: Option<Worker>,
    progress: Arc<Mutex<Progress>>,
    error: Option<String>,
    stored: bool,
}

impl Hardware {
    pub(super) fn reviewing(&self) -> bool {
        self.reviewed.is_some() && !self.stored
    }
    pub(super) fn show_checklist(&self) -> bool {
        self.tested()
            && !self.stored
            && !self.busy()
            && self
                .device
                .as_ref()
                .is_some_and(|d| d.initialized && !d.busy && d.stored == 0)
    }

    fn refresh(&mut self) {
        if let Some(client) = self.chosen.clone() {
            self.stored = false;
            self.reviewed = None;
            self.device = None;
            self.run(Request::Inspect(client));
        }
    }

    pub(super) fn menu(&mut self, ui: &mut egui::Ui) {
        if !self.busy() && !self.reviewing() {
            if self.chosen.is_some() && ui.button(tr("Refresh")).clicked() {
                self.refresh();
                ui.close();
            }
            if ui.button(tr("Search")).clicked() {
                self.start_search();
                ui.close();
            }
        }
        if ui.button(tr("Copy diagnostics")).clicked() {
            let p = self.progress.lock().unwrap();
            ui.ctx()
                .copy_text(p.notes.iter().cloned().collect::<Vec<_>>().join("\n"));
            ui.close();
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.task.is_some()
    }
    pub(super) fn failed(&self) -> bool {
        self.error.is_some()
    }
    pub(super) fn tested(&self) -> bool {
        self.device.is_some()
    }
    pub(super) fn fraction(&self) -> Option<f32> {
        let f = self.reviewed.as_ref()?;
        self.busy()
            .then(|| self.progress.lock().unwrap().acknowledged as f32 / f.bytes.len() as f32)
    }
    pub(super) fn preview(&self, generation: u64) -> Option<Preview<'_>> {
        let f = self.reviewed.as_ref()?;
        Some(Preview {
            design: &f.design,
            bounds: f.bounds,
            hoop: (f.hoop.0 as f64, f.hoop.1 as f64),
            centered: false,
            cloth: f.cloth,
            generation,
            sewn: None,
            show_needle: false,
            zoom: false,
            trial: None,
            upload: self.fraction(),
        })
    }
    pub(super) fn step(&self) -> Step {
        if self.stored {
            Step::Done
        } else if self.tested() || self.reviewed.is_some() {
            Step::Send
        } else {
            Step::Connect
        }
    }
    pub(super) fn status(&self) -> &'static str {
        if !self.active {
            return tr("Not connected");
        }
        if self.busy() {
            return if self.reviewed.is_some() {
                tr("Sending…")
            } else if self.chosen.is_some() {
                tr("Connecting…")
            } else {
                tr("Looking on this network")
            };
        }
        if self.stored {
            return tr("Transfer verified");
        }
        if let Some(d) = &self.device {
            if d.busy {
                return tr("Busy");
            }
            return tr("Connected");
        }
        if self.candidates.is_empty() {
            tr("Not found on this network")
        } else {
            tr("Select")
        }
    }
    pub(super) fn start_search(&mut self) {
        if self.busy() || self.reviewing() {
            return;
        }
        *self = Self {
            active: true,
            looking_since: Some(Instant::now()),
            ..Self::default()
        };
        self.run(Request::Discover);
    }
    fn keep_looking(&mut self, ctx: &egui::Context) {
        if let (Some(since), Some(last)) = (self.looking_since, self.searched_at)
            && crate::wlan::retry_due(ctx, since, last)
        {
            self.searched_at = None;
            self.run(Request::Discover);
            ctx.request_repaint();
        }
    }
    fn run(&mut self, request: Request) {
        if self.busy() || crate::teach::rehearse::stops_at("a MyPatterns Wi-Fi connection") {
            return;
        }
        self.error = None;
        let progress = self.progress.clone();
        progress.lock().unwrap().acknowledged = 0;
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let task = std::thread::spawn(move || {
            let notify = |event: Event| {
                if cancel.load(Ordering::Relaxed) {
                    return false;
                }
                match event {
                    Event::Poll => {}
                    Event::Acknowledged(n) => progress.lock().unwrap().acknowledged = n,
                    Event::Note(line) => {
                        let mut p = progress.lock().unwrap();
                        if p.notes.len() >= 64 {
                            p.notes.pop_front();
                        }
                        p.notes.push_back(line);
                    }
                }
                true
            };
            match request {
                Request::Discover => {
                    // The test harness never broadcasts. The socket-level
                    // tests exercise discovery against an isolated peer.
                    #[cfg(test)]
                    {
                        Ok(Reply::Found(Vec::new()))
                    }
                    #[cfg(not(test))]
                    {
                        zigzag::machine::mypatterns::live::discover(
                            crate::machine::new_uuid(),
                            notify,
                        )
                        .map(Reply::Found)
                    }
                }
                Request::Inspect(client) => client.inspect(notify).map(Reply::Inspected),
                Request::Send(client, tested, hoop, bytes) => client
                    .send(&tested, hoop, &bytes, notify)
                    .map(Reply::Stored),
            }
        });
        self.task = Some(Worker {
            stop,
            task: Some(task),
        });
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) -> bool {
        let Some(worker) = self.task.as_ref() else {
            return false;
        };
        if !worker.task.as_ref().unwrap().is_finished() {
            ctx.request_repaint_after(Duration::from_millis(40));
            return false;
        }
        let mut worker = self.task.take().unwrap();
        let result = worker
            .task
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("MyPatterns worker stopped")));
        match result {
            Ok(Reply::Found(found)) => {
                self.candidates = found;
                if self.candidates.is_empty() && !worker.stop.load(Ordering::Relaxed) {
                    self.searched_at = Some(Instant::now());
                } else {
                    self.looking_since = None;
                }
                // A discovery result shouldn't restore a minimized window.
                return false;
            }
            Ok(Reply::Inspected(device)) => self.device = Some(device),
            Ok(Reply::Stored(device)) => {
                self.device = Some(device);
                self.stored = true;
            }
            Err(e) => {
                self.progress
                    .lock()
                    .unwrap()
                    .notes
                    .push_back(format!("error {e:#}"));
                self.looking_since = None;
                self.searched_at = None;
                self.error = Some(format!("{e:#}"));
                self.device = None;
                self.reviewed = None;
                self.stored = false;
            }
        }
        true
    }
}

impl Studio {
    fn review_zhs(&mut self) -> Result<File> {
        self.plan_now();
        let profile = self
            .rehearsal_profile()
            .ok_or_else(|| anyhow::anyhow!(tr("Not connected")))?;
        ensure!(
            profile.id == self.rehearsal.machine && self.rehearsal.hardware.active,
            "{}",
            tr("Not connected")
        );
        if let Some(reason) = self
            .plan_problem()
            .or_else(|| self.rehearsal_problem(profile))
        {
            anyhow::bail!(reason);
        }
        let hoop = self.hoop_dims();
        let design = self.transfer_design();
        let bytes = encode::zhs(&design, hoop)?;
        encode::verify(&bytes, &design)?;
        let hoop = (hoop.0 as u16, hoop.1 as u16);
        ensure!(
            self.rehearsal
                .hardware
                .device
                .as_ref()
                .is_some_and(|d| d.ready(hoop)),
            "{}",
            tr("Not connected")
        );
        Ok(File {
            bounds: design.bounds(),
            design,
            cloth: self.ed.doc.settings.cloth,
            hoop,
            bytes: bytes.into(),
        })
    }

    pub(crate) fn wifi_details(&mut self, ui: &mut egui::Ui) {
        let hw = &self.rehearsal.hardware;
        let (Some(client), Some(d)) = (&hw.chosen, &hw.device) else {
            return;
        };
        let address = client.address().to_string();
        Self::machine_details(ui, &mut self.prefs, |row| {
            row(tr("Address"), address);
            row(tr("Model"), d.model().to_string());
            row(tr("Firmware"), d.version().to_string());
            row(
                tr("Hoop on the machine"),
                d.hoop
                    .map_or_else(|| "—".into(), |(w, h)| hoop_name((w as f64, h as f64))),
            );
            if d.stored != 0 {
                row(tr("Design"), format!("{} B", n(d.stored)));
            }
            if let Some(k) = d.stitch {
                row(tr("Stitches sewn"), n(k));
            }
        });
    }

    pub(crate) fn wifi_action(&mut self, ui: &mut egui::Ui) {
        let p = pal_ui(ui);
        let hw = &mut self.rehearsal.hardware;
        if !hw.active {
            card(ui, None, |ui| {
                super::title(ui, tr("Connect"));
                if primary(ui, label()).clicked() {
                    hw.start_search();
                    ui.ctx().request_repaint();
                }
            });
            if let Some(error) = &self.rehearsal.error {
                crate::theme::callout(ui, p.error, crate::icons::Icon::Warning, error);
            }
            return;
        }
        hw.keep_looking(ui.ctx());
        if hw.busy() && hw.chosen.is_none() {
            if crate::wlan::discovery_row(ui, true, false) {
                hw.looking_since = None;
                if let Some(task) = &hw.task {
                    task.stop.store(true, Ordering::Relaxed);
                }
            }
            return;
        }
        if hw.busy() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(hw.status());
                if ui.button(tr("Cancel")).clicked() {
                    hw.task
                        .as_ref()
                        .unwrap()
                        .stop
                        .store(true, Ordering::Relaxed);
                }
            });
            return;
        }
        if let Some(error) = &hw.error {
            crate::theme::callout(ui, p.warning, crate::icons::Icon::Warning, error);
        }
        if let Some(d) = hw.device.as_ref() {
            let (w, h) = self.ed.doc.settings.hoop;
            let mismatch = d.hoop != Some((w as u16, h as u16));
            if hw.stored {
                ui.colored_label(super::sew::GOOD, tr("Transfer verified"));
            } else if d.stored > 0 {
                ui.colored_label(
                    p.warning,
                    tr("The machine already has a design. Nothing was sent."),
                );
            } else if d.busy || !d.initialized {
                ui.colored_label(p.warning, tr("The machine is not ready."));
            } else if let Some(f) = &hw.reviewed {
                if let Some(client) = &hw.chosen {
                    section_label(ui, &client.name(), &client.address().to_string());
                }
                section_label(ui, &f.design.name, &format!("{} B", n(f.bytes.len())));
                caption(
                    ui,
                    tr(
                        "Send this experimental ZHS file to the machine? Check the design before sewing.",
                    ),
                );
                ui.horizontal(|ui| {
                    if primary(ui, tr("Send")).clicked() {
                        let hw = &mut self.rehearsal.hardware;
                        let f = hw.reviewed.as_ref().unwrap();
                        hw.run(Request::Send(
                            hw.chosen.clone().unwrap(),
                            hw.device.clone().unwrap(),
                            f.hoop,
                            f.bytes.clone(),
                        ));
                    } else if ui.button(tr("Back")).clicked() {
                        self.rehearsal.hardware.reviewed = None;
                    }
                });
                if self.rehearsal.hardware.busy() {
                    ui.ctx().request_repaint();
                }
                return;
            } else if mismatch {
                ui.colored_label(p.warning, tr("Choose a hoop for this machine."));
            } else {
                let problem = self
                    .rehearsal_profile()
                    .and_then(|profile| self.rehearsal_problem(profile));
                if Self::send_form(
                    ui,
                    false,
                    problem.as_deref(),
                    &mut self.rehearsal.centered,
                    None,
                ) {
                    match self.review_zhs() {
                        Ok(f) => {
                            self.rehearsal.generation =
                                self.rehearsal.generation.wrapping_add(1) | (1 << 63);
                            self.preview_mesh.take();
                            self.rehearsal.hardware.reviewed = Some(f);
                            self.rehearsal.hardware.error = None;
                        }
                        Err(e) => self.rehearsal.hardware.error = Some(e.to_string()),
                    }
                }
            }
        } else {
            if hw.candidates.is_empty() {
                let still = hw.looking_since.is_some_and(crate::wlan::still_looking);
                if crate::wlan::discovery_row(ui, false, still) {
                    hw.start_search();
                    ui.ctx().request_repaint();
                }
                return;
            }
            let mut selected = None;
            for c in &hw.candidates {
                if crate::wlan::candidate_row(ui, &c.name(), &c.address().to_string(), c.version())
                {
                    selected = Some(c.clone());
                }
            }
            if let Some(client) = selected {
                hw.chosen = Some(client.clone());
                hw.run(Request::Inspect(client));
                ui.ctx().request_repaint();
                return;
            }
        }
        // Keep the retry for the current step next to the problem.
        // Other connection actions live in the same menu as on Skitch.
        let hw = &mut self.rehearsal.hardware;
        if let Some(d) = &hw.device {
            if (hw.stored
                || !d.ready((
                    self.ed.doc.settings.hoop.0 as u16,
                    self.ed.doc.settings.hoop.1 as u16,
                )))
                && ui.button(tr("Refresh")).clicked()
            {
                hw.refresh();
            }
        }
        if hw.busy() {
            ui.ctx().request_repaint();
        }
    }
}
