//! Share pages at zigzag.diy/share/:id (the server's `storage.ts` › Share
//! page): who can see one, its licence, whether others get the design
//! itself, a proof for a customer, an order's status; the shares this
//! device made (`shares.json`, with the guest secret that can change them,
//! only this user may read it); and the jobs that upload and change them.
//! The window that sets them is each app's.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::{Api, Cred, Refused, Upload, UploadParts};
use crate::{i18n::tr, tr, trn};

/// Who can see a shared design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Anyone with the page's address; search engines list it.
    Public,
    /// Only with a link that stops working after a while.
    Link,
    /// Nobody but its owner: every link stops working.
    Private,
}

impl Access {
    pub fn key(self) -> &'static str {
        match self {
            Access::Public => "public",
            Access::Link => "link",
            Access::Private => "private",
        }
    }
    pub fn from_key(k: &str) -> Option<Access> {
        Some(match k {
            "public" => Access::Public,
            "link" => Access::Link,
            "private" => Access::Private,
            _ => return None,
        })
    }
}

/// A link that lasts "forever": a hundred years, as long as the server
/// lets a link to the share page last (it can still be revoked at once).
pub const FOREVER: u32 = u32::MAX;

/// How long a link lasts, longest first: forever unless chosen otherwise.
/// (0 is an hour.) Its length as the menu has it, and as it reads after
/// "Anyone with the link" (translated where they're shown).
pub const LINK_DAYS: [(u32, &str, &str); 6] = [
    (FOREVER, "Forever", "forever"),
    (365, "1 year", "for 1 year"),
    (30, "1 month", "for 1 month"),
    (7, "1 week", "for 1 week"),
    (1, "1 day", "for 1 day"),
    (0, "1 hour", "for 1 hour"),
];

pub fn link_seconds(days: u32) -> u64 {
    match days {
        0 => 3600,
        FOREVER => 100 * 365 * 86_400,
        d => d as u64 * 86_400,
    }
}

/// The licenses the server takes (`LICENSES` in its `config.ts`): id,
/// name, and what it lets others do. The first is the default. (The names
/// and what they mean are translated where they're shown; the id is what's
/// sent.)
pub const LICENSES: [(&str, &str, &str); 6] = [
    (
        "CC-BY-4.0",
        "CC BY 4.0",
        "Others may sew, change and share it, crediting you.",
    ),
    (
        "CC-BY-SA-4.0",
        "CC BY-SA 4.0",
        "As CC BY, and what they make from it is shared the same way.",
    ),
    ("CC-BY-NC-4.0", "CC BY-NC 4.0", "As CC BY, but not to sell."),
    (
        "CC-BY-NC-SA-4.0",
        "CC BY-NC-SA 4.0",
        "Not to sell, and shared the same way.",
    ),
    (
        "CC0-1.0",
        "CC0 (public domain)",
        "Anyone may do anything with it, no credit needed.",
    ),
    (
        "all-rights-reserved",
        "All rights reserved",
        "Others may look and sew it for themselves, nothing more.",
    ),
];

pub fn license_name(id: &str) -> &str {
    LICENSES.iter().find(|l| l.0 == id).map_or(id, |l| l.1)
}

/// What the person chose in the dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub name: String,
    pub access: Access,
    /// How long a link lasts (`LINK_DAYS`; 0 is an hour).
    pub days: u32,
    pub license: String,
    pub editable: bool,
    /// A customer proof: nothing to download; Approve and Ask for changes.
    pub proof: bool,
}

impl Settings {
    pub fn new(name: &str) -> Settings {
        Settings {
            name: name.to_string(),
            access: Access::Public,
            days: FOREVER,
            license: LICENSES[0].0.into(),
            editable: true,
            proof: false,
        }
    }

    /// A new share's settings: how the last one was shared (`Prefs::share_defaults`).
    pub fn with_defaults(name: &str, d: Option<&Value>) -> Settings {
        let mut s = Settings::new(name);
        let Some(d) = d else { return s };
        if let Some(a) = d["access"]
            .as_str()
            .and_then(Access::from_key)
            .filter(|a| *a != Access::Private)
        {
            s.access = a;
        }
        if let Some(n) = d["days"]
            .as_u64()
            .filter(|n| LINK_DAYS.iter().any(|l| l.0 as u64 == *n))
        {
            s.days = n as u32;
        }
        if let Some(l) = d["license"]
            .as_str()
            .filter(|l| LICENSES.iter().any(|x| x.0 == *l))
        {
            s.license = l.to_string();
        }
        if let Some(e) = d["editable"].as_bool() {
            s.editable = e;
        }
        // (A proof is never public.)
        if d["proof"].as_bool() == Some(true) && s.access == Access::Link {
            s.proof = true;
        }
        s
    }

    /// What's kept as the next share's defaults.
    pub fn defaults(&self) -> Value {
        json!({ "access": self.access.key(), "days": self.days, "license": self.license, "editable": self.editable, "proof": self.proof })
    }
}

/// A design shared from this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The design's id in ZigZag (`chats_id`), what it's remembered by.
    pub design: String,
    /// Its file on the server.
    pub asset: String,
    pub settings: Settings,
    /// The page's address (None while private).
    pub url: Option<String>,
    /// When a link stops working (ms since 1970), for a link.
    pub expires: Option<u64>,
    /// A fingerprint of the design as uploaded: has it changed since?
    pub uploaded: u64,
    /// The server took it down after reports.
    pub hidden: bool,
    /// Shared from an account (its email), not this computer's guest:
    /// only that account can change it.
    pub by: Option<String>,
    /// The file it was shared from, once it has one: a copy of that
    /// file (Save As) is another design, with a page of its own.
    pub file: Option<String>,
    /// A proof's latest answer from the customer, as last heard.
    pub answer: Option<Answer>,
    /// The order's status on its page, as last known (None: none).
    pub status: Option<OrderStatus>,
}

/// An order's statuses (zigzag-server's `STATUSES`, proofs.ts): the key
/// sent, and its name (translated where it's shown).
pub const STATUSES: [(&str, &str); 6] = [
    ("wip", "Work in progress"),
    ("proof", "Proof ready"),
    ("approved", "Approved"),
    ("stitching", "Stitching"),
    ("shipped", "Shipped"),
    ("completed", "Completed"),
];

/// A share's status, as its page shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct OrderStatus {
    /// One of `STATUSES`' keys.
    pub key: String,
    /// A line for the customer (may be empty).
    pub note: String,
    /// When it was set (ms since 1970).
    pub at: u64,
}

impl OrderStatus {
    pub fn read(v: &Value) -> Option<OrderStatus> {
        let key = v["status"].as_str().filter(|k| STATUSES.iter().any(|s| s.0 == *k))?;
        Some(OrderStatus {
            key: key.to_string(),
            note: v["note"].as_str().unwrap_or_default().to_string(),
            at: v["at"].as_u64().unwrap_or(0),
        })
    }

    pub fn json(&self) -> Value {
        json!({ "status": self.key, "note": self.note, "at": self.at })
    }

    /// Its name, as the menu has it.
    pub fn name(key: Option<&str>) -> &'static str {
        key.and_then(|k| STATUSES.iter().find(|s| s.0 == k)).map_or("None", |s| s.1)
    }
}

/// A customer's answer to a proof.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// Approved; else they asked for changes.
    pub approved: bool,
    /// What they'd like changed.
    pub message: String,
    /// When (ms since 1970).
    pub at: u64,
    /// About the design as last uploaded (not an earlier version).
    pub current: bool,
}

impl Answer {
    pub fn read(v: &Value) -> Option<Answer> {
        Some(Answer {
            approved: match v["answer"].as_str()? {
                "approved" => true,
                "changes" => false,
                _ => return None,
            },
            message: v["message"].as_str().unwrap_or_default().to_string(),
            at: v["at"].as_u64()?,
            current: v["current"].as_bool().unwrap_or(true),
        })
    }

    pub fn json(&self) -> Value {
        json!({
            "answer": if self.approved { "approved" } else { "changes" },
            "message": self.message, "at": self.at, "current": self.current,
        })
    }
}

/// `shares.json`: the guest's secret and what it shared.
#[derive(Default, Debug)]
pub struct Store {
    path: Option<PathBuf>,
    pub guest: Option<String>,
    pub shares: Vec<Record>,
    /// Shares in the file that this version can't read (written by a
    /// newer one, say): kept as they are, and written back.
    kept: Vec<Value>,
}

impl Store {
    pub fn at(path: PathBuf) -> Store {
        let text = std::fs::read_to_string(&path).ok();
        let v: Value = text
            .as_deref()
            .and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or(Value::Null);
        // A file that can't be read as one is kept aside, not written
        // over: it has the guest's secret, the only way to its shares.
        if v.is_null() && text.is_some_and(|t| !t.trim().is_empty()) {
            let _ = std::fs::rename(&path, path.with_extension("json.damaged"));
        }
        let s = |r: &Value, k: &str| r[k].as_str().map(String::from);
        let mut kept = Vec::new();
        let shares = v["shares"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let read = (|| Some(Record {
                    design: s(r, "design")?,
                    asset: s(r, "asset")?,
                    settings: Settings {
                        name: s(r, "name").unwrap_or_default(),
                        access: Access::from_key(r["access"].as_str()?)?,
                        days: r["days"]
                            .as_u64()
                            .map_or(FOREVER, |d| d.min(FOREVER as u64) as u32),
                        license: s(r, "license").unwrap_or_else(|| LICENSES[0].0.into()),
                        editable: r["editable"].as_bool().unwrap_or(true),
                        proof: r["proof"].as_bool().unwrap_or(false),
                    },
                    url: s(r, "url"),
                    expires: r["expires"].as_u64(),
                    uploaded: r["uploaded"].as_u64().unwrap_or(0),
                    hidden: r["hidden"].as_bool().unwrap_or(false),
                    by: s(r, "by"),
                    file: s(r, "file"),
                    answer: Answer::read(&r["answer"]),
                    status: OrderStatus::read(&r["status"]),
                }))();
                if read.is_none() {
                    kept.push(r.clone());
                }
                read
            })
            .collect();
        Store {
            guest: s(&v, "guest"),
            shares,
            kept,
            path: Some(path),
        }
    }

    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        let mut shares: Vec<Value> = self
            .shares
            .iter()
            .map(|r| {
                json!({
                    "design": r.design, "asset": r.asset, "name": r.settings.name,
                    "access": r.settings.access.key(), "days": r.settings.days,
                    "license": r.settings.license, "editable": r.settings.editable,
                    "proof": r.settings.proof, "answer": r.answer.as_ref().map(Answer::json),
                    "status": r.status.as_ref().map(OrderStatus::json),
                    "url": r.url, "expires": r.expires, "uploaded": r.uploaded,
                    "hidden": r.hidden, "by": r.by, "file": r.file,
                })
            })
            .collect();
        shares.extend(self.kept.iter().cloned());
        let v = json!({ "guest": self.guest, "shares": shares });
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Only this user may read it: the secret is the guest.
        let _ = super::write_private(
            path,
            &serde_json::to_string_pretty(&v).unwrap_or_default(),
        );
    }

    pub fn find(&self, design: &str) -> Option<&Record> {
        self.shares.iter().find(|r| r.design == design)
    }

    pub fn put(&mut self, r: Record) {
        self.shares.retain(|o| o.design != r.design);
        self.shares.push(r);
    }

    /// The customer proofs `who` shared (None: this device's guest) whose
    /// answer is still worth asking for: (design, its file on the server).
    /// An approval of the design as it is now needs no more asking.
    pub fn proofs_to_ask(&self, who: Option<&str>) -> Vec<(String, String)> {
        self.shares
            .iter()
            .filter(|r| {
                r.settings.proof
                    && r.settings.access == Access::Link
                    && !r.hidden
                    && r.by.as_deref() == who
                    && !r.answer.as_ref().is_some_and(|a| a.approved && a.current)
            })
            .map(|r| (r.design.clone(), r.asset.clone()))
            .collect()
    }

    /// Keep what the server said of proofs ([`Msg::Answers`]): each one's
    /// answer and status. Whether anything changed (the store is then to
    /// be saved), and the newest answer that wasn't known before: (the
    /// design's name, the answer).
    pub fn take_answers(
        &mut self,
        got: Vec<(String, Option<Answer>, Option<OrderStatus>)>,
    ) -> (bool, Option<(String, Answer)>) {
        let mut news = None;
        let mut changed = false;
        for (design, a, st) in got {
            let Some(r) = self.shares.iter_mut().find(|r| r.design == design) else {
                continue;
            };
            if r.status != st {
                r.status = st;
                changed = true;
            }
            if let Some(a) = &a
                && r.answer.as_ref().is_none_or(|b| b.at != a.at)
            {
                if news.as_ref().is_none_or(|(_, prev): &(String, Answer)| a.at >= prev.at) {
                    news = Some((r.settings.name.clone(), a.clone()));
                }
            }
            if r.answer != a {
                r.answer = a;
                changed = true;
            }
        }
        (changed, news)
    }
}


// ── Talking to the server ──────────────────────────────────────────────────

/// What a call to the server said when it refused (or never answered).



/// What a job asks of the server.
pub enum Job {
    /// Share the design (again): upload it when it's new or changed, and
    /// make the server's settings these.
    #[doc(hidden)]
    Share {
        design: String,
        settings: Settings,
        upload: Option<Upload>,
        fingerprint: u64,
        /// Shared before: its record.
        before: Option<Record>,
    },
    /// Like [`Job::Share`], building preview/plan lazily only if an upload is
    /// actually needed (design changed, or old asset returned 404).
    ShareParts {
        design: String,
        settings: Settings,
        parts: UploadParts,
        fingerprint: u64,
        before: Option<Record>,
    },
    /// Take it off the server altogether.
    Delete(Record),
    /// What customers answered these proofs: (design, its file on the server).
    Answers(Vec<(String, String)>),
    /// Set a share's status (a key of `STATUSES`, and a note), or clear it (None).
    Status {
        design: String,
        asset: String,
        status: Option<(String, String)>,
    },
}

/// What a job sends back.
pub enum Msg {
    /// A new guest's secret: keep it now, whatever happens next.
    Guest(String),
    Shared(Record, Note),
    Deleted(String),
    /// Each proof's latest answer and its status (design, answer, status), for those the server told.
    Answers(Vec<(String, Option<Answer>, Option<OrderStatus>)>),
    /// A share's status, as set (design, status).
    Status(String, Option<OrderStatus>),
    Failed(String),
}

/// Something to say with a finished share.
#[derive(Debug, PartialEq)]
pub enum Note {
    None,
    /// The old file wasn't on the server any more: this is a new page.
    NewPage,
}

/// Run a job against the server at `base`, as `cred`.
pub fn run(base: &str, cred: Cred, job: Job, send: &dyn Fn(Msg)) {
    let mut api = Api::new(base);
    let keep = |s: String| send(Msg::Guest(s));
    if let Err(e) = api.sign_in(&cred, &keep) {
        let why = if e.code == "device" {
            tr("You've been signed out. Sign in again in Settings › Account to change your shares.")
                .to_string()
        } else if e.code == "guest" {
            tr("This computer's shares aren't known to zigzag.diy any more, so they can't be changed. Delete shares.json in ZigZag's settings folder to share as someone new.").to_string()
        } else {
            e.say()
        };
        return send(Msg::Failed(why));
    }
    match job {
        Job::Share {
            design,
            settings,
            upload,
            fingerprint,
            before,
        } => {
            match share(
                &api,
                &design,
                &settings,
                || upload,
                fingerprint,
                before.as_ref(),
            ) {
                Ok(out) => send(Msg::Shared(out.0, out.1)),
                Err(e) => send(Msg::Failed(e.say())),
            }
        }
        Job::ShareParts {
            design,
            settings,
            parts,
            fingerprint,
            before,
        } => {
            match share(
                &api,
                &design,
                &settings,
                || Some(parts.make()),
                fingerprint,
                before.as_ref(),
            ) {
                Ok(out) => send(Msg::Shared(out.0, out.1)),
                Err(e) => send(Msg::Failed(e.say())),
            }
        }
        Job::Answers(proofs) => {
            let got = proofs
                .into_iter()
                .filter_map(|(design, asset)| {
                    let v = api.call("GET", &format!("/v1/assets/{}/answers", super::encode(&asset)), None, &[]).ok()?;
                    Some((
                        design,
                        v["answers"].get(0).and_then(Answer::read),
                        OrderStatus::read(&v["status"]),
                    ))
                })
                .collect();
            send(Msg::Answers(got));
        }
        Job::Status {
            design,
            asset,
            status,
        } => {
            let body = match &status {
                Some((key, note)) => json!({ "status": key, "note": note }),
                None => json!({ "status": null }),
            };
            match api.json("PUT", &format!("/v1/assets/{asset}/status"), &body) {
                Ok(v) => send(Msg::Status(design, OrderStatus::read(&v["status"]))),
                Err(e) => send(Msg::Failed(e.say())),
            }
        }
        Job::Delete(r) => match api.call("DELETE", &format!("/v1/assets/{}", r.asset), None, &[]) {
            Ok(_) => send(Msg::Deleted(r.design)),
            Err(e) if e.status == 404 => send(Msg::Deleted(r.design)),
            Err(e) => send(Msg::Failed(e.say())),
        },
    }
}

pub fn share(
    api: &Api,
    design: &str,
    s: &Settings,
    make_upload: impl FnOnce() -> Option<Upload>,
    fingerprint: u64,
    before: Option<&Record>,
) -> Result<(Record, Note), Refused> {
    let mut made = None;
    let out = share_to(api, design, s, make_upload, fingerprint, before, &mut made);
    // A file made for it and then not finished (an upload failed) isn't
    // left on the server, where nothing here would remember it.
    if out.is_err()
        && let Some(id) = made
    {
        let _ = api.call("DELETE", &format!("/v1/assets/{id}"), None, &[]);
    }
    out
}

pub fn share_to(
    api: &Api,
    design: &str,
    s: &Settings,
    make_upload: impl FnOnce() -> Option<Upload>,
    fingerprint: u64,
    before: Option<&Record>,
    made: &mut Option<String>,
) -> Result<(Record, Note), Refused> {
    let name = if s.name.trim().is_empty() {
        "Design"
    } else {
        s.name.trim()
    };
    let mut note = Note::None;
    // The file: the one shared before, if it's still there.
    let mut asset = before.map(|b| b.asset.clone());
    let mut fresh = false;
    if let Some(id) = &asset
        && let Err(e) = api.call("GET", &format!("/v1/assets/{id}/versions"), None, &[])
    {
        if e.status != 404 {
            return Err(e);
        }
        asset = None;
        note = Note::NewPage;
    }
    let id = match asset {
        Some(id) => id,
        None => {
            fresh = true;
            let v = api.json(
                "POST",
                "/v1/assets",
                &json!({ "name": name, "format": "svg" }),
            )?;
            let id = v["id"].as_str().map(String::from).ok_or_else(|| Refused {
                status: 500,
                code: "id".into(),
                message: tr("zigzag.diy didn't make a file for it.").into(),
            })?;
            *made = Some(id.clone());
            id
        }
    };
    let changed = fresh || before.is_none_or(|b| b.uploaded != fingerprint);
    if changed {
        let Some(u) = make_upload() else {
            return Err(Refused {
                status: 0,
                code: "upload".into(),
                message: tr("nothing to upload").into(),
            });
        };
        let v = api.call(
            "PUT",
            &format!("/v1/assets/{id}"),
            Some(("image/svg+xml", u.svg.as_bytes())),
            &[],
        )?;
        let etag = v["etag"].as_str().unwrap_or("").to_string();
        if let Some(png) = &u.picture {
            api.call(
                "PUT",
                &format!("/v1/assets/{id}/preview"),
                Some(("image/png", png)),
                &[],
            )?;
        }
        if let Some(plan) = &u.plan {
            api.call(
                "PUT",
                &format!("/v1/assets/{id}/plan"),
                Some(("application/octet-stream", plan)),
                &[("X-Design-Etag", &etag)],
            )?;
        }
    }
    // A link is a signed link to the page, so the file itself is private.
    let access = if s.access == Access::Public {
        "public"
    } else {
        "private"
    };
    let v = api.json(
        "PATCH",
        &format!("/v1/assets/{id}"),
        &json!({ "name": name, "access": access, "license": s.license, "editable": s.editable, "proof": s.proof }),
    )?;
    let hidden = v["hidden"].as_bool().unwrap_or(false);
    let (url, expires) = match s.access {
        Access::Public => (v["shareUrl"].as_str().map(String::from), None),
        Access::Link => {
            // The link already sent keeps working, unless it's run out or
            // it's to last a different time.
            let now = now_ms();
            match before.filter(|b| {
                !fresh
                    && b.settings.access == Access::Link
                    && b.settings.days == s.days
                    && b.url.is_some()
                    && b.expires.is_some_and(|e| e > now + 60_000)
            }) {
                Some(b) => (b.url.clone(), b.expires),
                None => {
                    let v = api.json(
                        "POST",
                        &format!("/v1/assets/{id}/signed"),
                        &json!({ "page": true, "expiresIn": link_seconds(s.days) }),
                    )?;
                    (v["url"].as_str().map(String::from), v["expires"].as_u64())
                }
            }
        }
        Access::Private => {
            api.call("POST", &format!("/v1/assets/{id}/signed/revoke"), None, &[])?;
            (None, None)
        }
    };
    let mut settings = s.clone();
    settings.name = name.to_string();
    // What the customer said, as known: about an earlier version once it's changed.
    let answer = before
        .filter(|b| s.proof && !fresh && b.asset == id)
        .and_then(|b| b.answer.clone())
        .map(|a| Answer {
            current: a.current && !changed,
            ..a
        });
    // (Kept on the server with the file: the same page, the same status.)
    let status = before
        .filter(|b| !fresh && b.asset == id)
        .and_then(|b| b.status.clone());
    Ok((
        Record {
            design: design.to_string(),
            asset: id,
            settings,
            url,
            expires,
            uploaded: fingerprint,
            hidden,
            by: None,
            file: None,
            answer,
            status,
        },
        note,
    ))
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// "Expires in 6 days": how long a link has left.
pub fn time_left(expires: u64, now: u64) -> String {
    // (A link made to last "forever" runs a hundred years.)
    if expires > now + 50 * 365 * 86_400_000 {
        return tr("Never expires").into();
    }
    if expires <= now {
        return tr("Expired").into();
    }
    let h = (expires - now) / 3_600_000;
    if h >= 48 {
        trn!("Expires in {n} day", "Expires in {n} days", n = h / 24)
    } else if h >= 1 {
        trn!("Expires in {n} hour", "Expires in {n} hours", n = h)
    } else {
        tr("Expires within the hour").into()
    }
}

/// A proof's state, after its link icon: what the customer said, if anything.
pub fn proof_state(a: Option<&Answer>, now: u64) -> String {
    let when = |at: u64| {
        let days = now.saturating_sub(at) / 86_400_000;
        match days {
            0 => tr("today").to_string(),
            1 => tr("yesterday").to_string(),
            n => trn!("{n} day ago", "{n} days ago", n = n),
        }
    };
    match a {
        None => tr("Proof · Waiting for your customer").into(),
        Some(a) if !a.current => tr("Proof · Changed since they answered: waiting again").into(),
        Some(a) if a.approved => tr!("Proof · Approved {when}", when = when(a.at)),
        Some(a) => tr!("Proof · Changes asked for {when}", when = when(a.at)),
    }
}

