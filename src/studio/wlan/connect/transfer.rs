//! A receipt is tied to one upload. Only read requests are retried automatically.
mod pack;
use super::*;
use zigzag::cloud::fonts::sha256_hex;

// Remember only confirmed deliveries. A source is a specific saved document
// (also when sent from Browse), or a tab for the life of this session.
#[derive(Clone, Debug)]
struct Delivery {
    path: String,
    digest: String,
}

#[derive(Clone, Debug)]
enum Origin {
    Saved(PathBuf),
    Tab(String),
}

static TABS: std::sync::LazyLock<Mutex<std::collections::HashMap<String, Delivery>>> =
    std::sync::LazyLock::new(Mutex::default);

impl Origin {
    fn previous(&self) -> Option<Delivery> {
        match self {
            Self::Saved(path) => {
                let entry: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
                Some(Delivery {
                    path: entry["path"].as_str()?.into(),
                    digest: entry["digest"].as_str()?.into(),
                })
            }
            Self::Tab(key) => TABS.lock().ok()?.get(key).cloned(),
        }
    }

    fn remember(&self, sent: Delivery) {
        match self {
            Self::Saved(path) => {
                if let Some(dir) = path.parent()
                    && std::fs::create_dir_all(dir).is_ok()
                {
                    let data = json!({"path":sent.path, "digest":sent.digest});
                    let _ = zigzag::safe_write::write(path, data.to_string().as_bytes());
                }
            }
            Self::Tab(key) => {
                if let Ok(mut tabs) = TABS.lock() {
                    tabs.insert(key.clone(), sent);
                }
            }
        }
    }
}

#[derive(Clone, Default, Debug)]
pub(in crate::wlan) struct Report {
    path: String,
    origin: Option<Origin>,
    digest: String,
    size: usize,
    job: Option<String>,
    stage: &'static str,
    code: String,
    attempt: usize,
    retries: usize,
    elapsed: Duration,
    // Once an upload might have been accepted, only check that job until a
    // definitive answer arrives. Never turn a timeout into another upload.
    checking: bool,
    result: Option<Result<String, String>>,
    /// The design itself is on the stick: only `beside` may be left.
    saved: bool,
    beside: Option<Beside>,
}

/// A file that goes next to the design under the same name (BERNINA's
/// `.inf` thread colors), with a receipt of its own.
#[derive(Clone, Debug)]
struct Beside {
    ext: &'static str,
    bytes: Arc<[u8]>,
    report: Box<Report>,
}

impl Beside {
    fn path(&self, design: &str) -> String {
        std::path::Path::new(design)
            .with_extension(self.ext)
            .to_string_lossy()
            .replace('\\', "/")
    }

    // The design goes first. Don't replace it if the stick would then
    // refuse the colors, leaving the new stitches with someone else's INF.
    fn can_follow(&self, design: &str, files: &[Value]) -> bool {
        let path = self.path(design);
        let Some(file) = files.iter().find(|f| {
            f["path"]
                .as_str()
                .is_some_and(|p| p.trim_start_matches('/').eq_ignore_ascii_case(&path))
        }) else {
            return true;
        };
        self.report
            .origin
            .as_ref()
            .and_then(Origin::previous)
            .is_some_and(|old| {
                old.path == path
                    && old.digest.len() == 64
                    && old.digest.bytes().all(|b| b.is_ascii_hexdigit())
                    && file["sha256"] == old.digest
            })
    }
}

// Allow time for a missed 25 s inbox poll, reconnect, download and drive hand-off.
// Back off for a queued job. This wait never posts the design a second time.
fn receipt_delay(elapsed: Duration) -> Option<Duration> {
    match elapsed.as_secs() {
        0..=9 => Some(Duration::from_secs(1)),
        10..=34 => Some(Duration::from_secs(2)),
        35..=119 => Some(Duration::from_secs(3)),
        _ => None,
    }
}

fn stopped() -> String {
    tr("Stopped").into()
}

fn unconfirmed() -> String {
    tr("Delivery unconfirmed. Check the stick before sending again.").into()
}

pub(super) fn safe_code(value: &str) -> &str {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        "unknown"
    } else {
        value
    }
}

/// Lives only for one queue run on one stick. Only guarded firmware can
/// safely use a snapshot while other clients may also be editing the drive.
pub(in crate::wlan) struct SendSession<'a> {
    login: &'a Login,
    id: &'a str,
    api: Option<Api>,
    listing: Option<Value>,
}

impl<'a> SendSession<'a> {
    pub(in crate::wlan) fn new(login: &'a Login, id: &'a str) -> Self {
        Self {
            login,
            id,
            api: None,
            listing: None,
        }
    }
}

impl Report {
    /// Send `files` after the design. Kept through a retry, with what the
    /// stick has said of them so far.
    pub(in crate::wlan) fn beside(&mut self, files: Vec<(&'static str, Vec<u8>)>) {
        if self.beside.is_none() && !self.checking
            && let Some((ext, bytes)) = files.into_iter().next()
        {
            let origin = self.origin.as_ref().map(|o| match o {
                Origin::Saved(path) => Origin::Saved(path.with_extension(format!("{ext}.json"))),
                Origin::Tab(key) => Origin::Tab(format!("{key}/{ext}")),
            });
            let report = Box::new(Report { origin, ..Default::default() });
            self.beside = Some(Beside { ext, bytes: bytes.into(), report });
        }
    }

    /// The file being sent, or that was sent last.
    fn current(&self) -> &Report {
        match &self.beside {
            Some(b) if self.saved => &b.report,
            _ => self,
        }
    }

    pub(in crate::wlan) fn bind(
        &mut self,
        id: &str,
        ext: &str,
        file: Option<&std::path::Path>,
        tab: u32,
    ) {
        if self.origin.is_some() || self.checking {
            return;
        }
        self.origin = match file {
            Some(path) => {
                let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
                let mut key = format!("{id}/{ext}/").into_bytes();
                key.extend_from_slice(path.as_os_str().as_encoded_bytes());
                (!cfg!(test))
                    .then(|| crate::dock::config_file("connect-sent"))
                    .flatten()
                    .map(|dir| Origin::Saved(dir.join(format!("{}.json", sha256_hex(&key)))))
            }
            None => Some(Origin::Tab(format!("{id}/{ext}/{tab}"))),
        };
    }

    // A rename keeps the same asset. Distinct designs with the same title
    // must never acquire each other's overwrite receipts.
    pub(in crate::wlan) fn bind_cloud(&mut self, id: &str, ext: &str, asset: &str) {
        if self.origin.is_none() && !self.checking && !cfg!(test) {
            let key = sha256_hex(format!("cloud/{id}/{ext}/{asset}").as_bytes());
            self.origin = crate::dock::config_file("connect-sent")
                .map(|dir| Origin::Saved(dir.join(format!("{key}.json"))));
        }
    }

    fn write_guard(&mut self, listing: &Value, stem: &str, ext: &str) -> Result<String, String> {
        let files = listing["files"].as_array().ok_or_else(bad_reply)?;
        let guarded = listing["guardedWrites"].as_bool() == Some(true);
        // The firmware checks this digest with the volume locked. Size or a
        // matching name alone can never authorize replacing an existing file.
        let mut before = "absent".to_owned();
        if guarded
            && let Some(old) = self.origin.as_ref().and_then(Origin::previous)
            && old.digest.len() == 64
            && old.digest.bytes().all(|b| b.is_ascii_hexdigit())
            && files.iter().any(|f| {
                f["path"]
                    .as_str()
                    .is_some_and(|p| p.trim_start_matches('/').eq_ignore_ascii_case(&old.path))
            })
            && (self.path.is_empty() || self.path == old.path)
            && self.beside.as_ref().is_none_or(|b| b.can_follow(&old.path, files))
        {
            self.path = old.path;
            before = old.digest;
        } else if self.path.is_empty() || self.beside.is_some() {
            self.path = file_path(stem, ext, self.beside.as_ref().map(|b| b.ext), files)?;
        } else if self.on_stick(listing)? {
            return Err(self.failure("exists"));
        }
        Ok(before)
    }

    fn prepare_write(
        &mut self,
        listing: &Value,
        stem: &str,
        ext: &str,
    ) -> Result<(String, String), String> {
        let before = self.write_guard(listing, stem, ext)?;
        let guarded = listing["guardedWrites"] == true;
        let query = format!("path={}", cloud::encode(&self.path));
        if guarded {
            Ok(("PUT".into(), format!("{query}&if_sha256={before}")))
        } else {
            Ok(("POST".into(), query))
        }
    }

    fn failure(&mut self, code: &str) -> String {
        self.code = safe_code(code).to_owned();
        match code {
            "full" => tr("The stick is full. Free up space and try again.").into(),
            "too_big" => tr("Too big to be a machine file.").into(),
            "exists" => tr!(
                "The stick already has {file}. Check it before sending again.",
                file = self.path
            ),
            "offline" => tr("Not connected to the machine.").into(),
            "busy" => tr("The machine is not ready.").into(),
            _ => tr!("The stick couldn't save {file}.", file = self.path),
        }
    }

    fn receipt(&mut self, detail: &Value) -> Result<bool, String> {
        let Some(id) = &self.job else {
            return Err(unconfirmed());
        };
        let Some(job) = detail["jobs"]
            .as_array()
            .ok_or_else(unconfirmed)?
            .iter()
            .find(|j| j["id"] == *id)
        else {
            self.code = "missing_receipt".into();
            return Ok(false);
        };
        if job["path"] != self.path || job["size"] != self.size {
            self.code = "receipt_mismatch".into();
            return Err(unconfirmed());
        }
        match job["state"].as_str() {
            Some("done") => {
                self.checking = false;
                self.code = "done".into();
                if let Some(origin) = &self.origin
                    && !self.digest.is_empty()
                {
                    origin.remember(Delivery {
                        path: self.path.clone(),
                        digest: self.digest.clone(),
                    });
                }
                Ok(true)
            }
            Some("failed") => {
                let code = job["error"].as_str().unwrap_or("failed");
                self.stage = if code.starts_with("download_") {
                    "download"
                } else if code.starts_with("storage_") {
                    "storage"
                } else {
                    "device"
                };
                self.checking = false;
                Err(self.failure(code))
            }
            Some(state @ ("queued" | "staged")) => {
                self.code = state.to_owned();
                Ok(false)
            }
            _ => {
                self.code = "invalid_receipt".into();
                Err(unconfirmed())
            }
        }
    }

    fn read(&mut self, api: &Api, url: &str, stop: &SendStop) -> Result<Value, String> {
        for n in 0..=2 {
            if stop.requested() {
                return Err(if self.checking {
                    unconfirmed()
                } else {
                    stopped()
                });
            }
            match api.call("GET", url, None, &[]) {
                Ok(value) => return Ok(value),
                Err(e) if n < 2 && matches!(e.status, 0 | 408 | 502..=504) => {
                    self.retries += 1;
                    std::thread::sleep(Duration::from_millis(300 << n));
                }
                Err(e) => {
                    self.code = format!("HTTP {} {}", e.status, safe_code(&e.code));
                    return Err(if self.checking {
                        unconfirmed()
                    } else {
                        e.say()
                    });
                }
            }
        }
        unreachable!()
    }

    pub(in crate::wlan) fn send(
        &mut self,
        login: &Login,
        id: &str,
        stem: &str,
        ext: &str,
        bytes: &[u8],
        stop: &SendStop,
    ) -> Result<String, String> {
        self.send_in(
            &mut SendSession::new(login, id),
            stem,
            ext,
            bytes,
            stop,
            || {},
        )
    }

    pub(in crate::wlan) fn send_in(
        &mut self,
        session: &mut SendSession<'_>,
        stem: &str,
        ext: &str,
        bytes: &[u8],
        stop: &SendStop,
        queued: impl FnOnce(),
    ) -> Result<String, String> {
        if !self.saved {
            let sent = self.send_one(session, stem, ext, bytes, stop, queued);
            self.saved = sent.is_ok() && self.beside.is_some();
            if sent.is_err() || self.beside.is_none() {
                return sent;
            }
        }
        let path = self.path.clone();
        let Some(b) = &mut self.beside else {
            return Ok(path);
        };
        if b.report.path.is_empty() {
            b.report.path = b.path(&path);
        }
        let sent = b.report.send_one(session, stem, b.ext, &b.bytes, stop, || {});
        let result = sent.map(|_| path);
        self.result = Some(result.clone());
        result
    }

    fn send_one(
        &mut self,
        session: &mut SendSession<'_>,
        stem: &str,
        ext: &str,
        bytes: &[u8],
        stop: &SendStop,
        queued: impl FnOnce(),
    ) -> Result<String, String> {
        let start = Instant::now();
        self.retries = 0;
        if !self.checking {
            self.attempt += 1;
            self.size = bytes.len();
            self.digest = sha256_hex(bytes);
            self.job = None;
        }
        let result = self.run(session, stem, ext, bytes, stop, queued);
        if result.is_err() {
            session.api = None;
            session.listing = None;
        }
        if self.path.is_empty() {
            // Keep a readable file name in diagnostics even if sign-in failed.
            self.path = file_path(stem, ext, None, &[]).unwrap_or_default();
        }
        self.elapsed = start.elapsed();
        self.result = Some(result.clone());
        result
    }

    fn upload_error(&mut self, e: &cloud::Refused) -> String {
        self.code = format!("HTTP {} {}", e.status, safe_code(&e.code));
        if (400..500).contains(&e.status) && e.status != 408 {
            self.checking = false;
            if e.status == 409 && e.code == "busy" {
                self.failure("busy")
            } else {
                e.say()
            }
        } else {
            unconfirmed()
        }
    }

    fn run(
        &mut self,
        session: &mut SendSession<'_>,
        stem: &str,
        ext: &str,
        bytes: &[u8],
        stop: &SendStop,
        queued: impl FnOnce(),
    ) -> Result<String, String> {
        self.stage = "session";
        self.code = "sign_in".into();
        if session.api.is_none() {
            let login = session.login;
            session.api = Some(cloud::account::session(&login.base, &login.device)?);
        }
        let api = session.api.as_ref().unwrap();
        let device = format!("{DEVICES}/{}", session.id);
        if self.checking {
            self.stage = "receipt";
            self.code = "no_job_id".into();
            if self.job.is_none() {
                // A lost upload response has no job ID. A listing can warn about
                // a duplicate, but absence alone cannot prove it wasn't queued.
                let listing = self.read(api, &format!("{device}/files"), stop)?;
                if self.on_stick(&listing)? {
                    return Err(self.failure("exists"));
                }
                return Err(unconfirmed());
            }
            let detail = self.read(api, &device, stop)?;
            return if self.receipt(&detail)? {
                Ok(self.path.clone())
            } else {
                Err(unconfirmed())
            };
        }

        self.stage = "file list";
        self.code = "invalid_listing".into();
        let listing = match session.listing.take() {
            Some(listing) => listing,
            None => self.read(api, &format!("{device}/files"), stop)?,
        };
        if pack::supported(&listing) && !stop.requested() {
            let guard = self.write_guard(&listing, stem, ext)?;
            if let Some((header, gzip)) = pack::single(&listing, self, &guard, bytes) {
                self.result = None;
                let outcome = pack::upload(
                    api,
                    &device,
                    std::slice::from_mut(self),
                    &header,
                    &gzip,
                    stop,
                    queued,
                );
                let result = self
                    .result
                    .take()
                    .unwrap_or_else(|| Err(outcome.err().unwrap_or_else(unconfirmed)));
                if result.is_ok() {
                    session.listing = self.confirmed_listing(listing);
                }
                return result;
            }
        }
        let (method, query) = self.prepare_write(&listing, stem, ext)?;
        if stop.requested() {
            return Err(stopped());
        }
        self.stage = "upload";
        self.code = "no_job_id".into();
        self.checking = true;
        let response = api
            .call(
                &method,
                &format!("{device}/files?{query}&if_idle=1"),
                Some(("application/octet-stream", bytes)),
                &[],
            )
            .map_err(|e| self.upload_error(&e))?;
        let id = response["job"]["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(unconfirmed)?;
        self.job = Some(id.to_owned());
        self.stage = "receipt";
        self.code = "queued".into();
        queued();
        let start = Instant::now();
        while let Some(delay) = receipt_delay(start.elapsed()) {
            if stop.requested() {
                break;
            }
            std::thread::sleep(if cfg!(test) {
                Duration::from_millis(5)
            } else {
                delay
            });
            let detail = self.read(api, &device, stop)?;
            if self.receipt(&detail)? {
                session.listing = self.confirmed_listing(listing);
                return Ok(self.path.clone());
            }
        }
        Err(unconfirmed())
    }

    // Only names are used for planning. A stale snapshot can't authorize
    // a write, since the stick checks the guard with the volume locked.
    // If the snapshot is unusable, re-list without losing a valid receipt.
    fn confirmed_listing(&self, mut listing: Value) -> Option<Value> {
        if listing["guardedWrites"] != true {
            return None;
        }
        if !self.on_stick(&listing).ok()? {
            listing["files"]
                .as_array_mut()?
                .push(json!({"path": self.path}));
        }
        Some(listing)
    }

    fn on_stick(&self, listing: &Value) -> Result<bool, String> {
        for file in listing["files"].as_array().ok_or_else(bad_reply)? {
            if file["path"]
                .as_str()
                .ok_or_else(bad_reply)?
                .trim_start_matches('/')
                .eq_ignore_ascii_case(&self.path)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[derive(Clone, PartialEq)]
struct SentDocument {
    tab: u32,
    revision: u64,
    plan: u64,
    options: zigzag::formats::ExportOptions,
}

#[derive(Clone, Default)]
pub(in crate::wlan) struct Batch {
    profile: String,
    document: Option<SentDocument>,
    selection: Option<std::sync::Weak<[crate::wlan::queue::Source]>>,
    firmware: Option<String>,
    reports: Vec<Report>,
}

impl Batch {
    pub(in crate::wlan) fn entry(&mut self, index: usize) -> &mut Report {
        if self.reports.len() <= index {
            self.reports.resize_with(index + 1, Report::default);
        }
        &mut self.reports[index]
    }

    pub(in crate::wlan) fn checking(&self) -> bool {
        self.reports.iter().any(|r| r.current().checking)
    }

    /// An old busy refusal is terminal. Only a pending receipt or a
    /// refusal from the group just attempted can block later designs.
    pub(in crate::wlan) fn waiting_for_stick(&self, first: usize, count: usize) -> bool {
        self.reports
            .get(first..)
            .unwrap_or_default()
            .iter()
            .take(count)
            .map(Report::current)
            .any(|r| r.checking || r.code == "busy")
    }

    pub(in crate::wlan) fn preparation_failed(&mut self, index: usize, name: &str, error: &str) {
        *self.entry(index) = Report {
            path: name.to_owned(),
            stage: "prepare",
            code: "source".into(),
            result: Some(Err(error.to_owned())),
            ..Default::default()
        };
    }

    pub(in crate::wlan) fn failed(&self) -> bool {
        self.reports
            .iter()
            .any(|r| matches!(r.result, Some(Err(_))))
    }

    pub(in crate::wlan) fn previous(
        &self,
        index: usize,
        only_check: bool,
    ) -> Option<Result<String, String>> {
        let r = self.reports.get(index);
        if only_check && !r.is_some_and(|r| r.current().checking) {
            return Some(
                r.and_then(|r| r.result.clone())
                    .unwrap_or_else(|| Err(stopped())),
            );
        }
        r?.result.clone().filter(Result::is_ok)
    }

    pub(in crate::wlan) fn show_failure(&self, ui: &mut egui::Ui) -> bool {
        let checking = self.checking();
        let Some(message) = self
            .reports
            .iter()
            .map(Report::current)
            .filter(|r| r.checking == checking)
            .find_map(|r| r.result.as_ref()?.as_ref().err())
        else {
            return false;
        };
        let p = pal_ui(ui);
        let color = if checking { p.warning } else { p.error };
        crate::theme::callout(ui, color, Icon::Warning, message);
        egui::CollapsingHeader::new(tr("Details"))
            .id_salt("connect-debug")
            .show(ui, |ui| {
                let mut text = format!(
                    "ZigZag {} · ZigZag Connect · {} {}\n",
                    env!("CARGO_PKG_VERSION"),
                    tr("Firmware"),
                    self.firmware.as_deref().map(safe_code).unwrap_or("—")
                );
                for r in self
                    .reports
                    .iter()
                    .map(Report::current)
                    .filter(|r| matches!(r.result, Some(Err(_))))
                {
                    use std::fmt::Write;
                    let _ = writeln!(
                        text,
                        "{} · {} B · {:.1} s\nstage={} code={} attempt={} read_retries={}\njob={}",
                        r.path,
                        r.size,
                        r.elapsed.as_secs_f32(),
                        r.stage,
                        r.code,
                        r.attempt,
                        r.retries,
                        r.job.as_deref().map(safe_code).unwrap_or("—")
                    );
                }
                egui::ScrollArea::vertical()
                    .max_height(135.)
                    .show(ui, |ui| diagnostics(ui, text));
            });
        true
    }
}

impl Studio {
    fn connect_document(&self) -> Option<SentDocument> {
        self.wlan.queue.is_none().then(|| SentDocument {
            tab: self.session.rec,
            revision: self.ed.doc.rev(),
            plan: self.ed.plan_generation,
            options: self.ed.doc.settings.export_options(),
        })
    }

    pub(in crate::wlan) fn connect_source_matches(&self, batch: &Batch) -> bool {
        let same_source = match (&batch.selection, &self.wlan.queue) {
            (Some(old), Some(queue)) => old.ptr_eq(&Arc::downgrade(&queue.files)),
            (None, None) => self.plan_is_current() && batch.document == self.connect_document(),
            _ => false,
        };
        same_source && self.send_profile().is_some_and(|p| p.id == batch.profile)
    }

    pub(in crate::wlan) fn connect_batch(&self, snap: &Snap, id: &str) -> Batch {
        if let Some(batch) = &snap.connect_batch
            && self.connect_source_matches(batch)
            && snap
                .sent
                .as_ref()
                .is_some_and(|s| matches!(&s.to, Dest::Stick(target) if target == id))
            && (batch.failed() || self.wlan.queue.as_ref().is_some_and(|q| !q.all_sent()))
        {
            return (**batch).clone();
        }
        Batch {
            profile: self
                .send_profile()
                .map(|p| p.id.clone())
                .unwrap_or_default(),
            document: self.connect_document(),
            selection: self.wlan.queue.as_ref().map(|q| Arc::downgrade(&q.files)),
            firmware: self
                .wlan
                .connect
                .sticks
                .iter()
                .find(|d| d.id == id)
                .and_then(|d| d.firmware.clone()),
            reports: Vec::new(),
        }
    }
}

/// Fetch recent job metadata only when the stick's history is expanded.
/// It remains available after a restart, without saving designs or credentials.
#[derive(Default)]
pub(super) struct History {
    pub(super) open: bool,
    pending: Option<mpsc::Receiver<Result<Vec<Value>, String>>>,
    rows: Option<Result<Vec<Value>, String>>,
    updated: Option<Instant>,
}

impl History {
    fn poll(&mut self, ui: &egui::Ui, stick: &Stick, login: &Login, refresh: bool) {
        if let Some(rx) = &self.pending {
            let reply = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err(bad_reply()),
            };
            self.rows = Some(reply);
            self.updated = Some(Instant::now());
            self.pending = None;
        }
        if !refresh
            && self
                .updated
                .is_some_and(|t| t.elapsed() < Duration::from_secs(15))
        {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let ctx = ui.ctx().clone();
        let url = format!("{DEVICES}/{}", stick.id);
        let base = login.base.clone();
        let device = login.device.clone();
        std::thread::spawn(move || {
            let result = cloud::account::session(&base, &device)
                .and_then(|api| get(&api, &url))
                .and_then(|v| {
                    Ok(v["jobs"]
                        .as_array()
                        .ok_or_else(bad_reply)?
                        .iter()
                        .filter(|j| j["type"] == "send")
                        .take(20)
                        .cloned()
                        .collect())
                });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, stick: &Stick, login: &Login, refresh: bool) {
        let clicked = settings::row(ui, tr("History"), |ui, _| {
            ui.button(tr("View history…")).clicked()
        });
        self.open |= clicked;
        if !self.open {
            return;
        }
        let mut close = false;
        let modal = crate::dialog::show(
            ui.ctx(),
            egui::Id::unique(("connect-history", &stick.id)),
            crate::dialog::Place::Center,
            |ui| {
                let reload = list::header(ui, tr("History"), &stick.name, self.pending.is_none());
                self.poll(ui, stick, login, refresh || clicked || reload);
                match &self.rows {
                    None => {
                        ui.spinner();
                    }
                    Some(Err(e)) => {
                        ui.colored_label(pal_ui(ui).error, e);
                    }
                    Some(Ok(rows)) if rows.is_empty() => {
                        ui.weak(tr("No transfers yet"));
                    }
                    Some(Ok(rows)) => {
                        list::Columns::History.show(ui, |ui| {
                            for (i, job) in rows.iter().enumerate() {
                                history_row(ui, stick, i, job);
                            }
                        });
                    }
                }
                crate::dialog::buttons(ui, |ui| {
                    close = crate::dialog::secondary(ui, tr("Close")).clicked();
                });
            },
        );
        if close || modal.should_close() {
            self.open = false;
        }
    }
}

fn history_row(ui: &mut egui::Ui, stick: &Stick, index: usize, job: &Value) {
    let p = pal_ui(ui);
    let path = job["path"].as_str().unwrap_or("—");
    let state = job["state"].as_str().unwrap_or("unknown");
    let (label, color) = match state {
        "done" => (tr("Sent"), crate::sew::GOOD),
        "failed" => (tr("Failed"), p.error),
        "queued" | "staged" => (tr("Sending"), p.secondary),
        _ => (tr("Unconfirmed"), p.warning),
    };
    let created = job["created"].as_u64().unwrap_or_default();
    let when = cloud::designs::when_text(created, crate::history::now() * 1000);
    let id = safe_code(job["id"].as_str().unwrap_or_default());
    let mut details = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        ui.make_persistent_id(("transfer-details", &stick.id, id)),
        false,
    );
    let row = list::Row::Transfer {
        open: details.is_open(),
        status: label,
        color,
    };
    if row.show(ui, index, path, &when) {
        details.toggle(ui);
    }
    details.show_body_unindented(ui, |ui| {
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.;
                if !matches!(state, "done" | "failed" | "queued" | "staged") {
                    ui.colored_label(
                        color,
                        tr("Delivery unconfirmed. Check the stick before sending again."),
                    );
                }
                let bytes = job["size"].as_u64().unwrap_or_default();
                let reason = safe_code(job["error"].as_str().unwrap_or(state));
                let ms = job["finished"]
                    .as_u64()
                    .unwrap_or(created)
                    .saturating_sub(created);
                let fw = stick.firmware.as_deref().map(safe_code).unwrap_or("—");
                let info = format!(
                    "ZigZag Connect · {path} · {bytes} B\njob={id}\nstate={} code={reason} \
             created_ms={created} elapsed_ms={ms} current_firmware={fw}",
                    safe_code(state)
                );
                diagnostics(ui, info);
            });
    });
}

pub(super) fn diagnostics(ui: &mut egui::Ui, text: String) {
    ui.add(
        egui::Label::new(egui::RichText::new(&text).monospace().size(11.))
            .wrap()
            .selectable(true),
    );
    if ui.button(tr("Copy diagnostics")).clicked() {
        ui.ctx().copy_text(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending() -> Report {
        Report {
            path: "Badge.pes".into(),
            size: 4,
            checking: true,
            job: Some("j".into()),
            attempt: 1,
            ..Default::default()
        }
    }

    #[test]
    fn colors_and_design_need_one_available_name_before_upload() {
        for guarded in [false, true] {
            let listing = json!({"guardedWrites":guarded,"files":[
                {"path":"/BADGE.InF"}, {"path":"Badge-2.exp"}, {"path":"Badge-3.INF"}
            ]});
            let mut r = Report::default();
            r.beside(vec![("inf", b"thread".to_vec())]);
            assert_eq!(r.write_guard(&listing, "Badge", "exp").unwrap(), "absent");
            assert_eq!(r.path, "Badge-4.exp");
            assert_eq!(r.beside.unwrap().path(&r.path), "Badge-4.inf");
        }
    }

    #[test]
    fn replacing_a_design_checks_the_color_receipt_first() {
        let mut r = Report::default();
        r.bind("paired", "exp", None, 994);
        r.beside(vec![("inf", b"color".to_vec())]);
        let digest = sha256_hex(b"design");
        let colors = sha256_hex(b"colors");
        let mut listing = json!({"guardedWrites":true,"files":[
            {"path":"Badge.exp","sha256":digest}, {"path":"/BADGE.INF","sha256":colors}
        ]});
        r.origin.as_ref().unwrap().remember(Delivery {
            path: "Badge.exp".into(),
            digest: digest.clone(),
        });
        let choose = |listing: &Value| {
            let mut next = r.clone();
            let guard = next.write_guard(listing, "Badge", "exp").unwrap();
            (next.path, guard)
        };
        let fresh = ("Badge-2.exp".to_string(), "absent".to_string());
        assert_eq!(choose(&listing), fresh);
        r.beside
            .as_ref()
            .unwrap()
            .report
            .origin
            .as_ref()
            .unwrap()
            .remember(Delivery {
                path: "Badge.inf".into(),
                digest: colors,
            });
        assert_eq!(choose(&listing), ("Badge.exp".to_string(), digest));
        listing["files"][1]["sha256"] = json!(sha256_hex(b"another design"));
        assert_eq!(choose(&listing), fresh);
        listing["files"][1]["sha256"] = Value::Null;
        assert_eq!(choose(&listing), fresh);
    }

    #[test]
    fn repeat_sends_require_a_confirmed_receipt_and_a_guarded_device() {
        let mut r = pending();
        r.origin = Some(Origin::Tab("unit-a/pes/999".into()));
        r.digest = sha256_hex(b"file");
        let listed = json!({"guardedWrites":true,"files":[{"path":"/BADGE.PES","size":4}]});
        let resend = |r: &Report, listing: &Value| {
            let mut next = Report {
                origin: r.origin.clone(),
                ..Default::default()
            };
            next.prepare_write(listing, "Badge", "pes").unwrap()
        };
        let new = ("PUT".into(), "path=Badge-2.pes&if_sha256=absent".into());
        assert_eq!(resend(&r, &listed), new);
        assert!(
            r.receipt(&json!({"jobs":[{"id":"j","state":"done","path":"Badge.pes","size":4}]}))
                .unwrap()
        );
        assert_eq!(
            resend(&r, &listed),
            (
                "PUT".into(),
                format!("path=Badge.pes&if_sha256={}", r.digest)
            )
        );
        assert_eq!(
            resend(&r, &json!({"files":listed["files"]})),
            ("POST".into(), "path=Badge-2.pes".into())
        );
        assert_eq!(
            resend(&r, &json!({"guardedWrites":true,"files":[]})),
            ("PUT".into(), "path=Badge.pes&if_sha256=absent".into())
        );
        let mut other = Report::default();
        other.bind("unit-b", "pes", None, 999);
        assert_eq!(resend(&other, &listed), new);
    }

    #[test]
    fn only_reuse_guarded_listings_and_reserve_confirmed_names_once() {
        let report = Report {
            path: "Flower.pes".into(),
            ..Default::default()
        };
        assert!(report.confirmed_listing(json!({"files":[]})).is_none());
        assert!(
            report
                .confirmed_listing(json!({"guardedWrites":true}))
                .is_none()
        );
        let listing = json!({"guardedWrites":true, "files":[{"path":"/FLOWER.PES"}]});
        assert_eq!(report.confirmed_listing(listing.clone()), Some(listing));
    }

    #[test]
    fn only_the_exact_job_can_confirm_a_send_or_permit_retry() {
        let mut r = pending();
        for state in ["queued", "staged"] {
            assert!(
                !r.receipt(&json!({"jobs":[{"id":"j","state":state,"path":"Badge.pes","size":4}]}))
                    .unwrap()
            );
        }
        assert!(
            !r.receipt(&json!({"jobs":[{"id":"other","state":"done"}]}))
                .unwrap()
        );
        assert!(
            r.receipt(&json!({"jobs":[{"id":"j","state":"done","path":"Badge.pes","size":3}]}))
                .is_err()
        );
        assert!(r.checking);
        let detail = json!({"jobs":[{"id":"j","state":"failed","error":"full","path":"Badge.pes","size":4}]});
        assert!(r.receipt(&detail).unwrap_err().contains("full"));
        assert!(!r.checking);
        assert_eq!(safe_code("an unexpected server message"), "unknown");
        assert!(
            r.on_stick(&json!({"files":[{"path":"/BADGE.PES"}]}))
                .unwrap()
        );
        assert!(r.on_stick(&json!({"files":[null]})).is_err());
    }

    #[test]
    fn delayed_queued_receipt_stays_bound_to_the_original_job() {
        let mut r = pending();
        let job = |state| json!({"jobs":[{"id":"j","state":state,"path":"Badge.pes","size":4}]});
        for seconds in [1, 25, 35, 38] {
            assert!(receipt_delay(Duration::from_secs(seconds)).is_some());
            assert!(!r.receipt(&job("queued")).unwrap());
            assert!(r.checking);
        }
        assert!(r.receipt(&job("done")).unwrap());
        assert_eq!(r.attempt, 1);
        assert!(!r.checking);
        assert_eq!(receipt_delay(Duration::from_secs(120)), None);
    }

    #[test]
    fn partial_batch_keeps_confirmed_files_and_check_never_posts() {
        let mut b = Batch::default();
        b.entry(0).result = Some(Ok("A.pes".into()));
        b.entry(1).result = Some(Err("failed".into()));
        *b.entry(2) = pending();
        b.entry(2).result = Some(Err(unconfirmed()));
        assert!(b.failed() && b.checking());
        assert!(b.previous(0, true).unwrap().is_ok());
        assert!(b.previous(1, true).unwrap().is_err());
        assert!(b.previous(2, true).is_none());
        assert!(b.previous(3, true).unwrap().is_err());
        assert!(b.previous(0, false).unwrap().is_ok());
        assert!(b.previous(1, false).is_none());
    }

    #[test]
    fn connect_feedback_follows_the_button_and_the_document() {
        use egui_kittest::kittest::Queryable;
        let (mut h, _) = crate::wlan::tests::studio("brother-4x4");
        let s = h.state_mut();
        s.account.file().account = Some(crate::account::Account {
            email: "alex@example.com".into(),
            device: "test".into(),
        });
        s.account.base = Some("http://127.0.0.1:0".into());
        s.wlan.open = true;
        s.wlan.sim_drives = Some(SimDrives::new());
        let panel = &mut s.wlan.connect;
        panel.email = "alex@example.com".into();
        panel.refresh = Some(Instant::now() + Duration::from_secs(60));
        panel.assign("unit", "brother-4x4");
        panel.sticks.push(Stick {
            id: "unit".into(),
            name: "Workshop".into(),
            online: true,
            firmware: Some("0.2.6".into()),
            ..Default::default()
        });
        let mut batch = s.connect_batch(&s.wlan.snapshot(), "unit");
        let mut r = pending();
        r.checking = false;
        let msg = r.failure("failed");
        r.result = Some(Err(msg.clone()));
        *batch.entry(0) = r;
        let shared = s.wlan.shared.clone();
        {
            let mut snap = shared.lock().unwrap();
            snap.sent = Some(Sent {
                finished: Instant::now(),
                to: Dest::Stick("unit".into()),
                label: "Workshop".into(),
                name: "Badge.pes".into(),
                result: Ok(Some("Badge.pes".into())),
            });
        }
        h.run_steps(5);
        assert!(h.query_by_label_contains("Sent to Workshop").is_none());
        h.get_by_label("PES");
        let sent = h.get_by_label("Sent").rect();
        assert!(h.query_by_label("Send Again").is_none());
        h.get_by_label("Sent").click();
        h.run_steps(3);
        assert!(shared.lock().unwrap().sending.is_none());
        assert!(h.state().wlan.connect.error.is_none());
        shared.lock().unwrap().sent.as_mut().unwrap().finished -= Duration::from_secs(4);
        h.run_steps(3);
        assert_eq!(h.get_by_label("Send Design").rect(), sent);
        {
            let mut snap = shared.lock().unwrap();
            snap.sent.as_mut().unwrap().result = Err(msg);
            snap.connect_batch = Some(Arc::new(batch.clone()));
        }
        h.run_steps(5);
        let retry = h.get_by_label("Try Again").rect();
        assert!(h.get_by_label_contains("couldn't save").rect().top() > retry.bottom());
        h.get_by_label("Details").click();
        h.run_steps(6);
        h.get_by_label("Copy diagnostics");
        batch.entry(0).checking = true;
        batch.entry(0).result = Some(Err(unconfirmed()));
        shared.lock().unwrap().connect_batch = Some(Arc::new(batch));
        h.run_steps(4);
        h.get_by_label("Check Again");
        assert!(h.query_by_label("Try Again").is_none());
        let rec = h.state().session.rec;
        h.state_mut().session.rec = rec + 1;
        h.run_steps(3);
        assert!(h.query_by_label("Check Again").is_none());
        h.state_mut().session.rec = rec;
        h.run_steps(3);
        h.get_by_label("Check Again");
        h.state_mut().choose_machine(Some("brother-5x7"));
        h.run_steps(4);
        assert!(h.query_by_label("Check Again").is_none());
    }

    #[test]
    fn history_uses_the_full_width_and_keeps_actions_visible_when_scrolling() {
        use egui_kittest::kittest::Queryable;
        let stick = Stick {
            id: "desk".into(),
            name: "Workroom".into(),
            online: true,
            ..Default::default()
        };
        let login = Login {
            base: "http://127.0.0.1:0".into(),
            device: "sample".into(),
        };
        let created = crate::history::now() * 1000;
        let rows = (1..=20).map(|i| json!({"id":format!("job-{i}"),"path":format!("Design-{i}.pes"),"state":"done","created":created})).collect();
        let mut history = History {
            open: true,
            rows: Some(Ok(rows)),
            updated: Some(Instant::now()),
            ..Default::default()
        };
        let mut h =
            egui_kittest::Harness::new_ui(move |ui| history.show(ui, &stick, &login, false));
        h.run_steps(5);
        let refresh = h.get_by_label("Refresh").rect();
        let close = h.get_by_label("Close").rect();
        let first = h.get_by_label("Design-1.pes · Sent · just now").rect();
        assert!(first.width() >= 400.);
        assert!(first.top() > refresh.bottom());
        let last = "Design-20.pes · Sent · just now";
        h.get_by_label(last).scroll_to_me();
        h.run_steps(20);
        let end = h.get_by_label(last).rect();
        assert!(end.bottom() < close.top() && end.top() >= first.top());
        assert_eq!(refresh, h.get_by_label("Refresh").rect());
        assert_eq!(close, h.get_by_label("Close").rect());
        h.get_by_label(last).click();
        h.run_steps(6);
        h.get_by_label("Copy diagnostics");
    }

    #[test]
    fn previous_failures_have_diagnostics_without_reupload_controls() {
        use egui_kittest::kittest::Queryable;
        let stick = Stick {
            id: "unit".into(),
            name: "Desk".into(),
            firmware: Some("0.2.6".into()),
            online: true,
            ..Default::default()
        };
        let job = json!({"id":"job-one","type":"send","created":crate::history::now()*1000,
            "state":"failed","error":"failed","path":"Badge.pes","size":21289});
        let mut h = egui_kittest::Harness::new_ui(|ui| history_row(ui, &stick, 0, &job));
        h.run_steps(2);
        h.get_by_label("Badge.pes · Failed · just now").click();
        h.run_steps(6);
        h.get_by_label("Copy diagnostics");
        assert!(h.query_by_label("Try Again").is_none());
    }

    #[test]
    fn loopback_confirmed_file_survives_reopen_and_updates_in_place() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let login = Login {
            base: format!("http://{}", server.server_addr().to_ip().unwrap()),
            device: "local".into(),
        };
        let worker = std::thread::spawn(move || {
            let files = "/v1/connect/devices/unit/files";
            let stick = "/v1/connect/devices/unit";
            for (job, bytes, before) in [
                ("one", b"file", "absent".to_string()),
                ("two", b"edit", sha256_hex(b"file")),
            ] {
                let mut names = vec![json!({"path":"Badge.pes","size":4})];
                if job == "two" {
                    names.push(json!({"path":"Badge-2.pes","size":4}));
                }
                let url = format!("{files}?path=Badge-2.pes&if_sha256={before}&if_idle=1");
                for (method, route, reply) in [
                    ("POST", "/v1/session", json!({"token":"test"})),
                    ("GET", files, json!({"files":names,"guardedWrites":true})),
                    ("PUT", url.as_str(), json!({"job":{"id":job}})),
                    (
                        "GET",
                        stick,
                        json!({"jobs":[{"id":job,"state":"done","path":"Badge-2.pes","size":4}]}),
                    ),
                ] {
                    let mut req = server
                        .recv_timeout(Duration::from_secs(6))
                        .unwrap()
                        .unwrap();
                    assert_eq!((req.method().as_str(), req.url()), (method, route));
                    let mut body = Vec::new();
                    req.as_reader().read_to_end(&mut body).unwrap();
                    if method == "PUT" {
                        assert_eq!(body, bytes);
                    }
                    req.respond(tiny_http::Response::from_string(reply.to_string()))
                        .unwrap();
                }
            }
        });
        let path = std::env::temp_dir().join(format!(
            "zz-receipt-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        for bytes in [b"file", b"edit"] {
            let mut report = Report {
                origin: Some(Origin::Saved(path.clone())),
                ..Default::default()
            };
            let result = report.send(&login, "unit", "Badge", "pes", bytes, &SendStop::default());
            assert_eq!(result.unwrap(), "Badge-2.pes");
        }
        worker.join().unwrap();
        assert_eq!(
            Origin::Saved(path.clone()).previous().unwrap().digest,
            sha256_hex(b"edit")
        );
        std::fs::remove_file(path).unwrap();
    }

    /// Only what's left is sent again, and the colors follow the design's name.
    #[test]
    fn loopback_colors_follow_the_design() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let login = Login {
            base: format!("http://{}", server.server_addr().to_ip().unwrap()),
            device: "sample".into(),
        };
        let worker = std::thread::spawn(move || {
            let files = "/v1/connect/devices/unit/files";
            let stick = "/v1/connect/devices/unit";
            let exp = format!("{files}?path=Badge-2.exp&if_idle=1");
            let inf = format!("{files}?path=Badge-2.inf&if_idle=1");
            let auth = json!({"token":"test"});
            // A leftover color file alone reserves the stem before the first POST.
            let list = json!({"files":[{"path":"Badge.inf","size":4}]});
            let job = |id: &str, path: &str, size: usize, state: &str| json!({"jobs":[
                {"id":id,"state":state,"path":path,"size":size,"error":"failed"}]});
            for (method, route, body, reply) in [
                ("POST", "/v1/session", None, auth.clone()),
                ("GET", files, None, list.clone()),
                ("POST", exp.as_str(), Some("file"), json!({"job":{"id":"one"}})),
                ("GET", stick, None, job("one", "Badge-2.exp", 4, "done")),
                ("GET", files, None, list.clone()),
                ("POST", inf.as_str(), Some("color"), json!({"job":{"id":"two"}})),
                ("GET", stick, None, job("two", "Badge-2.inf", 5, "failed")),
                ("POST", "/v1/session", None, auth),
                ("GET", files, None, list),
                ("POST", inf.as_str(), Some("color"), json!({"job":{"id":"three"}})),
                ("GET", stick, None, job("three", "Badge-2.inf", 5, "done")),
            ] {
                let mut req = server.recv_timeout(Duration::from_secs(6)).unwrap().unwrap();
                assert_eq!((req.method().as_str(), req.url()), (method, route));
                let mut sent = String::new();
                req.as_reader().read_to_string(&mut sent).unwrap();
                if let Some(body) = body {
                    assert_eq!(sent, body);
                }
                req.respond(tiny_http::Response::from_string(reply.to_string())).unwrap();
            }
        });
        let mut batch = Batch::default();
        let colors = || vec![("inf", b"color".to_vec())];
        let run = |batch: &mut Batch| {
            let r = batch.entry(0);
            r.beside(colors());
            r.send(&login, "unit", "Badge", "exp", b"file", &SendStop::default())
        };
        assert!(run(&mut batch).unwrap_err().contains("Badge-2.inf"));
        assert!(batch.failed() && !batch.checking());
        assert_eq!(run(&mut batch).unwrap(), "Badge-2.exp");
        assert!(!batch.failed());
        worker.join().unwrap();
    }

    #[test]
    fn loopback_failed_retry_and_lost_receipt() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let login = Login {
            base: format!("http://{}", server.server_addr().to_ip().unwrap()),
            device: "sample".into(),
        };
        let worker = std::thread::spawn(move || {
            let auth = json!({"token":"test"});
            let list = json!({"files":[]});
            let post = "/v1/connect/devices/unit/files?path=Badge.pes&if_idle=1";
            let files = "/v1/connect/devices/unit/files";
            let stick = "/v1/connect/devices/unit";
            let job = |id: &str, state: &str| json!({"jobs":[{"id":id,"state":state,"path":"Badge.pes","size":4,"error":"failed"}]});
            for (method, route, status, reply) in [
                ("POST", "/v1/session", 200, auth.clone()),
                ("GET", files, 503, json!({})),
                ("GET", files, 200, list.clone()),
                ("POST", post, 202, json!({"job":{"id":"one"}})),
                ("GET", stick, 200, job("one", "queued")),
                ("GET", stick, 200, job("one", "failed")),
                ("POST", "/v1/session", 200, auth.clone()),
                ("GET", files, 200, json!({"files":[{"path":"/BADGE.PES"}]})),
                ("POST", "/v1/session", 200, auth.clone()),
                ("GET", files, 200, list),
                ("POST", post, 202, json!({"job":{"id":"two"}})),
                ("GET", stick, 503, json!({})),
                ("GET", stick, 503, json!({})),
                ("GET", stick, 503, json!({})),
                ("POST", "/v1/session", 200, auth),
                ("GET", stick, 200, job("two", "done")),
            ] {
                let mut req = server
                    .recv_timeout(Duration::from_secs(6))
                    .unwrap()
                    .unwrap();
                assert_eq!((req.method().as_str(), req.url()), (method, route));
                let mut body = Vec::new();
                req.as_reader().read_to_end(&mut body).unwrap();
                if route == post {
                    assert_eq!(body, b"file");
                }
                req.respond(
                    tiny_http::Response::from_string(reply.to_string()).with_status_code(status),
                )
                .unwrap();
            }
        });
        let mut r = Report::default();
        let mut session = SendSession::new(&login, "unit");
        let mut run = |r: &mut Report| {
            r.send_in(
                &mut session,
                "Badge",
                "pes",
                b"file",
                &SendStop::default(),
                || {},
            )
        };
        assert!(run(&mut r).unwrap_err().contains("Badge.pes"));
        assert_eq!(r.retries, 1);
        assert!(!r.checking);
        assert!(run(&mut r).unwrap_err().contains("already"));
        assert_eq!(run(&mut r).unwrap_err(), unconfirmed());
        assert!(r.checking);
        assert_eq!(r.retries, 2);
        assert_eq!(run(&mut r).unwrap(), "Badge.pes");
        assert!(!r.checking);
        worker.join().unwrap();
    }

    #[test]
    fn stale_receipt_after_stitch_edit() {
        let (mut h, _) = crate::wlan::tests::studio("brother-4x4");
        let s = h.state_mut();
        s.require_plan().unwrap();
        let before = s.fitting_file("pes", None, true).unwrap();
        let mut b = s.connect_batch(&s.wlan.snapshot(), "unit");
        *b.entry(0) = pending();
        b.entry(0).result = Some(Err(unconfirmed()));
        assert!(s.connect_source_matches(&b));
        let min = s.ed.doc.settings.min_stitch_mm;
        s.ed.doc.settings.min_stitch_mm = min + 0.5;
        assert!(!s.connect_source_matches(&b));
        s.ed.doc.settings.min_stitch_mm = min;
        assert!(s.connect_source_matches(&b));
        s.ed.edit(|d| {
            d.shapes[0].params.kind = Some(zigzag::params::Kind::Skip);
            Ok(())
        })
        .unwrap();
        assert!(!s.connect_source_matches(&b));
        s.require_plan().unwrap();
        let after = s.fitting_file("pes", None, true).unwrap();
        assert!(before != after);
        assert!(
            !s.connect_source_matches(&b),
            "a previous receipt still matches a different PES"
        );
    }
}
