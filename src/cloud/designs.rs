//! Your designs on zigzag.diy (the server's `storage.ts`), to open on any
//! computer or iPad signed in to it: the list, a design's content and
//! picture, uploading one (saying which version it replaces, `If-Match`),
//! and the links between a file here and its design there
//! (`my-designs.json`). Where things are kept, and how they're shown, is
//! each app's.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use vectorcraft_trace::Raster;

use super::{Api, Cred, Refused, UploadParts};
use crate::{i18n::tr, tr, trn};

/// One of your designs, as the server lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub name: String,
    /// The version it is now (none until something's uploaded).
    pub etag: Option<String>,
    /// When it last changed (ms).
    pub updated: u64,
    /// How big the design's file is (bytes).
    pub size: u64,
    pub has_preview: bool,
    /// Others can see it: a design's page (File › Share…), which keeps a
    /// file of its own. Not one of the window's designs (see
    /// [`Studio::cloud_designs`]).
    pub shared: bool,
}

/// The server's list, its designs only (not machine files or images).
pub fn parse_list(v: &Value) -> Vec<Item> {
    v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["kind"] == "design" && a["format"] == "svg")
        .filter_map(|a| {
            Some(Item {
                id: a["id"].as_str()?.to_string(),
                name: a["name"].as_str().unwrap_or("Design").to_string(),
                etag: a["etag"].as_str().map(String::from),
                updated: a["updated"].as_u64().unwrap_or(0),
                size: a["size"].as_u64().unwrap_or(0),
                has_preview: a["hasPreview"].as_bool().unwrap_or(false),
                shared: a["access"].as_str().is_some_and(|x| x != "private"),
            })
        })
        .filter(|i| i.etag.is_some())
        .collect()
}

// ── The links between copies here and files there ──────────────────────

/// A file here that's a design in your account.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub asset: String,
    /// The version that's there, as of the last upload or download.
    pub etag: String,
    /// The file here as it was then (`share::fingerprint`): different now,
    /// it has changes that haven't gone up.
    pub sum: u64,
}

/// A file's fingerprint, as `Link::sum` keeps it (0: not there).
pub fn sum_of(file: &Path) -> u64 {
    std::fs::read(file).map_or(0, |b| sum_of_bytes(&b))
}

pub fn sum_of_bytes(b: &[u8]) -> u64 {
    super::fingerprint(&String::from_utf8_lossy(b))
}

/// Prepare a saved-file upload while retaining the fingerprint of the local
/// bytes. A sanitization failure must abort the upload.
pub fn saved_upload_svg(bytes: &[u8]) -> anyhow::Result<(String, u64)> {
    let sum = sum_of_bytes(bytes);
    let svg = crate::document::references::reference_free_svg(std::str::from_utf8(bytes)?)?;
    Ok((svg, sum))
}

/// Where yours is kept when theirs is opened in its place: beside it,
/// "Badge (this computer).svg", numbered if that's taken.
pub fn aside_path(file: &Path) -> PathBuf {
    distinct_copy_path(file, "this computer")
}

pub fn distinct_copy_path(file: &Path, label: &str) -> PathBuf {
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = file.parent().unwrap_or(Path::new("."));
    let mut k = 1;
    loop {
        let name = if k == 1 {
            format!("{stem} ({label}).svg")
        } else {
            format!("{stem} ({label} {k}).svg")
        };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
        k += 1;
    }
}

/// `my-designs.json`: path → link.
#[derive(Debug, Default)]
pub struct Links {
    path: Option<PathBuf>,
    pub map: BTreeMap<String, Link>,
}

impl Links {
    pub fn at(path: Option<PathBuf>) -> Links {
        let mut l = Links {
            path: path.clone(),
            map: BTreeMap::new(),
        };
        let v: Value = path
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        for (file, link) in v["links"].as_object().into_iter().flatten() {
            if let (Some(asset), Some(etag)) = (link["asset"].as_str(), link["etag"].as_str()) {
                l.map.insert(
                    file.clone(),
                    Link {
                        asset: asset.into(),
                        etag: etag.into(),
                        sum: link["sum"].as_u64().unwrap_or(0),
                    },
                );
            }
        }
        l
    }

    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        let links: serde_json::Map<String, Value> = self
            .map
            .iter()
            .map(|(f, l)| (f.clone(), json!({ "asset": l.asset, "etag": l.etag, "sum": l.sum })))
            .collect();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = crate::safe_write::write(
            path,
            serde_json::to_string_pretty(&json!({ "links": links })).unwrap_or_default().as_bytes(),
        );
    }

    pub fn get(&self, file: &Path) -> Option<&Link> {
        self.map.get(&file.display().to_string())
    }

    /// The file here linked to `asset` that's still there: `prefer` if
    /// it's one, else the first of them.
    pub fn file_of(&self, asset: &str, prefer: &Path) -> Option<PathBuf> {
        let mut files = self
            .map
            .iter()
            .filter(|(_, l)| l.asset == asset)
            .map(|(f, _)| PathBuf::from(f))
            .filter(|f| f.exists());
        let first = files.next()?;
        if first == prefer || files.any(|f| f == prefer) {
            return Some(prefer.to_path_buf());
        }
        Some(first)
    }

    /// `file` is in step with version `etag` of `asset`, as it is now.
    pub fn set(&mut self, file: &Path, asset: &str, etag: &str) {
        self.set_sum(file, asset, etag, sum_of(file));
    }

    /// `file`, as it was when its fingerprint was `sum`, is in step with
    /// version `etag` of `asset` (an upload: the file may have been saved
    /// again since, and those changes haven't gone up).
    pub fn set_sum(&mut self, file: &Path, asset: &str, etag: &str, sum: u64) {
        self.map.insert(
            file.display().to_string(),
            Link {
                asset: asset.into(),
                etag: etag.into(),
                sum,
            },
        );
        self.save();
    }

    /// Forget every file linked to `asset` (deleted from the account).
    pub fn forget_asset(&mut self, asset: &str) {
        self.map.retain(|_, l| l.asset != asset);
        self.save();
    }
}

/// Where a design opened from the account is kept here: a folder of its
/// own (by its id), under its name made safe for a file name.
pub fn copy_path(root: &Path, id: &str, name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .trim_start_matches('.')
        .chars()
        .take(80)
        .collect();
    let safe = if safe.is_empty() { "Design".into() } else { safe };
    let id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    root.join(id).join(format!("{safe}.svg"))
}


// ── The order they're listed in ────────────────────────────────────────

/// What the designs are listed by: the one changed last first, by name,
/// or the biggest first (each the other way round when reversed).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sort {
    #[default]
    Recent,
    Name,
    Size,
}

impl Sort {
    pub const ALL: [Sort; 3] = [Sort::Recent, Sort::Name, Sort::Size];

    pub fn key(self) -> &'static str {
        match self {
            Sort::Recent => "recent",
            Sort::Name => "name",
            Sort::Size => "size",
        }
    }

    pub fn of(key: &str) -> Sort {
        Sort::ALL.into_iter().find(|s| s.key() == key).unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Sort::Recent => tr("Recent"),
            Sort::Name => tr("Name"),
            Sort::Size => tr("Size"),
        }
    }
}

/// The order to list `items` in (their places in it). Those alike stay as
/// the server has them, the one changed last first.
pub fn order(items: &[Item], sort: Sort, reversed: bool) -> Vec<usize> {
    let mut k: Vec<usize> = (0..items.len()).collect();
    match sort {
        Sort::Recent => k.sort_by(|&a, &b| items[b].updated.cmp(&items[a].updated)),
        Sort::Name => k.sort_by_cached_key(|&i| items[i].name.to_lowercase()),
        Sort::Size => k.sort_by(|&a, &b| items[b].size.cmp(&items[a].size)),
    }
    if reversed {
        k.reverse();
    }
    k
}

/// When a design last changed, said as a person would; by its date once
/// that's a month back.
pub fn when_text(updated_ms: u64, now_ms: u64) -> String {
    if updated_ms == 0 {
        return String::new();
    }
    if updated_ms > now_ms.saturating_add(60_000) {
        return date_text(updated_ms / 1000);
    }
    let s = now_ms.saturating_sub(updated_ms) / 1000;
    match s {
        0..60 => tr("just now").into(),
        60..3600 => tr!("{min} min ago", min = s / 60),
        3600..86400 => tr!("{h} h ago", h = s / 3600),
        86400..172800 => tr("yesterday").into(),
        172800..2592000 => trn!("{n} day ago", "{n} days ago", n = s / 86400),
        _ => date_text(updated_ms / 1000),
    }
}

/// "2026-11-28": the day `secs` (since 1970) falls on.
pub fn date_text(secs: u64) -> String {
    let z = secs / 86400 + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + u64::from(m <= 2);
    format!("{y}-{m:02}-{d:02}")
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

// ── What's kept here of the list, to show at once ──────────────────────
//
// `cloud-cache/` in ZigZag's settings folder: the list as the server last
// gave it (`list.json`, with whose it is), each design's picture made
// small (`<id>_<version>.png`: the server's is the share page's, far
// bigger than the window shows), and how the window was left
// (`view.json`). The window opens on these, and asks the server only for
// what's changed: a picture is fetched once for each version of a design.

/// The longer side of a kept picture, in pixels: twice the largest it's
/// shown at, for a sharp one on a dense screen.
pub const THUMB_PX: usize = 320;


pub fn thumb_file(dir: &Path, id: &str, etag: &str) -> PathBuf {
    let safe = |s: &str| -> String {
        s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
    };
    dir.join(format!("{}_{}.png", safe(id), safe(etag)))
}

/// A picture made small enough to keep and to draw: each pixel the
/// average of those it stands for (weighted by how opaque they are, so a
/// clear edge doesn't darken).
pub fn shrink(bytes: &[u8]) -> Option<Raster> {
    let r = Raster::decode_to_fit(bytes).ok()?;
    let (sw, sh) = (r.width as usize, r.height as usize);
    let long = sw.max(sh);
    if long <= THUMB_PX {
        return Some(r);
    }
    let (w, h) = ((sw * THUMB_PX / long).max(1), (sh * THUMB_PX / long).max(1));
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let y0 = y * sh / h;
        let y1 = ((y + 1) * sh / h).max(y0 + 1);
        for x in 0..w {
            let x0 = x * sw / w;
            let x1 = ((x + 1) * sw / w).max(x0 + 1);
            let mut acc = [0u64; 4];
            for sy in y0..y1 {
                for px in r.rgba[(sy * sw + x0) * 4..(sy * sw + x1) * 4].chunks_exact(4) {
                    let a = u64::from(px[3]);
                    acc[0] += u64::from(px[0]) * a;
                    acc[1] += u64::from(px[1]) * a;
                    acc[2] += u64::from(px[2]) * a;
                    acc[3] += a;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u64;
            match acc[3] {
                0 => out.extend([0, 0, 0, 0]),
                a => out.extend([
                    (acc[0] / a) as u8,
                    (acc[1] / a) as u8,
                    (acc[2] / a) as u8,
                    (a / n) as u8,
                ]),
            }
        }
    }
    Raster::new(w as u32, h as u32, out).ok()
}


/// Keep the list as the server gave it, and only the pictures of what's
/// in it as it is now.
pub fn keep_list(dir: &Path, account: &str, items: &[Item], used: u64, quota: u64) {
    let assets: Vec<Value> = items
        .iter()
        .map(|i| {
            json!({
                "id": i.id, "name": i.name, "kind": "design", "format": "svg",
                "etag": i.etag, "updated": i.updated, "size": i.size,
                "hasPreview": i.has_preview,
                "access": if i.shared { "public" } else { "private" },
            })
        })
        .collect();
    let _ = std::fs::create_dir_all(dir);
    // (Written beside it and put in its place whole: one read as it's
    // being written is the last one, not half of this one.)
    let part = dir.join("list.json.part");
    if std::fs::write(
        &part,
        json!({ "account": account, "assets": assets, "used": used, "quota": quota }).to_string(),
    )
    .is_ok()
    {
        let _ = std::fs::rename(&part, dir.join("list.json"));
    }
    let current: std::collections::HashSet<PathBuf> = items
        .iter()
        .filter_map(|i| Some(thumb_file(dir, &i.id, i.etag.as_deref()?)))
        .collect();
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let f = f.path();
        if f.extension().is_some_and(|e| e == "png") && !current.contains(&f) {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// The list kept for `account`, if it's theirs.
pub fn kept_list(dir: &Path, account: &str) -> Option<(Vec<Item>, u64, u64)> {
    let v: Value = serde_json::from_slice(&std::fs::read(dir.join("list.json")).ok()?).ok()?;
    (v["account"].as_str() == Some(account)).then(|| {
        (
            parse_list(&v),
            v["used"].as_u64().unwrap_or(0),
            v["quota"].as_u64().unwrap_or(0),
        )
    })
}

/// How the window was left: as a list, sorted by what, which way round.
pub fn kept_view(dir: &Path) -> (bool, Sort, bool) {
    let v: Value = std::fs::read(dir.join("view.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    (
        v["list"].as_bool().unwrap_or(false),
        Sort::of(v["sort"].as_str().unwrap_or("")),
        v["reversed"].as_bool().unwrap_or(false),
    )
}

pub fn keep_view(dir: &Path, list: bool, sort: Sort, reversed: bool) {
    let _ = std::fs::create_dir_all(dir);
    let _ = crate::safe_write::write(
        &dir.join("view.json"),
        json!({ "list": list, "sort": sort.key(), "reversed": reversed }).to_string().as_bytes(),
    );
}

/// The pictures kept for these designs (id, version), read and made ready
/// to draw; for one that isn't kept (or can't be read), that it isn't.
pub fn read_kept(dir: &Path, want: Vec<(String, String)>, send: &dyn Fn(Msg)) {
    for (id, etag) in want {
        let file = thumb_file(dir, &id, &etag);
        match std::fs::read(&file).ok().and_then(|b| Raster::decode(&b).ok()) {
            Some(r) => send(Msg::Thumb { id, etag, image: r }),
            None => {
                let _ = std::fs::remove_file(&file);
                send(Msg::NoThumb(id));
            }
        }
    }
}

// ── Talking to the server ──────────────────────────────────────────────

/// What a job asks of the server.
pub enum Job {
    List,
    /// The pictures of these designs (id, version), a few at a time, each
    /// made small and kept in `cache` for the next time.
    Thumbs {
        want: Vec<(String, String)>,
        cache: Option<PathBuf>,
    },
    Open(Item),
    /// Upload the design saved at `file`: to `asset` (replacing version
    /// `etag`, unless `force`), or to a new file named `name`.
    Save {
        file: PathBuf,
        asset: Option<String>,
        etag: Option<String>,
        force: bool,
        name: String,
        parts: UploadParts,
    },
    Delete(String),
}

/// What a job sends back.
pub enum Msg {
    Listed {
        items: Vec<Item>,
        used: u64,
        quota: u64,
    },
    /// A design's picture, of the version it was, ready to draw.
    Thumb {
        id: String,
        etag: String,
        image: Raster,
    },
    /// No picture is kept here for this design: it's the server's to give.
    NoThumb(String),
    Opened(Item, Vec<u8>),
    Saved {
        file: PathBuf,
        asset: String,
        etag: String,
        /// The design went up, but its picture or stitch plan didn't: why.
        note: Option<String>,
    },
    /// An upload of `file` didn't happen.
    UploadFailed {
        file: PathBuf,
        why: String,
    },
    /// Changed somewhere else since `file` was last in step with it.
    Conflict {
        file: PathBuf,
        asset: String,
    },
    Deleted(String),
    Failed(String),
    /// The job is over (sent by the thread it ran on, after the rest).
    Done,
}


/// How many pictures are fetched at a time.
pub const THUMBS_AT_ONCE: usize = 6;

/// Run a job against the server at `base`, signed in with this computer's
/// device token.
pub fn run(base: &str, device: String, job: Job, send: &dyn Fn(Msg)) {
    // (A failed upload says which file, so only that one can go up again.)
    let uploading = match &job {
        Job::Save { file, .. } => Some(file.clone()),
        _ => None,
    };
    let failed = |why: String| match &uploading {
        Some(file) => Msg::UploadFailed { file: file.clone(), why },
        None => Msg::Failed(why),
    };
    let mut api = Api::new(base);
    if let Err(e) = api.sign_in(&Cred::Device(device), &|_| {}) {
        return send(failed(if e.code == "device" {
            "You've been signed out. Sign in again in Settings › Account.".into()
        } else {
            e.say()
        }));
    }
    let out = match job {
        Job::List => api.call("GET", "/v1/assets", None, &[]).map(|v| Msg::Listed {
            items: parse_list(&v),
            used: v["used"].as_u64().unwrap_or(0),
            quota: v["quota"].as_u64().unwrap_or(0),
        }),
        Job::Thumbs { want, cache } => {
            // (Each a download and a picture to make small: a few at once,
            // none of it on the window's thread.)
            let count = want.len();
            let next = std::sync::Mutex::new(want.into_iter());
            let (tx, rx) = mpsc::channel();
            std::thread::scope(|sc| {
                for _ in 0..THUMBS_AT_ONCE.min(count) {
                    let (tx, api, next, cache) = (tx.clone(), &api, &next, &cache);
                    sc.spawn(move || {
                        loop {
                            let Some((id, etag)) = next.lock().ok().and_then(|mut n| n.next())
                            else {
                                break;
                            };
                            let small = api
                                .fetch(&format!("/v1/assets/{id}/preview"))
                                .ok()
                                .and_then(|big| shrink(&big));
                            let Some(small) = small else { continue };
                            if let Some(dir) = cache {
                                let _ = std::fs::create_dir_all(dir);
                                let _ = std::fs::write(thumb_file(dir, &id, &etag), small.encode_png());
                            }
                            let _ = tx.send(Msg::Thumb { id, etag, image: small });
                        }
                    });
                }
                drop(tx);
                for m in rx {
                    send(m);
                }
            });
            return;
        }
        Job::Open(item) => open(&api, item),
        Job::Save {
            file,
            asset,
            etag,
            force,
            name,
            parts,
        } => save(&api, file, asset, etag, force, &name, parts),
        Job::Delete(id) => match api.call("DELETE", &format!("/v1/assets/{id}"), None, &[]) {
            Err(e) if e.status == 404 => Ok(Msg::Deleted(id)),
            r => r.map(|_| Msg::Deleted(id)),
        },
    };
    send(out.unwrap_or_else(|e| failed(e.say())));
}

/// A design's content, with the version it is now (from the list: the
/// content comes without it).
pub fn open(api: &Api, mut item: Item) -> Result<Msg, Refused> {
    let listed = parse_list(&api.call("GET", "/v1/assets", None, &[])?);
    let Some(now) = listed.into_iter().find(|i| i.id == item.id) else {
        return Err(Refused {
            status: 404,
            code: "not_found".into(),
            message: tr!("“{name}” isn't in the cloud any more.", name = item.name),
        });
    };
    item.etag = now.etag;
    item.name = now.name;
    let bytes = api.fetch(&format!("/v1/assets/{}", item.id))?;
    Ok(Msg::Opened(item, bytes))
}

pub fn save(
    api: &Api,
    file: PathBuf,
    asset: Option<String>,
    etag: Option<String>,
    force: bool,
    name: &str,
    parts: UploadParts,
) -> Result<Msg, Refused> {
    let upload = parts.make();
    let (id, fresh) = match asset {
        Some(id) => (id, false),
        None => {
            let v = api.json(
                "POST",
                "/v1/assets",
                &json!({ "name": name, "format": "svg" }),
            )?;
            let id = v["id"].as_str().map(String::from).ok_or_else(|| Refused {
                status: 500,
                code: "id".into(),
                message: "zigzag.diy didn't make a file for it.".into(),
            })?;
            (id, true)
        }
    };
    let if_match: Vec<(&str, &str)> = match (&etag, force) {
        (Some(e), false) => vec![("If-Match", e.as_str())],
        _ => Vec::new(),
    };
    let v = match api.call(
        "PUT",
        &format!("/v1/assets/{id}"),
        Some(("image/svg+xml", upload.svg.as_bytes())),
        &if_match,
    ) {
        Err(e) if e.status == 412 => return Ok(Msg::Conflict { file, asset: id }),
        Err(e) => {
            // (A file made for it and left empty isn't kept.)
            if fresh {
                let _ = api.call("DELETE", &format!("/v1/assets/{id}"), None, &[]);
            }
            return Err(e);
        }
        Ok(v) => v,
    };
    let etag = v["etag"].as_str().unwrap_or("").to_string();
    // The design is up, as version `etag`: what's left is extra, and its
    // failing doesn't undo that (the link must say so, or the next save
    // would be refused as if another computer had saved it).
    let mut note = None;
    if let Some(png) = &upload.picture
        && let Err(e) = api.call(
            "PUT",
            &format!("/v1/assets/{id}/preview"),
            Some(("image/png", png)),
            &[],
        )
    {
        note = Some(e.say());
    }
    if let Some(plan) = &upload.plan
        && let Err(e) = api.call(
            "PUT",
            &format!("/v1/assets/{id}/plan"),
            Some(("application/octet-stream", plan)),
            &[("X-Design-Etag", &etag)],
        )
    {
        note.get_or_insert(e.say());
    }
    Ok(Msg::Saved {
        file,
        asset: id,
        etag,
        note,
    })
}

