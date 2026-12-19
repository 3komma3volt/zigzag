//! File › Browse…: the embroidery files on this computer, as pictures.
//!
//! The "This Computer" side of the Cloud Designs window: SVG and machine
//! files (every format ZigZag reads) shown as the cloud's designs are, as
//! pictures or as a list, sorted the same way, with its folders first.
//! Both views share one selection. Open takes each selected file to its
//! own tab. Double-click opens one immediately.
//!
//! Kept fast however big the folder or slow the drive:
//! - the folder is listed off the UI thread (a USB stick can take a while);
//! - only the pictures of files in view are asked for, newest asks first
//!   (scrolling past a hundred files doesn't make the ones now in view
//!   wait for them), by a few threads of their own;
//! - each picture, with what was read from the file (size, stitches,
//!   colors, trims), is kept on disk under the file's path, size and
//!   modified time: a folder looked at before opens with its pictures at
//!   once, and a file is read again only once it's changed;
//! - only so many pictures are held as textures, those seen last.

use crate::app::Studio;
use crate::library::{
    LIST_END_W, LIST_PIC, LIST_ROW_H, LIST_SIZE_W, LIST_WHEN_W, Sort, column_heading, now_ms, size_text,
    when_text,
};
use eframe::egui::{self, Color32, Sense, Vec2};
use resvg::tiny_skia;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use zigzag::i18n::tr;
use zigzag::{tr, trn};

/// The longer side of a kept picture, in pixels: twice the largest it's
/// shown at, for a sharp one on a dense screen (as the cloud's).
const THUMB_PX: f32 = 280.0;
/// Pictures held as textures at once: those seen last.
const PIC_CAP: usize = 256;
/// The folder tree's width, the gap after it, and its rows' height.
const SIDE_W: f32 = 210.0;
const SIDE_GAP: f32 = 2.0 * crate::theme::space::M + 1.0;
const TREE_ROW_H: f32 = 24.0;
/// Folders looked at, kept between runs, last first.
const RECENT_FOLDERS: usize = 6;
/// Files bigger than this aren't read for a picture (no machine file is).
const MAX_FILE: u64 = 64 << 20;
/// Kept pictures past this many: the oldest half go.
const KEEP_FILES: usize = 4000;
/// Maximum queued thumbnail jobs waiting in the worker pool.
const MAX_PENDING: usize = 64;
/// Re-trim the on-disk thumbnail cache after this many newly written thumbnails.
const TRIM_EVERY: usize = 500;

/// Which side of the window is in front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    /// The designs opened or saved lately (File › Open Recent › Show More…).
    Recent,
    Cloud,
    #[default]
    Computer,
}

/// A folder or a machine file in the folder shown.
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub folder: bool,
    /// Its extension, lower case ("pes"); empty for a folder.
    pub ext: String,
    pub size: u64,
    /// Last changed, ms since 1970.
    pub modified: u64,
    /// Like `modified`, including the EXP's thread chart when present.
    pub preview_stamp: u64,
    /// A recent file that isn't where it was (moved, deleted, its drive gone).
    pub missing: bool,
}

/// What was read from a machine file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Info {
    pub w_mm: f32,
    pub h_mm: f32,
    pub stitches: u32,
    pub colors: u32,
    pub trims: u32,
}

/// A file's picture in the window.
#[derive(Default)]
struct Pic {
    /// Asked for (and for which version of the file: its size and time).
    asked: Option<(u64, u64)>,
    tex: Option<egui::TextureHandle>,
    info: Option<Info>,
    /// It couldn't be read: why.
    failed: Option<String>,
    used: u64,
}

enum Msg {
    Listed {
        seq: u64,
        folder: PathBuf,
        entries: Result<Vec<Entry>, String>,
    },
    /// The recent files, each looked at.
    RecentListed {
        seq: u64,
        entries: Vec<Entry>,
    },
    Pic {
        path: PathBuf,
        stamp: (u64, u64),
        image: Option<egui::ColorImage>,
        info: Result<Info, String>,
        wrote_disk: bool,
    },
    /// A folder's folders, for the tree.
    Tree {
        seq: u64,
        path: PathBuf,
        kids: Vec<PathBuf>,
    },
    /// Enumerated drives/volumes off the UI thread.
    Drives(Vec<PathBuf>),
}

/// A picture to make: a file, its version, and where pictures are kept.
struct Job {
    path: PathBuf,
    stamp: (u64, u64),
    keep: Option<PathBuf>,
}

#[derive(Default)]
struct PoolState {
    jobs: Vec<Job>,
    shutdown: bool,
}

/// The threads making pictures, and what's waiting for them: the last
/// asked for is made first.
struct Pool {
    queue: Arc<(Mutex<PoolState>, Condvar)>,
}

impl Drop for Pool {
    fn drop(&mut self) {
        let (lock, cv) = &*self.queue;
        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
        s.shutdown = true;
        s.jobs.clear();
        cv.notify_all();
    }
}

impl Pool {
    fn start(tx: mpsc::Sender<Msg>, ctx: Option<egui::Context>) -> Option<Pool> {
        let queue: Arc<(Mutex<PoolState>, Condvar)> = Arc::default();
        let n = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4);
        let mut spawned = 0usize;
        for k in 0..n {
            let (queue, tx, ctx) = (queue.clone(), tx.clone(), ctx.clone());
            if std::thread::Builder::new()
                .name(format!("zigzag-browse-{k}"))
                .spawn(move || {
                    loop {
                        let job = {
                            let (lock, cv) = &*queue;
                            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                            loop {
                                if s.shutdown {
                                    return;
                                }
                                if let Some(j) = s.jobs.pop() {
                                    break j;
                                }
                                s = cv.wait(s).unwrap_or_else(|e| e.into_inner());
                            }
                        };
                        let (image, info, wrote_disk) = match zigzag::design::caught(|| {
                            picture(&job.path, job.stamp, job.keep.as_deref())
                        }) {
                            Ok(res) => res,
                            Err(why) => {
                                let msg = why
                                    .downcast_ref::<&str>()
                                    .map(|s| (*s).to_string())
                                    .or_else(|| why.downcast_ref::<String>().cloned())
                                    .unwrap_or_else(|| tr("couldn't be read").to_string());
                                (None, Err(msg), false)
                            }
                        };
                        if tx
                            .send(Msg::Pic {
                                path: job.path,
                                stamp: job.stamp,
                                image,
                                info,
                                wrote_disk,
                            })
                            .is_err()
                        {
                            return;
                        }
                        if let Some(c) = &ctx {
                            c.request_repaint();
                        }
                    }
                })
                .is_ok()
            {
                spawned += 1;
            }
        }
        (spawned > 0).then_some(Pool { queue })
    }

    fn ask(&self, jobs: Vec<Job>) -> Vec<(PathBuf, (u64, u64))> {
        let (lock, cv) = &*self.queue;
        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
        s.jobs.extend(jobs);
        let evicted = if s.jobs.len() > MAX_PENDING {
            let drop_n = s.jobs.len() - MAX_PENDING;
            s.jobs.drain(..drop_n).map(|j| (j.path, j.stamp)).collect()
        } else {
            Vec::new()
        };
        cv.notify_all();
        evicted
    }

    /// Forget what's waiting (another folder is shown).
    fn clear(&self) -> Vec<(PathBuf, (u64, u64))> {
        let (lock, _) = &*self.queue;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .jobs
            .drain(..)
            .map(|j| (j.path, j.stamp))
            .collect()
    }
}

/// Paths survive a refresh or a change of sort order. Ranges always
/// follow the visible order, even when the anchor has scrolled away.
#[derive(Default)]
pub(crate) struct Selection<K = PathBuf> {
    pub(crate) files: HashSet<K>,
    anchor: Option<K>,
    marquee: Option<Marquee<K>>,
}

impl<K: Eq + std::hash::Hash + Clone> Selection<K> {
    /// Single click selects, double-click opens, and a context click keeps
    /// the group if the item already belongs to it. Folders have no key.
    pub(crate) fn clicked<'a>(&mut self, r: &egui::Response, key: &K, order: &[usize],
        at: impl Fn(usize) -> Option<&'a K>) -> bool where K: 'a {
        if r.secondary_clicked() && !self.files.contains(key) {
            self.files.clear();
            self.files.insert(key.clone());
            self.anchor = Some(key.clone());
        }
        if !r.clicked() {
            return false;
        }
        let m = r.ctx.input(|i| i.modifiers);
        let open = r.double_clicked() && !m.command && !m.shift && self.anchor.as_ref() == Some(key);
        if !m.command {
            self.files.clear();
        }
        if m.shift && let Some(anchor) = &self.anchor {
            let index = |p: &K| order.iter().position(|&i| at(i) == Some(p));
            if let (Some(a), Some(b)) = (index(anchor), index(key)) {
                self.files.extend(order[a.min(b)..=a.max(b)].iter().filter_map(|&i| at(i).cloned()));
                return false;
            }
        }
        self.anchor = Some(key.clone());
        if !self.files.remove(key) {
            self.files.insert(key.clone());
        }
        open
    }

    pub(crate) fn retain_keys<'a>(&mut self, keys: impl Iterator<Item = &'a K>) where K: 'a {
        if self.files.is_empty() && self.anchor.is_none() {
            return;
        }
        let files: HashSet<_> = keys.collect();
        self.files.retain(|path| files.contains(path));
        self.anchor = self.anchor.take().filter(|path| files.contains(path));
        self.marquee = None;
    }
}

/// The start is relative to the scrolled content, so dragging across
/// the viewport edge still selects the rows that scroll out of sight.
struct Marquee<K> {
    start: Vec2,
    keep: HashSet<K>,
}

// A single reader keeps selection order. At most two parsed documents
// wait behind the one being attached, even for a large folder.
struct Opening {
    reader: mpsc::Receiver<(PathBuf, anyhow::Result<zigzag::document::Document>)>,
    paths: HashMap<PathBuf, PathBuf>,
    /// What's said at the end: files that didn't open, or not whole.
    notes: Vec<String>,
    failed: usize,
    done: usize,
    total: usize,
}

pub struct BrowseUi {
    opening: Option<Opening>,
    pending: Vec<PathBuf>,
    selection: Selection,
    /// The folder shown.
    pub folder: Option<PathBuf>,
    /// Its folders and machine files, once listed.
    pub entries: Option<std::rc::Rc<[Entry]>>,
    /// Being listed.
    pub listing: bool,
    /// The Recent tab's files, newest first, once looked at.
    pub recent_entries: Option<std::rc::Rc<[Entry]>>,
    recent_listing: bool,
    recent_gen: u64,
    pub error: Option<String>,
    pics: HashMap<PathBuf, Pic>,
    tick: u64,
    order: std::rc::Rc<[usize]>,
    order_for: Option<(usize, Sort, bool, u64)>,
    changes: u64,
    list_gen: u64,
    tree_gen: u64,
    /// Folders looked at, last first: kept between runs.
    pub recent: Vec<PathBuf>,
    /// The tree: each folder's folders, once listed (None: being listed),
    /// and the folders opened in it.
    tree: HashMap<PathBuf, Option<Vec<PathBuf>>>,
    tree_open: std::collections::HashSet<PathBuf>,
    /// The drives, as last looked for (when the window opens, and at
    /// Refresh): not every frame.
    drives: Vec<PathBuf>,
    pool: Option<Pool>,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    /// Where pictures are kept (tests: a folder of their own, or none).
    pub keep: Option<Option<PathBuf>>,
    trimmed: bool,
    kept_writes: usize,
}

impl Default for BrowseUi {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        let (folder, recent) = kept_folders();
        BrowseUi {
            opening: None,
            pending: Vec::new(),
            selection: Selection::default(),
            folder,
            entries: None,
            listing: false,
            recent_entries: None,
            recent_listing: false,
            recent_gen: 0,
            error: None,
            pics: HashMap::new(),
            tick: 0,
            order: std::rc::Rc::from(Vec::new()),
            order_for: None,
            changes: 0,
            list_gen: 0,
            tree_gen: 0,
            recent,
            tree: HashMap::new(),
            tree_open: std::collections::HashSet::new(),
            drives: Vec::new(),
            pool: None,
            tx,
            rx,
            keep: None,
            trimmed: false,
            kept_writes: 0,
        }
    }
}

fn keep_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::dock::config_file("browse-cache")
}

fn folders_file() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::dock::config_file("browse-folders.json")
}

/// The folder last shown and those looked at before, as kept.
fn kept_folders() -> (Option<PathBuf>, Vec<PathBuf>) {
    let Some(v) = folders_file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
    else {
        return (None, Vec::new());
    };
    let path = |v: &serde_json::Value| v.as_str().map(PathBuf::from);
    let recent: Vec<PathBuf> = v["recent"].as_array().into_iter().flatten().filter_map(path).collect();
    (path(&v["folder"]), recent)
}

/// The person's folders a machine file is likely in.
fn home() -> Option<PathBuf> {
    crate::settings::home_dir()
}

/// Drives: USB sticks, a machine's card, other disks.
fn drives() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut under = |dir: PathBuf| {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                let p = e.path();
                // (On a Mac, the start-up disk is in /Volumes as a link to /.)
                if p.is_dir() && std::fs::read_link(&p).is_err() {
                    out.push(p);
                }
            }
        }
    };
    if cfg!(target_os = "macos") {
        under(PathBuf::from("/Volumes"));
    } else if cfg!(windows) {
        for c in b'A'..=b'Z' {
            let p = PathBuf::from(format!("{}:\\", c as char));
            if p.exists() {
                out.push(p);
            }
        }
    } else if let Ok(user) = std::env::var("USER") {
        under(PathBuf::from("/media").join(&user));
        under(PathBuf::from("/run/media").join(&user));
    }
    out.sort();
    out
}

/// Whether a directory entry is hidden/system and should be omitted from Browse.
fn is_hidden_entry(e: &std::fs::DirEntry, name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if name.starts_with('$') {
            return true;
        }
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        if let Ok(m) = e.metadata()
            && m.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
        {
            return true;
        }
    }
    #[cfg(not(windows))]
    let _ = e;
    false
}

/// A folder's name as shown: its last part, or the whole of a drive's.
pub fn folder_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

/// A folder's folders (not hidden ones), by name.
pub fn subfolders(folder: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            !is_hidden_entry(e, &n.to_string_lossy())
        })
        .filter(|e| match e.file_type() {
            Ok(t) if t.is_dir() => true,
            // (Through a link, what it's a link to.)
            Ok(t) if t.is_symlink() => e.path().is_dir(),
            _ => false,
        })
        .map(|e| e.path())
        .collect();
    out.sort_by_cached_key(|k| folder_name(k).to_lowercase());
    out
}

fn browsable(ext: &str) -> bool {
    ext == "svg" || zigzag::formats::READABLE_FORMATS.contains(&ext)
}

/// List a folder: its folders, SVG drawings and the machine files ZigZag
/// reads.
pub fn list(folder: &Path) -> Result<Vec<Entry>, String> {
    let rd = std::fs::read_dir(folder).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_hidden_entry(&e, &name) {
            continue;
        }
        let path = e.path();
        // Fast path: check `file_type()` and extension before paying for `stat`
        // on non-embroidery regular files.
        let ft = e.file_type().ok();
        let ext = path
            .extension()
            .map(|x| x.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if let Some(t) = ft
            && t.is_file()
            && !browsable(&ext)
        {
            continue;
        }
        // (Through a link, what it's a link to.)
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64);
        if meta.is_dir() {
            out.push(Entry {
                path,
                name,
                folder: true,
                ext: String::new(),
                size: 0,
                modified,
                preview_stamp: modified,
                missing: false,
            });
            continue;
        }
        // Only regular files (avoid opening FIFOs, sockets, or device nodes).
        if !meta.is_file() {
            continue;
        }
        if browsable(&ext) {
            out.push(file_entry(path, name, ext, &meta));
        }
    }
    Ok(out)
}

/// A machine file as listed: what the folder's window and the recent
/// files' say of it.
fn file_entry(path: PathBuf, name: String, ext: String, meta: &std::fs::Metadata) -> Entry {
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64);
    let preview_stamp = match zigzag::formats::read::exp_companion(&path) {
        Some((_, chart)) => {
            let time = chart.modified().ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            fnv(&[&modified.to_le_bytes(), &chart.len().to_le_bytes(), &time.to_le_bytes()])
        }
        None => modified,
    };
    Entry {
        path,
        name,
        folder: false,
        ext,
        size: meta.len(),
        modified,
        preview_stamp,
        missing: false,
    }
}

/// A recent file as the Recent tab shows it: what's on disk, or (where it
/// can't be found) its name, marked missing.
pub fn recent_entry(path: &Path) -> Entry {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let ext = path
        .extension()
        .map(|x| x.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => file_entry(path.to_path_buf(), name, ext, &meta),
        _ => Entry {
            path: path.to_path_buf(),
            name,
            folder: false,
            ext,
            size: 0,
            modified: 0,
            preview_stamp: 0,
            missing: true,
        },
    }
}

/// The order to show `entries` in: folders first, by name; then the files,
/// sorted as asked (the cloud's sorts, the same way round).
pub fn order(entries: &[Entry], sort: Sort, reversed: bool) -> Vec<usize> {
    let lower: Vec<String> = entries.iter().map(|e| e.name.to_lowercase()).collect();
    let cmp_name = |a: usize, b: usize| lower[a].cmp(&lower[b]).then_with(|| entries[a].name.cmp(&entries[b].name));
    let (mut folders, mut files): (Vec<usize>, Vec<usize>) = (0..entries.len()).partition(|&i| entries[i].folder);
    folders.sort_by(|&a, &b| cmp_name(a, b));
    match sort {
        Sort::Recent => files.sort_by(|&a, &b| entries[b].modified.cmp(&entries[a].modified).then_with(|| cmp_name(a, b))),
        Sort::Name => files.sort_by(|&a, &b| cmp_name(a, b)),
        Sort::Size => files.sort_by(|&a, &b| entries[b].size.cmp(&entries[a].size).then_with(|| cmp_name(a, b))),
    }
    if reversed {
        files.reverse();
    }
    folders.extend(files);
    folders
}

/// FNV-1a: a name for a kept picture that's the same from one build to
/// the next (std's hasher promises no such thing).
fn fnv(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &b in *part {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn kept_file(dir: &Path, path: &Path, stamp: (u64, u64)) -> PathBuf {
    let key = fnv(&[
        path.as_os_str().as_encoded_bytes(),
        &stamp.0.to_le_bytes(),
        &stamp.1.to_le_bytes(),
        // (The look of the pictures: a new one makes them again.)
        b"v2",
    ]);
    dir.join(format!("{key:016x}.thumb"))
}

const MAGIC: &[u8; 4] = b"ZZB1";

/// A kept picture: what was read (or why it couldn't be), then the PNG.
fn encode_kept(info: &Result<Info, String>, png: &[u8]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    match info {
        Ok(i) => {
            out.push(1);
            out.extend(i.w_mm.to_le_bytes());
            out.extend(i.h_mm.to_le_bytes());
            out.extend(i.stitches.to_le_bytes());
            out.extend(i.colors.to_le_bytes());
            out.extend(i.trims.to_le_bytes());
        }
        Err(why) => {
            out.push(0);
            out.extend((why.len() as u32).to_le_bytes());
            out.extend(why.as_bytes());
        }
    }
    out.extend(png);
    out
}

fn decode_kept(b: &[u8]) -> Option<(Result<Info, String>, &[u8])> {
    let rest = b.strip_prefix(MAGIC)?;
    let (&ok, rest) = rest.split_first()?;
    let u32_at = |b: &[u8], k: usize| -> Option<u32> { Some(u32::from_le_bytes(b.get(k..k + 4)?.try_into().ok()?)) };
    match ok {
        1 => {
            let info = Info {
                w_mm: f32::from_bits(u32_at(rest, 0)?),
                h_mm: f32::from_bits(u32_at(rest, 4)?),
                stitches: u32_at(rest, 8)?,
                colors: u32_at(rest, 12)?,
                trims: u32_at(rest, 16)?,
            };
            Some((Ok(info), rest.get(20..)?))
        }
        0 => {
            let n = u32_at(rest, 0)? as usize;
            let end = 4usize.checked_add(n)?;
            let why = String::from_utf8_lossy(rest.get(4..end)?).into_owned();
            Some((Err(why), rest.get(end..)?))
        }
        _ => None,
    }
}

fn color_image(p: &tiny_skia::Pixmap) -> egui::ColorImage {
    egui::ColorImage::from_rgba_premultiplied([p.width() as usize, p.height() as usize], p.data())
}

/// A file's picture and what's read from it: kept from before, or read
/// and drawn now (and kept). The third value is true when a new cache file
/// was written to disk.
fn picture(
    path: &Path,
    stamp: (u64, u64),
    keep: Option<&Path>,
) -> (Option<egui::ColorImage>, Result<Info, String>, bool) {
    let kept = keep.map(|d| kept_file(d, path, stamp));
    if let Some(f) = &kept
        && let Ok(b) = std::fs::read(f)
    {
        if let Some((info, png)) = decode_kept(&b) {
            let image = (!png.is_empty())
                .then(|| tiny_skia::Pixmap::decode_png(png).ok())
                .flatten()
                .map(|p| color_image(&p));
            let corrupt = match &info {
                Ok(i) => (!png.is_empty() && image.is_none()) || (i.stitches > 0 && png.is_empty()),
                Err(_) => false,
            };
            if !corrupt {
                return (image, info, false);
            }
        }
        let _ = std::fs::remove_file(f);
    }
    let (pixmap, outcome) = draw(path, stamp.0);
    let (info, cacheable) = match outcome {
        Ok(i) => (Ok(i), true),
        Err((why, cache)) => (Err(why), cache),
    };
    let png = pixmap.as_ref().and_then(|p| p.encode_png().ok()).unwrap_or_default();
    let mut wrote_disk = false;
    if cacheable && let Some(f) = kept {
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if zigzag::safe_write::write(&f, &encode_kept(&info, &png)).is_ok() {
            wrote_disk = true;
        }
    }
    (pixmap.as_ref().map(color_image), info, wrote_disk)
}

/// Read a machine file and draw its stitches, each color's runs in its
/// thread, on clear. Returns `Err((message, cacheable))` so transient I/O
/// errors aren't persisted to the thumbnail cache.
fn draw(path: &Path, size: u64) -> (Option<tiny_skia::Pixmap>, Result<Info, (String, bool)>) {
    use std::io::Read;
    if size > MAX_FILE {
        return (None, Err((tr("Too big to be a machine file.").into(), true)));
    }
    let ext = path
        .extension()
        .map(|x| x.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) => return (None, Err((e.to_string(), false))),
    };
    let mut bytes = Vec::with_capacity((size as usize).min(1 << 20));
    if let Err(e) = f.take(MAX_FILE + 1).read_to_end(&mut bytes) {
        return (None, Err((e.to_string(), false)));
    }
    if bytes.len() as u64 > MAX_FILE {
        return (None, Err((tr("Too big to be a machine file.").into(), true)));
    }
    let decoded = if ext == "svg" {
        // Already on a thumbnail worker. Preserve the document's own
        // settings and use its planned thread, including hidden layers.
        use zigzag::formats::read::{StitchBlock, StitchFile};
        std::panic::catch_unwind(|| -> anyhow::Result<StitchFile> {
            let doc = zigzag::document::Document::from_svg(std::str::from_utf8(&bytes)?, "", None)?;
            let blocks = doc.plan().blocks.into_iter().map(|block| StitchBlock {
                color: block.color,
                trims: block.runs.iter().map(|r| r.trim_before).collect(),
                runs: block.runs.into_iter().map(|r| r.pts).collect(),
                ..Default::default()
            }).collect();
            Ok(StitchFile { blocks, ..Default::default() })
        }).unwrap_or_else(|_| Err(anyhow::anyhow!("SVG preview failed")))
    } else {
        zigzag::formats::read::read_stitch_file_at(&bytes, path)
    };
    let file = match decoded {
        Ok(f) => f,
        Err(e) => return (None, Err((e.to_string(), true))),
    };
    let mut b = zigzag::geom::Bounds::empty();
    let mut info = Info {
        colors: file.blocks.len() as u32,
        ..Info::default()
    };
    let mut total_stitches = 0usize;
    for block in &file.blocks {
        info.trims = info.trims.saturating_add(block.trims.iter().filter(|&&t| t).count() as u32);
        for run in &block.runs {
            total_stitches = total_stitches.saturating_add(run.len());
            for p in run {
                b.add(*p);
            }
        }
    }
    info.stitches = total_stitches as u32;
    if info.stitches == 0 {
        return (None, Ok(info));
    }
    // (Stitches are in tenths of a millimetre.)
    info.w_mm = (b.width() / 10.0) as f32;
    info.h_mm = (b.height() / 10.0) as f32;
    let long = b.width().max(b.height()).max(1.0) as f32;
    let scale = THUMB_PX / long;
    // The thread: about as thick as it sews (0.4 mm), never under a pixel.
    let thread = (4.0 * scale).clamp(1.0, 4.0);
    let pad = thread.ceil() + 1.0;
    let w = (b.width() as f32 * scale + 2.0 * pad).ceil() as u32;
    let h = (b.height() as f32 * scale + 2.0 * pad).ceil() as u32;
    let Some(mut pixmap) = tiny_skia::Pixmap::new(w.max(1), h.max(1)) else {
        return (None, Ok(info));
    };
    let stroke = tiny_skia::Stroke {
        width: thread,
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Default::default()
    };
    let at = |p: &zigzag::geom::P| {
        (
            (p.x - b.min.x) as f32 * scale + pad,
            (p.y - b.min.y) as f32 * scale + pad,
        )
    };
    for block in &file.blocks {
        let mut pb = tiny_skia::PathBuilder::new();
        for run in block.runs.iter().filter(|r| r.len() > 1) {
            let (x, y) = at(&run[0]);
            pb.move_to(x, y);
            for p in &run[1..] {
                let (x, y) = at(p);
                pb.line_to(x, y);
            }
        }
        let Some(path) = pb.finish() else { continue };
        let mut paint = tiny_skia::Paint::default();
        let [r, g, bl] = block.color;
        paint.set_color_rgba8(r, g, bl, 255);
        paint.anti_alias = true;
        pixmap.stroke_path(&path, &paint, &stroke, tiny_skia::Transform::identity(), None);
    }
    (Some(pixmap), Ok(info))
}

/// Past [`KEEP_FILES`] kept pictures, the oldest half go.
fn trim_kept(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "thumb"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= KEEP_FILES {
        return;
    }
    files.sort();
    for (_, f) in files.iter().take(files.len() / 2) {
        let _ = std::fs::remove_file(f);
    }
}

impl<K: Eq + std::hash::Hash + Clone> Selection<K> {
    /// One drag target behind all click targets, including the gaps and
    /// empty space. Recompute from the original selection as the box shrinks.
    pub(crate) fn drag_files<'a>(
        &mut self,
        ui: &egui::Ui,
        area: &egui::Response,
        origin: egui::Pos2,
        columns: usize,
        cell: Vec2,
        gap: f32,
        order: &[usize],
        at: impl Fn(usize) -> Option<&'a K>,
    ) -> Option<egui::Rect> where K: 'a {
        let button = egui::PointerButton::Primary;
        if !area.dragged_by(button) && !area.drag_stopped_by(button) {
            self.marquee = None;
            return None;
        }
        if area.drag_started_by(button) {
            let start = ui.input(|i| i.pointer.press_origin())? - origin;
            let extend = ui.input(|i| i.modifiers.command || i.modifiers.shift);
            let keep = if extend {
                self.files.clone()
            } else {
                HashSet::new()
            };
            self.marquee = Some(Marquee { start, keep });
        }
        let drag = self.marquee.as_ref()?;
        let cursor = ui.input(|i| i.pointer.interact_pos())?;
        let pos = area.rect.clamp(cursor);
        let rect = egui::Rect::from_two_pos(origin + drag.start, pos);
        let stride = cell + Vec2::splat(gap);
        let row = |y: f32| ((y - origin.y) / stride.y).floor() as usize;
        let first = row(rect.top()) * columns;
        let end = ((row(rect.bottom()) + 1) * columns).min(order.len());
        self.files.clone_from(&drag.keep);
        self.anchor = None;
        for k in first..end {
            let offset = Vec2::new((k % columns) as f32 * stride.x, (k / columns) as f32 * stride.y);
            if rect.intersects(egui::Rect::from_min_size(origin + offset, cell))
                && let Some(key) = at(order[k])
            {
                self.files.insert(key.clone());
                self.anchor = Some(key.clone());
            }
        }
        if area.drag_stopped_by(button) {
            self.marquee = None;
            return None;
        }
        let scroll = if cursor.y < area.rect.top() + 20. {
            8.
        } else if cursor.y > area.rect.bottom() - 20. {
            -8.
        } else {
            0.
        };
        if scroll != 0. {
            ui.scroll_with_delta(Vec2::new(0., scroll));
            ui.ctx().request_repaint();
        }
        Some(rect.intersect(area.rect))
    }
}

impl BrowseUi {
    fn selected(&self, e: &Entry) -> bool {
        self.selection.files.contains(&e.path)
    }

    fn keep(&self) -> Option<PathBuf> {
        self.keep.clone().unwrap_or_else(keep_dir)
    }

    fn ordered(&mut self, sort: Sort, reversed: bool) -> std::rc::Rc<[usize]> {
        let entries = self.entries.as_deref().unwrap_or_default();
        let key = (entries.len(), sort, reversed, self.changes);
        if self.order_for != Some(key) {
            self.order = order(entries, sort, reversed).into();
            self.order_for = Some(key);
        }
        self.order.clone()
    }

    fn save_folders(&self) {
        let Some(f) = folders_file() else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let v = serde_json::json!({
            "folder": self.folder.as_ref().map(|p| p.to_string_lossy()),
            "recent": self.recent.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
        });
        let _ = zigzag::safe_write::write(&f, v.to_string().as_bytes());
    }

    fn trim_pics(&mut self) {
        let mut held: Vec<(u64, PathBuf)> = self
            .pics
            .iter()
            .filter(|(_, p)| p.tex.is_some())
            .map(|(k, p)| (p.used, k.clone()))
            .collect();
        if held.len() > PIC_CAP {
            held.sort_unstable_by_key(|(u, _)| *u);
            let drop_n = held.len() - PIC_CAP;
            for (_, k) in held.into_iter().take(drop_n) {
                self.pics.remove(&k);
            }
        }
        // Bound non-texture/failed/evicted metadata entries across large scrolls.
        const ENTRY_CAP: usize = PIC_CAP * 4;
        if self.pics.len() > ENTRY_CAP {
            let mut idle: Vec<(u64, PathBuf)> = self
                .pics
                .iter()
                .filter(|(_, p)| p.tex.is_none())
                .map(|(k, p)| (p.used, k.clone()))
                .collect();
            idle.sort_unstable_by_key(|(u, _)| *u);
            let drop_n = self.pics.len().saturating_sub(ENTRY_CAP);
            for (_, k) in idle.into_iter().take(drop_n) {
                self.pics.remove(&k);
            }
        }
    }
}

/// What a file's picture is on, in either theme: undyed fabric (the
/// preview's), where dark threads and light ones both show, as the Layers
/// pictures are on white.
pub(crate) const FABRIC: Color32 = Color32::from_rgb(244, 241, 234);
const FABRIC_HOVER: Color32 = Color32::from_rgb(232, 228, 219);
/// Words on the fabric.
const FABRIC_INK: Color32 = Color32::from_rgb(120, 116, 108);

/// What was chosen in the tab, done once the window's drawn.
pub enum Do {
    Open,
    Place(PathBuf),
    Enter(PathBuf),
    Reveal(PathBuf),
    Choose,
    Refresh,
    PickDevice,
    /// Take a recent file off the list.
    Forget(Vec<PathBuf>),
    ClearRecent,
}

/// The picture's tile and a file's format on it, or a folder.
fn paint_folder(painter: &egui::Painter, r: egui::Rect, color: Color32) {
    let s = r.width().min(r.height()) * 0.42;
    let c = r.center();
    let body = egui::Rect::from_center_size(c + Vec2::new(0.0, s * 0.08), Vec2::new(s * 1.2, s * 0.82));
    let tab = egui::Rect::from_min_size(body.min - Vec2::new(0.0, s * 0.14), Vec2::new(s * 0.48, s * 0.24));
    painter.rect_filled(tab, s * 0.06, color);
    painter.rect_filled(body, s * 0.08, color);
}

impl Studio {
    /// File › Browse…: the Cloud Designs window, on this computer's side.
    pub(crate) fn open_browse(&mut self) {
        self.library.open = true;
        self.library.tab = Tab::Computer;
        // If the remembered folder was removed or unmounted, walk up to the
        // nearest existing ancestor or fall back to the home folder.
        if let Some(f) = self.browse.folder.clone()
            && !f.is_dir()
        {
            self.browse.folder = f
                .ancestors()
                .skip(1)
                .find(|a| a.is_dir())
                .map(Path::to_path_buf)
                .or_else(home);
        }
        // (The home folder: not one macOS asks about, as it does Desktop,
        // Documents and Downloads. Those are asked about once they're
        // opened, and only then.)
        if self.browse.folder.is_none() {
            self.browse.folder = home();
        }
        self.browse_refresh_drives();
        if let Some(f) = self.browse.folder.clone() {
            self.open_tree_to(&f);
        }
        self.browse_refresh();
    }

    /// Clear queued (not yet started) browse thumbnail jobs when Browse closes
    /// or switches away.
    pub(crate) fn clear_browse_queue(&mut self) {
        self.browse.selection = Selection::default();
        self.library.selection = Selection::default();
        self.close_file_send();
        if let Some(pool) = &self.browse.pool {
            for (p, stamp) in pool.clear() {
                if let Some(pic) = self.browse.pics.get_mut(&p)
                    && pic.asked == Some(stamp)
                {
                    pic.asked = None;
                }
            }
        }
    }

    /// Show `folder`.
    pub(crate) fn browse_to(&mut self, folder: PathBuf) {
        self.clear_browse_queue();
        self.browse.recent.retain(|p| *p != folder);
        self.browse.recent.insert(0, folder.clone());
        self.browse.recent.truncate(RECENT_FOLDERS);
        self.open_tree_to(&folder);
        self.browse.folder = Some(folder);
        self.browse.entries = None;
        self.browse.save_folders();
        self.browse_refresh();
    }

    /// Open the tree down to `folder`: only the ancestors down to the matching
    /// root (home or drive), so opening a folder under `home()` doesn't also
    /// expand `C:\` or `/Users`.
    fn open_tree_to(&mut self, folder: &Path) {
        let stop = home()
            .filter(|h| folder.starts_with(h))
            .or_else(|| {
                self.browse
                    .drives
                    .iter()
                    .find(|d| folder.starts_with(d))
                    .cloned()
            });
        // (Home itself, or a drive: a root of the tree, nothing above it to open.)
        if stop.as_deref() == Some(folder) {
            return;
        }
        for a in folder.ancestors().skip(1) {
            self.browse.tree_open.insert(a.to_path_buf());
            if stop.as_deref() == Some(a) {
                break;
            }
        }
    }

    /// Enumerate drives/volumes off the UI thread.
    fn browse_refresh_drives(&mut self) {
        let tx = self.browse.tx.clone();
        let ctx = self.egui_ctx.clone();
        let _ = std::thread::Builder::new()
            .name("zigzag-browse-drives".into())
            .spawn(move || {
                let list = drives();
                let _ = tx.send(Msg::Drives(list));
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
            });
    }

    /// List the folder shown (again), off this thread.
    pub(crate) fn browse_refresh(&mut self) {
        let Some(folder) = self.browse.folder.clone() else { return };
        self.browse.list_gen = self.browse.list_gen.wrapping_add(1);
        let seq = self.browse.list_gen;
        self.browse.listing = true;
        self.browse.error = None;
        let tx = self.browse.tx.clone();
        let ctx = self.egui_ctx.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("zigzag-browse-list".into())
            .spawn(move || {
                let entries = list(&folder);
                let _ = tx.send(Msg::Listed { seq, folder, entries });
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
            })
        {
            self.browse.listing = false;
            self.browse.error = Some(e.to_string());
        }
    }

    pub(crate) fn take_browse_news(&mut self, ctx: &egui::Context) {
        self.poll_open(ctx);
        let mut added_pic = false;
        while let Ok(m) = self.browse.rx.try_recv() {
            match m {
                Msg::Listed { seq, folder, entries } => {
                    if seq != self.browse.list_gen || self.browse.folder.as_ref() != Some(&folder) {
                        continue;
                    }
                    self.browse.listing = false;
                    // (The selection is shared with the Recent tab: only the
                    // tab in front prunes it.)
                    if self.library.tab == Tab::Computer {
                        self.browse.selection.retain_keys(entries.iter().flat_map(|v| v.iter()).filter(|e| !e.folder).map(|e| &e.path));
                    }
                    match entries {
                        Ok(e) => {
                            // (A file changed since its picture was made
                            // is asked for again when it's in view.)
                            for e in &e {
                                if let Some(p) = self.browse.pics.get_mut(&e.path)
                                    && p.asked.is_some_and(|s| s != (e.size, e.preview_stamp))
                                {
                                    p.asked = None;
                                }
                            }
                            // (Its folders, for the tree too.)
                            let mut kids: Vec<PathBuf> =
                                e.iter().filter(|e| e.folder).map(|e| e.path.clone()).collect();
                            kids.sort_by_cached_key(|k| folder_name(k).to_lowercase());
                            self.browse.tree.insert(folder.clone(), Some(kids));
                            self.browse.entries = Some(std::rc::Rc::from(e));
                        }
                        Err(why) => {
                            self.browse.entries = Some(std::rc::Rc::from(Vec::new()));
                            self.browse.error = Some(why);
                        }
                    }
                    self.browse.changes += 1;
                }
                Msg::RecentListed { seq, entries } => {
                    if seq != self.browse.recent_gen {
                        continue;
                    }
                    self.browse.recent_listing = false;
                    if self.library.tab == Tab::Recent {
                        self.browse.selection.retain_keys(entries.iter().filter(|e| !e.missing).map(|e| &e.path));
                    }
                    for e in &entries {
                        if let Some(p) = self.browse.pics.get_mut(&e.path)
                            && p.asked.is_some_and(|s| s != (e.size, e.preview_stamp))
                        {
                            p.asked = None;
                        }
                    }
                    self.browse.recent_entries = Some(std::rc::Rc::from(entries));
                }
                Msg::Tree { seq, path, kids } => {
                    if seq == self.browse.tree_gen {
                        self.browse.tree.insert(path, Some(kids));
                    }
                }
                Msg::Drives(list) => {
                    self.browse.drives = list;
                }
                Msg::Pic {
                    path,
                    stamp,
                    image,
                    info,
                    wrote_disk,
                } => {
                    let Some(p) = self.browse.pics.get_mut(&path) else { continue };
                    if p.asked != Some(stamp) {
                        continue;
                    }
                    self.browse.tick += 1;
                    p.used = self.browse.tick;
                    p.tex = image.map(|i| {
                        ctx.load_texture(
                            format!("browse:{}", path.display()),
                            i,
                            egui::TextureOptions::LINEAR,
                        )
                    });
                    match info {
                        Ok(i) => (p.info, p.failed) = (Some(i), None),
                        Err(why) => (p.info, p.failed) = (None, Some(why)),
                    }
                    added_pic = true;
                    if wrote_disk {
                        self.browse.kept_writes += 1;
                    }
                }
            }
        }
        if added_pic {
            self.browse.trim_pics();
        }
    }

    /// The pictures of the files in view (at `places`) that aren't here
    /// or asked for yet.
    pub(crate) fn want_browse_pictures<'a>(&mut self, entries: impl DoubleEndedIterator<Item = &'a Entry>) {
        self.browse.tick += 1;
        let tick = self.browse.tick;
        let keep = self.browse.keep();
        let mut jobs = Vec::new();
        // (The first in view are asked for last: they're made first.)
        for e in entries.rev().filter(|e| !e.folder && !e.missing) {
            let stamp = (e.size, e.preview_stamp);
            let p = if let Some(p) = self.browse.pics.get_mut(&e.path) {
                p
            } else {
                self.browse.pics.entry(e.path.clone()).or_default()
            };
            p.used = tick;
            if p.asked != Some(stamp) {
                p.asked = Some(stamp);
                jobs.push(Job {
                    path: e.path.clone(),
                    stamp,
                    keep: keep.clone(),
                });
            }
        }
        if jobs.is_empty() {
            return;
        }
        if !self.browse.trimmed || self.browse.kept_writes >= TRIM_EVERY {
            self.browse.trimmed = true;
            self.browse.kept_writes = 0;
            if let Some(dir) = keep.clone() {
                let _ = std::thread::Builder::new()
                    .name("zigzag-browse-trim".into())
                    .spawn(move || trim_kept(&dir));
            }
        }
        if self.browse.pool.is_none() {
            self.browse.pool = Pool::start(self.browse.tx.clone(), self.egui_ctx.clone());
        }
        if let Some(pool) = &self.browse.pool {
            for (evicted, stamp) in pool.ask(jobs) {
                if let Some(p) = self.browse.pics.get_mut(&evicted)
                    && p.asked == Some(stamp)
                {
                    p.asked = None;
                }
            }
        } else {
            for j in jobs {
                if let Some(p) = self.browse.pics.get_mut(&j.path)
                    && p.asked == Some(j.stamp)
                {
                    p.asked = None;
                }
            }
        }
    }

    pub(crate) fn browse_can_select(&self) -> bool {
        !self.browse_send_open() && self.library.confirm_delete.is_none()
            && (self.library.tab != Tab::Cloud || self.library.items.is_some())
    }

    pub(crate) fn browse_select_all(&mut self) {
        if self.library.tab == Tab::Cloud {
            self.library.selection = Selection::default();
            self.library.selection.files.extend(self.library.items.iter().flatten().map(|item| item.id.clone()));
            return;
        }
        let entries = if self.library.tab == Tab::Recent {
            self.browse.recent_entries.as_deref()
        } else {
            self.browse.entries.as_deref()
        }
        .unwrap_or_default();
        self.browse.selection = Selection {
            files: entries.iter().filter(|e| !e.folder && !e.missing).map(|e| e.path.clone()).collect(),
            ..Default::default()
        };
    }

    pub(crate) fn browse_deselect_all(&mut self) {
        if self.library.tab == Tab::Cloud {
            self.library.selection = Selection::default();
        } else {
            self.browse.selection = Selection::default();
        }
    }

    fn browse_selected_files(&mut self) -> Vec<Entry> {
        if self.library.tab == Tab::Recent {
            // (As recent as first.)
            let sel = &self.browse.selection;
            let entries = self.browse.recent_entries.as_deref().unwrap_or_default();
            return entries.iter().filter(|e| !e.missing && sel.files.contains(&e.path)).cloned().collect();
        }
        let order = self.browse.ordered(self.library.sort, self.library.reversed);
        let sel = &self.browse.selection;
        let entries = self.browse.entries.as_deref().unwrap_or_default();
        order.iter().map(|&i| &entries[i])
            .filter(|e| !e.folder && sel.files.contains(&e.path))
            .cloned()
            .collect()
    }

    /// The tab's controls in the window's header (right to left): view and
    /// sort are the cloud's, shared.
    pub(crate) fn browse_header(&mut self, ui: &mut egui::Ui) -> Option<Do> {
        let mut todo = None;
        let listing = if self.library.tab == Tab::Recent { self.browse.recent_listing } else { self.browse.listing };
        if listing {
            ui.spinner();
        } else if ui.small_button(tr("Refresh")).clicked() {
            todo = Some(Do::Refresh);
        }
        todo
    }

    /// This computer's side of the window: its folders as a tree on the
    /// left, the folder chosen there as a gallery on the right.
    /// `foot_at`: where its footer goes, at the latest.
    pub(crate) fn browse_body(&mut self, ui: &mut egui::Ui, width: f32, foot_at: f32) -> Option<Do> {
        self.browse_shortcuts(ui);
        let top = ui.cursor().top();
        let height = (foot_at + crate::library::FOOT_H - top).max(120.0);
        let mut todo = None;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                Vec2::new(SIDE_W, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_min_size(Vec2::new(SIDE_W, height));
                    if let Some(d) = self.browse_tree(ui, height) {
                        todo = Some(d);
                    }
                },
            );
            let p = crate::theme::pal_ui(ui);
            let (line, _) = ui.allocate_exact_size(Vec2::new(SIDE_GAP, height), Sense::hover());
            ui.painter()
                .vline(line.center().x, line.y_range(), egui::Stroke::new(1.0, p.separator));
            let rest = (width - SIDE_W - SIDE_GAP).max(120.0);
            ui.allocate_ui_with_layout(
                Vec2::new(rest, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(rest);
                    if let Some(d) = self.browse_gallery(ui, rest, foot_at) {
                        todo = Some(d);
                    }
                },
            );
        });
        todo
    }

    /// File › Open Recent › Show More…: the designs window on its
    /// Recent tab. (A Home tab would show the same through [`recent_body`].)
    pub(crate) fn open_recent_gallery(&mut self) {
        self.library.open = true;
        self.library.tab = Tab::Recent;
        self.clear_browse_queue();
        self.recent_refresh();
    }

    /// Look at the recent files again, off this thread (one may be on a
    /// drive that's slow, or gone).
    pub(crate) fn recent_refresh(&mut self) {
        self.browse.recent_gen = self.browse.recent_gen.wrapping_add(1);
        let seq = self.browse.recent_gen;
        self.browse.recent_listing = true;
        let files = self.recent.files().to_vec();
        let tx = self.browse.tx.clone();
        let ctx = self.egui_ctx.clone();
        if std::thread::Builder::new()
            .name("zigzag-recent-list".into())
            .spawn(move || {
                let entries = files.iter().map(|f| recent_entry(f)).collect();
                let _ = tx.send(Msg::RecentListed { seq, entries });
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
            })
            .is_err()
        {
            self.browse.recent_listing = false;
        }
    }

    /// The recent list changed here (cleared, or one taken off): the tab
    /// drops what's gone at once, not when the listing comes back.
    pub(crate) fn recent_changed(&mut self) {
        // (A listing still on its way has the old files.)
        self.browse.recent_gen = self.browse.recent_gen.wrapping_add(1);
        let keep: HashSet<&PathBuf> = self.recent.files().iter().collect();
        if let Some(entries) = &self.browse.recent_entries {
            let kept: Vec<Entry> = entries.iter().filter(|e| keep.contains(&e.path)).cloned().collect();
            self.browse.recent_entries = Some(std::rc::Rc::from(kept));
        }
        if self.library.tab == Tab::Recent {
            let entries = self.browse.recent_entries.clone();
            self.browse
                .selection
                .retain_keys(entries.iter().flat_map(|v| v.iter()).filter(|e| !e.missing).map(|e| &e.path));
        }
        if self.library.open && self.library.tab == Tab::Recent {
            self.recent_refresh();
        }
    }

    /// The recent designs, newest first, as pictures or a list, with the
    /// window's footer: the Recent tab's body, for any window that wants it.
    /// `foot_at`: where its footer goes, at the latest.
    pub(crate) fn recent_body(&mut self, ui: &mut egui::Ui, width: f32, foot_at: f32) -> Option<Do> {
        self.browse_shortcuts(ui);
        let mut todo: Option<Do> = None;
        let mut in_view: Vec<usize> = Vec::new();
        let entries = self.browse.recent_entries.clone();
        match &entries {
            None => {}
            Some(e) if e.is_empty() => {
                crate::theme::caption(ui, tr("Designs you open or save show here."));
            }
            Some(entries) => {
                let order: Vec<usize> = (0..entries.len()).collect();
                let (chosen, drawn) = self.entry_grid(ui, entries, &order, width, foot_at, false);
                todo = chosen.or(todo);
                in_view = drawn;
            }
        }
        ui.add_space((foot_at - ui.cursor().top()).max(0.0));
        ui.add_space(crate::theme::space::S);
        ui.separator();
        ui.add_space(crate::theme::space::S);
        let n = self.browse.selection.files.len();
        let summary = if n > 0 {
            tr!("{n} selected", n = n)
        } else {
            let count = entries.as_deref().into_iter().flatten().filter(|e| !e.missing).count();
            trn!("{n} design", "{n} designs", n = count)
        };
        if let Some(action) = self.browse_actions(ui, n, summary, true) {
            todo = Some(action);
        }
        if let Some(entries) = entries {
            self.want_browse_pictures(in_view.into_iter().filter_map(|k| entries.get(k)));
        }
        todo
    }

    /// The folders, as a tree: this computer's home and its drives, each
    /// opened a level at a time (listed off this thread), the folder shown
    /// on the right picked out and the folders it's in opened.
    fn browse_tree(&mut self, ui: &mut egui::Ui, height: f32) -> Option<Do> {
        let p = crate::theme::pal_ui(ui);
        let mut todo = None;
        let mut toggle: Option<PathBuf> = None;
        let rows = self.tree_rows();
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical()
                .id_salt("browse-tree")
                .max_height(height)
                .auto_shrink([false, false])
                .show_rows(ui, TREE_ROW_H, rows.len(), |ui, range| {
                    for (path, depth, label) in &rows[range] {
                        let w = SIDE_W - 8.0;
                        let (rect, r) = ui.allocate_exact_size(Vec2::new(w, TREE_ROW_H), Sense::click());
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TreeItem, true, label));
                        let on = self.browse.folder.as_ref() == Some(path);
                        let painter = ui.painter();
                        if on {
                            painter.rect_filled(rect, 5.0, p.pressed);
                        } else if r.hovered() {
                            painter.rect_filled(rect, 5.0, p.hover);
                        }
                        let x = rect.left() + 4.0 + *depth as f32 * 12.0;
                        let kids = self.browse.tree.get(path);
                        let open = self.browse.tree_open.contains(path);
                        // (Not listed yet: it may have some.)
                        let has_kids = !matches!(kids, Some(Some(k)) if k.is_empty());
                        let chev = egui::Rect::from_min_size(egui::pos2(x, rect.top()), Vec2::new(14.0, TREE_ROW_H));
                        if has_kids {
                            crate::icons::paint(
                                painter,
                                egui::Rect::from_center_size(chev.center(), Vec2::splat(10.0)),
                                if open { crate::icons::Icon::ChevronDown } else { crate::icons::Icon::ChevronRight },
                                p.secondary,
                            );
                        }
                        let icon = egui::Rect::from_center_size(
                            egui::pos2(chev.right() + 9.0, rect.center().y),
                            Vec2::splat(18.0),
                        );
                        paint_folder(painter, icon, if on { p.text } else { p.secondary });
                        let name_x = icon.right() + 4.0;
                        let ink = if on { p.text } else { p.secondary };
                        let mut job =
                            egui::text::LayoutJob::simple_singleline(label.clone(), egui::FontId::proportional(12.0), ink);
                        job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - name_x - 2.0).max(10.0));
                        let g = painter.layout_job(job);
                        painter.galley(egui::pos2(name_x, rect.center().y - g.size().y / 2.0), g, ink);
                        let r = r.on_hover_ui(|ui| {
                            ui.label(path.display().to_string());
                        });
                        if r.clicked() {
                            let on_chev = r.interact_pointer_pos().is_some_and(|q| q.x < chev.right() + 2.0);
                            if on_chev && has_kids {
                                toggle = Some(path.clone());
                            } else if !on {
                                todo = Some(Do::Enter(path.clone()));
                            }
                        }
                        if r.double_clicked() && has_kids {
                            toggle = Some(path.clone());
                        }
                    }
                });
        });
        if let Some(t) = toggle {
            if !self.browse.tree_open.remove(&t) {
                self.browse.tree_open.insert(t.clone());
                self.tree_list(&t);
            }
        }
        todo
    }

    /// The tree as rows (folder, depth, name), its opened folders' folders
    /// under them.
    fn tree_rows(&mut self) -> Vec<(PathBuf, usize, String)> {
        let mut roots: Vec<(PathBuf, String)> = Vec::new();
        if let Some(h) = home() {
            roots.push((h.clone(), folder_name(&h)));
        }
        for d in self.browse.drives.clone() {
            let n = folder_name(&d);
            roots.push((d, n));
        }
        // (A folder shown that's in none of them is a root of its own.)
        if let Some(f) = &self.browse.folder
            && !roots.iter().any(|(r, _)| f.starts_with(r))
        {
            roots.push((f.clone(), folder_name(f)));
        }
        let mut rows = Vec::new();
        let mut want = Vec::new();
        fn walk(
            ui: &BrowseUi,
            path: &Path,
            name: String,
            depth: usize,
            rows: &mut Vec<(PathBuf, usize, String)>,
            want: &mut Vec<PathBuf>,
        ) {
            rows.push((path.to_path_buf(), depth, name));
            if !ui.tree_open.contains(path) {
                return;
            }
            match ui.tree.get(path) {
                Some(Some(kids)) => {
                    for k in kids {
                        walk(ui, k, folder_name(k), depth + 1, rows, want);
                    }
                }
                Some(None) => {}
                None => want.push(path.to_path_buf()),
            }
        }
        for (r, n) in roots {
            walk(&self.browse, &r, n, 0, &mut rows, &mut want);
        }
        for w in want {
            self.tree_list(&w);
        }
        rows
    }

    /// List a folder's folders for the tree, off this thread (once).
    fn tree_list(&mut self, path: &Path) {
        if self.browse.tree.contains_key(path) {
            return;
        }
        self.browse.tree.insert(path.to_path_buf(), None);
        let seq = self.browse.tree_gen;
        let (tx, ctx, path_owned) = (self.browse.tx.clone(), self.egui_ctx.clone(), path.to_path_buf());
        if std::thread::Builder::new()
            .name("zigzag-browse-tree".into())
            .spawn(move || {
                let kids = subfolders(&path_owned);
                let _ = tx.send(Msg::Tree { seq, path: path_owned, kids });
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
            })
            .is_err()
        {
            self.browse.tree.remove(path);
        }
    }

    /// The gallery: where (up a folder, the folder, choose another), then
    /// its folders and files.
    fn browse_gallery(&mut self, ui: &mut egui::Ui, width: f32, foot_at: f32) -> Option<Do> {
        let p = crate::theme::pal_ui(ui);
        let mut todo: Option<Do> = None;
        ui.horizontal(|ui| {
            let up = self.browse.folder.as_ref().and_then(|f| f.parent()).map(Path::to_path_buf);
            ui.add_enabled_ui(up.is_some(), |ui| {
                if crate::theme::icon_button(ui, crate::icons::Icon::ArrowUp, tr("Enclosing Folder"), false, 22.0)
                    .clicked()
                    && let Some(up) = &up
                {
                    todo = Some(Do::Enter(up.clone()));
                }
            });
            let shown = self.browse.folder.as_deref().map(folder_name).unwrap_or_default();
            let full = self.browse.folder.as_ref().map(|f| f.display().to_string()).unwrap_or_default();
            let mut job = egui::text::LayoutJob::simple_singleline(shown, egui::FontId::proportional(13.0), p.text);
            job.wrap = egui::text::TextWrapping::truncate_at_width((width - 180.0).max(20.0));
            ui.label(job).on_hover_text(full);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr("Choose Folder…")).clicked() {
                    todo = Some(Do::Choose);
                }
            });
        });
        ui.add_space(crate::theme::space::S);
        if let Some(e) = &self.browse.error {
            ui.colored_label(p.warning, e);
            ui.add_space(crate::theme::space::S);
        }
        let order = self.browse.ordered(self.library.sort, self.library.reversed);
        let mut in_view: Vec<usize> = Vec::new();
        let entries = self.browse.entries.clone();
        match &entries {
            None if self.browse.folder.is_none() => {
                crate::theme::caption(ui, tr("Choose a folder to see the embroidery files in it."));
            }
            None => {
                crate::theme::caption(ui, tr("Looking in the folder…"));
            }
            Some(e) if e.is_empty() && self.browse.error.is_none() => {
                crate::theme::caption(
                    ui,
                    tr("No embroidery files here. ZigZag shows PES, PEC, DST, EXP, JEF, VP3, ZHS and CSE files, and the folders they may be in."),
                );
            }
            Some(_) if self.browse.error.is_some() => {}
            Some(entries) => {
                let (chosen, drawn) = self.entry_grid(ui, entries, &order, width, foot_at, true);
                todo = chosen.or(todo);
                in_view = drawn;
            }
        }
        ui.add_space((foot_at - ui.cursor().top()).max(0.0));
        ui.add_space(crate::theme::space::S);
        ui.separator();
        ui.add_space(crate::theme::space::S);
        let files = entries.as_deref().into_iter().flatten().filter(|e| !e.folder).count();
        let folders = entries.as_deref().into_iter().flatten().filter(|e| e.folder).count();
        let place = self.browse.folder.as_ref().map(|f| f.display().to_string()).unwrap_or_default();
        let counts = match (files, folders) {
            (_, 0) => trn!("{n} design", "{n} designs", n = files),
            _ => tr!(
                "{designs}, {folders}",
                designs = trn!("{n} design", "{n} designs", n = files),
                folders = trn!("{n} folder", "{n} folders", n = folders)
            ),
        };
        let n = self.browse.selection.files.len();
        let summary = if n > 0 {
            tr!("{n} selected", n = n)
        } else if entries.is_some() {
            format!("{place} · {counts}")
        } else {
            place
        };
        if let Some(action) = self.browse_actions(ui, n, summary, false) {
            todo = Some(action);
        }
        if let Some(entries) = entries {
            self.want_browse_pictures(in_view.into_iter().filter_map(|k| entries.get(k)));
        }
        todo
    }

    /// The files (and folders) as pictures or a list, in `order`, in a
    /// scrolling area down to `foot_at`: the Computer tab's and the Recent
    /// tab's. `headings`: the list's column headings, which sort. Says what
    /// was chosen, and the files drawn (their places in `entries`).
    fn entry_grid(
        &mut self,
        ui: &mut egui::Ui,
        entries: &std::rc::Rc<[Entry]>,
        order: &[usize],
        width: f32,
        foot_at: f32,
        headings: bool,
    ) -> (Option<Do>, Vec<usize>) {
        let mut todo = None;
        let mut in_view = Vec::new();
        let p = crate::theme::pal_ui(ui);
        let (sort, reversed, as_list) = (self.library.sort, self.library.reversed, self.library.list);
        let now = now_ms();
        if headings && as_list {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let name_w = (width - LIST_WHEN_W - LIST_SIZE_W - LIST_END_W).max(40.0);
                for (s, label, w, inset) in [
                    (Sort::Name, tr("Name"), name_w, 4.0 + LIST_PIC + 8.0),
                    (Sort::Recent, tr("Modified"), LIST_WHEN_W, 0.0),
                    (Sort::Size, tr("Size"), LIST_SIZE_W, 0.0),
                ] {
                    if column_heading(ui, label, w, inset, (sort == s).then_some(reversed)).clicked() {
                        self.library.sort_by(s);
                    }
                }
            });
            ui.add_space(2.0);
        }
        let (columns, cell, gap) = if as_list {
            (1, Vec2::new(width, LIST_ROW_H), 0.)
        } else {
            let (columns, card) = crate::library::grid_cards(width);
            (columns, card, crate::theme::space::S)
        };
        let height = (foot_at - ui.cursor().top()).max(60.0);
        let rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(width, height));
        let area = ui.interact(rect, ui.scope_id().with("browse-select"), Sense::click_and_drag());
        if area.clicked() {
            self.browse_deselect_all();
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = gap;
            egui::ScrollArea::vertical()
                .id_salt(("browse-files", as_list, self.library.tab, &self.browse.folder))
                .max_height(height)
                .auto_shrink([false, false])
                .show_rows(ui, cell.y, order.len().div_ceil(columns), |ui, rows| {
                    let origin = ui.cursor().min - Vec2::new(0., rows.start as f32 * (cell.y + gap));
                    let highlight = self.browse.selection.drag_files(ui, &area, origin, columns, cell, gap,
                        order, |i| (!entries[i].folder && !entries[i].missing).then_some(&entries[i].path));
                    for row in rows {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for k in row * columns..((row + 1) * columns).min(order.len()) {
                                let e = &entries[order[k]];
                                in_view.push(order[k]);
                                let r = if as_list {
                                    self.browse_row(ui, e, width, now)
                                } else {
                                    self.browse_card(ui, e, cell)
                                };
                                self.browse_clicks(&r, e, entries, order, &mut todo);
                            }
                        });
                    }
                    if let Some(rect) = highlight {
                        ui.painter().rect_filled(rect, 2., p.accent.linear_multiply(0.12));
                        ui.painter().rect_stroke(rect, 2., egui::Stroke::new(1., p.accent), egui::StrokeKind::Inside);
                    }
                });
        });
        (todo, in_view)
    }

    pub(crate) fn browse_shortcuts(&mut self, ui: &mut egui::Ui) {
        if self.browse_can_select() {
            let command = egui::Modifiers::COMMAND;
            if ui.input_mut(|i| i.consume_key(command | egui::Modifiers::SHIFT, egui::Key::A)) {
                self.browse_deselect_all();
            } else if ui.input_mut(|i| i.consume_key(command, egui::Key::A)) {
                self.browse_select_all();
            }
        }
    }

    pub(crate) fn browse_actions(&self, ui: &mut egui::Ui, n: usize, summary: String, clear_history: bool) -> Option<Do> {
        let p = crate::theme::pal_ui(ui);
        let mut todo = None;
        crate::library::footer_row(ui, |ui| {
            ui.spacing_mut().item_spacing.x = crate::theme::space::S;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let enter = n > 0 && self.library.confirm_delete.is_none()
                    && !self.browse_send_open()
                    && !egui::Popup::is_any_open(ui.ctx())
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                if crate::dialog::primary(ui, tr("Open"), n > 0).clicked() || enter {
                    todo = Some(Do::Open);
                }
                if n > 0
                    && self.browse_send_machine().is_some()
                    && crate::dialog::secondary(ui, tr("Send to Device…")).clicked()
                {
                    todo = Some(Do::PickDevice);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = crate::theme::space::S;
                    if clear_history {
                        let on = !self.recent.files().is_empty();
                        if ui.add_enabled_ui(on, |ui| crate::dialog::secondary(ui, tr("Clear History"))).inner.clicked() {
                            todo = Some(Do::ClearRecent);
                        }
                    }
                    let label = egui::RichText::new(summary).size(12.).color(p.secondary);
                    ui.add(egui::Label::new(label).truncate());
                });
            });
        });
        todo
    }

    pub(crate) fn browse_send_menu(&self, ui: &mut egui::Ui) -> bool {
        self.browse_send_machine().is_some()
            && !self.browse_send_open()
            && ui.button(tr("Send to Device…")).clicked()
    }

    fn browse_clicks(&mut self, r: &egui::Response, e: &Entry, entries: &[Entry], order: &[usize], todo: &mut Option<Do>) {
        if e.missing {
            r.context_menu(|ui| {
                if ui.button(tr("Remove from Recent")).clicked() {
                    *todo = Some(Do::Forget(vec![e.path.clone()]));
                }
            });
            return;
        }
        let open = || if e.folder { Do::Enter(e.path.clone()) } else { Do::Open };
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, self.browse.selected(e), &e.name));
        if r.clicked() && e.folder {
            *todo = Some(open());
        } else if !e.folder {
            if self.browse.selection.clicked(r, &e.path, order,
                |i| (!entries[i].folder && !entries[i].missing).then_some(&entries[i].path)) {
                *todo = Some(Do::Open);
            }
        }
        r.context_menu(|ui| {
            if ui.button(tr("Open")).clicked() {
                *todo = Some(open());
            }
            let single = self.browse.selection.files.len() == 1;
            if !e.folder && self.browse_send_menu(ui) {
                *todo = Some(Do::PickDevice);
            }
            if !e.folder && !single {
                if self.library.tab == Tab::Recent {
                    ui.separator();
                    self.forget_button(ui, e, todo);
                }
                return;
            }
            if !e.folder && ui.button(tr("Import into This Design")).clicked() {
                *todo = Some(Do::Place(e.path.clone()));
            }
            let reveal = if cfg!(target_os = "macos") {
                tr("Show in Finder")
            } else if cfg!(windows) {
                tr("Show in Explorer")
            } else {
                tr("Show in Folder")
            };
            if ui.button(reveal).clicked() {
                *todo = Some(Do::Reveal(e.path.clone()));
            }
            if self.library.tab == Tab::Recent && !e.folder {
                ui.separator();
                self.forget_button(ui, e, todo);
            }
        });
    }

    /// Takes the whole selection when the entry is part of it, else just the entry.
    fn forget_button(&self, ui: &mut egui::Ui, e: &Entry, todo: &mut Option<Do>) {
        if ui.button(tr("Remove from Recent")).clicked() {
            let files = if self.browse.selected(e) {
                self.browse.selection.files.iter().cloned().collect()
            } else {
                vec![e.path.clone()]
            };
            *todo = Some(Do::Forget(files));
        }
    }

    /// What a file's picture says on hover: its name, format and size, and
    /// what's in it.
    fn browse_hover(&self, e: &Entry) -> String {
        if e.folder {
            return e.name.clone();
        }
        let pic = self.browse.pics.get(&e.path);
        let mut s = e.name.clone();
        if self.library.tab == Tab::Recent {
            s.push_str(&format!("\n{}", e.path.display()));
        }
        if e.missing {
            return s;
        }
        if let Some(i) = pic.and_then(|p| p.info) {
            s.push_str(&format!(
                "\n{} · {}\n{} · {} · {}",
                e.ext.to_uppercase(),
                crate::units::fmt_size(f64::from(i.w_mm) * 10.0, f64::from(i.h_mm) * 10.0),
                trn!("{n} stitch", "{n} stitches", n = i.stitches),
                trn!("{n} color", "{n} colors", n = i.colors),
                trn!("{n} trim", "{n} trims", n = i.trims),
            ));
        } else if let Some(why) = pic.and_then(|p| p.failed.as_ref()) {
            s.push('\n');
            s.push_str(&tr!("Can't be read: {why}", why = why));
        }
        s
    }

    /// Use the same thumbnail and measurements in Send to Machine.
    pub(crate) fn browse_preview(&self, painter: &egui::Painter, e: &Entry, rect: egui::Rect) {
        self.browse_pic(painter, e, rect, FABRIC_INK);
    }

    pub(crate) fn browse_info(&self, e: &Entry) -> Option<Info> {
        self.browse.pics.get(&e.path)?.info
    }

    fn browse_pic(&self, painter: &egui::Painter, e: &Entry, within: egui::Rect, ink: Color32) {
        if e.folder {
            paint_folder(painter, within, ink);
            return;
        }
        let Some(tex) = self.browse.pics.get(&e.path).and_then(|p| p.tex.as_ref()) else {
            return;
        };
        let s = tex.size_vec2();
        let k = (within.width() / s.x).min(within.height() / s.y);
        painter.image(
            tex.id(),
            egui::Rect::from_center_size(within.center(), s * k),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    /// One file or folder in the window: its picture over its name (which
    /// says its format).
    fn browse_card(&self, ui: &mut egui::Ui, e: &Entry, size: Vec2) -> egui::Response {
        let p = crate::theme::pal_ui(ui);
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        let painter = ui.painter();
        let pic = egui::Rect::from_min_size(rect.min, Vec2::splat(size.x));
        let tile = match (e.folder, r.hovered()) {
            (true, true) => p.hover,
            (true, false) => p.dock,
            (false, true) => FABRIC_HOVER,
            (false, false) => FABRIC,
        };
        painter.rect_filled(pic, 8.0, tile);
        let name_ink = if e.missing { p.tertiary } else { p.text };
        let edge = if self.browse.selected(e) {
            egui::Stroke::new(2.5, p.accent)
        } else {
            egui::Stroke::new(1.0, p.separator)
        };
        painter.rect_stroke(pic, 8.0, edge, egui::StrokeKind::Inside);
        self.browse_pic(painter, e, pic.shrink(crate::theme::space::M), p.tertiary);
        if e.missing || (!e.folder && self.browse.pics.get(&e.path).is_some_and(|x| x.failed.is_some())) {
            let g = painter.layout(
                if e.missing { tr("Moved or deleted") } else { tr("Can't be read") }.to_string(),
                egui::FontId::proportional(11.0),
                FABRIC_INK,
                pic.width() - 16.0,
            );
            painter.galley(pic.center() - g.size() / 2.0, g, FABRIC_INK);
        }
        let mut job =
            egui::text::LayoutJob::simple_singleline(e.name.clone(), egui::FontId::proportional(12.0), name_ink);
        job.wrap = egui::text::TextWrapping::truncate_at_width(size.x - 4.0);
        let g = painter.layout_job(job);
        painter.galley(egui::pos2(rect.left() + 2.0, pic.bottom() + crate::theme::space::S), g, name_ink);
        r.on_hover_ui(|ui| {
            ui.label(self.browse_hover(e));
        })
    }

    /// One file or folder as a row of the list.
    fn browse_row(&self, ui: &mut egui::Ui, e: &Entry, width: f32, now: u64) -> egui::Response {
        let p = crate::theme::pal_ui(ui);
        let (rect, r) = ui.allocate_exact_size(Vec2::new(width, LIST_ROW_H), Sense::click());
        if !ui.is_rect_visible(rect) {
            return r;
        }
        let painter = ui.painter();
        let selected = self.browse.selected(e);
        if selected {
            painter.rect_filled(rect, 6.0, ui.visuals().selection.bg_fill);
        } else if r.hovered() {
            painter.rect_filled(rect, 6.0, p.hover);
        }
        let pic = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 4.0 + LIST_PIC / 2.0, rect.center().y),
            Vec2::splat(LIST_PIC),
        );
        if !e.folder {
            painter.rect_filled(pic, 4.0, FABRIC);
            painter.rect_stroke(pic, 4.0, egui::Stroke::new(1.0, p.separator), egui::StrokeKind::Inside);
        }
        self.browse_pic(painter, e, pic.shrink(2.0), p.tertiary);
        let when_x = rect.right() - LIST_END_W - LIST_SIZE_W - LIST_WHEN_W;
        let text = |x: f32, room: f32, s: String, color: Color32| {
            let color = if selected {
                ui.visuals().selection.stroke.color
            } else {
                color
            };
            let mut job =
                egui::text::LayoutJob::simple_singleline(s, egui::FontId::proportional(12.0), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(10.0));
            let g = painter.layout_job(job);
            painter.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, color);
        };
        let name_x = pic.right() + 8.0;
        text(name_x, when_x - name_x - 8.0, e.name.clone(), if e.missing { p.tertiary } else { p.text });
        if e.missing {
            text(when_x, LIST_WHEN_W + LIST_SIZE_W, tr("Moved or deleted").to_string(), p.tertiary);
        } else {
            text(when_x, LIST_WHEN_W - 8.0, when_text(e.modified, now), p.secondary);
        }
        if !e.folder && !e.missing {
            text(when_x + LIST_WHEN_W, LIST_SIZE_W - 4.0, size_text(e.size), p.secondary);
            text(when_x + LIST_WHEN_W + LIST_SIZE_W, LIST_END_W, e.ext.to_uppercase(), p.tertiary);
        }
        r.on_hover_ui(|ui| {
            ui.label(self.browse_hover(e));
        })
    }

    fn start_open(&mut self, paths: Vec<PathBuf>) {
        if self.browse.opening.is_some() {
            self.browse.pending.extend(paths);
            return;
        }
        let total = paths.len();
        self.ws.status = tr!("Reading {file}…", file = paths[0].display());
        let (tx, reader) = mpsc::sync_channel(2);
        std::thread::spawn(move || {
            for path in paths {
                let doc = zigzag::document::Document::open(&path);
                if tx.send((path, doc)).is_err() {
                    break;
                }
            }
        });
        self.browse.opening = Some(Opening {
            reader, paths: HashMap::new(), notes: Vec::new(), failed: 0, done: 0, total,
        });
    }

    fn poll_open(&mut self, ctx: &egui::Context) {
        let Some(mut batch) = self.browse.opening.take() else { return };
        let start = std::time::Instant::now();
        for _ in 0..8 {
            let (path, result) = match batch.reader.try_recv() {
                Ok(pair) => pair,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.ws.status = format!("{}/{} · {}", batch.done, batch.total, tr("Stopped"));
                    return;
                }
            };
            let existing = self.lookup_tab(&path, &mut batch.paths);
            if !self.show_open_tab(&path, existing) {
                let failed = result.is_err();
                let said = failed || result.as_ref().is_ok_and(|d| d.incomplete);
                self.finish_open(&path, result, existing);
                batch.failed += usize::from(failed);
                if said {
                    batch.notes.push(self.ws.status.clone());
                }
            }
            batch.done += 1;
            if batch.done == batch.total || start.elapsed().as_millis() >= 4 {
                break;
            }
        }
        if batch.done < batch.total {
            ctx.request_repaint_after(std::time::Duration::from_millis(12));
            self.browse.opening = Some(batch);
            return;
        }
        if !batch.notes.is_empty() {
            self.ws.status = format!("{}/{} · {}", batch.done - batch.failed,
                batch.total, batch.notes.join(" · "));
        }
        if !self.browse.pending.is_empty() {
            let paths = std::mem::take(&mut self.browse.pending);
            self.start_open(paths);
            ctx.request_repaint();
        }
    }

    /// Do what was chosen in the tab.
    pub(crate) fn browse_do(&mut self, todo: Do) {
        match todo {
            Do::PickDevice => {
                let files = self.browse_selected_files();
                self.open_file_send(files);
            }
            Do::Open => {
                let files = self.browse_selected_files();
                if files.is_empty() {
                    return;
                }
                self.library.open = false;
                self.clear_browse_queue();
                if files.len() == 1 {
                    self.load(&files[0].path);
                } else {
                    self.start_open(files.into_iter().map(|f| f.path).collect());
                }
            }
            Do::Place(path) => {
                self.library.open = false;
                self.clear_browse_queue();
                self.place_svg(&path);
            }
            Do::Enter(path) => self.browse_to(path),
            Do::Reveal(path) => crate::crash::reveal(&path),
            Do::Choose => {
                let req = crate::file_dialog::Request::folder().directory(self.browse.folder.clone());
                self.file_dialog(req, crate::file_dialog::Then::BrowseFolder);
            }
            Do::Forget(paths) => {
                for path in &paths {
                    self.recent.forget(path);
                }
                self.recent_changed();
            }
            Do::ClearRecent => {
                self.recent.clear();
                self.recent_changed();
            }
            Do::Refresh if self.library.tab == Tab::Recent => {
                for p in self.browse.pics.values_mut() {
                    if p.failed.is_some() {
                        p.asked = None;
                    }
                }
                self.recent_refresh();
            }
            Do::Refresh => {
                self.browse.tree.clear();
                self.browse.tree_gen = self.browse.tree_gen.wrapping_add(1);
                for p in self.browse.pics.values_mut() {
                    if p.failed.is_some() {
                        p.asked = None;
                    }
                }
                self.browse_refresh_drives();
                self.browse_refresh();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("zigzag-browse-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A machine file: a zigzag across 36 × 16 mm in red, then a line in blue.
    fn pes_bytes() -> Vec<u8> {
        use zigzag::design::{Block, Design, Run};
        use zigzag::geom::P;
        let zig: Vec<P> = (0..=60)
            .map(|k| P::new(-180.0 + 6.0 * f64::from(k), if k % 2 == 0 { -80.0 } else { 80.0 }))
            .collect();
        let d = Design {
            name: "rect".into(),
            blocks: vec![
                Block {
                    color: [204, 34, 68],
                    runs: vec![Run { pts: zig, trim_before: true }],
                },
                Block {
                    color: [20, 50, 190],
                    runs: vec![Run {
                        pts: vec![P::new(-180.0, 0.0), P::new(180.0, 0.0)],
                        trim_before: true,
                    }],
                },
            ],
            ..Design::default()
        };
        zigzag::formats::write_format(&d, "pes").expect("pes")
    }

    use egui_kittest::{Harness, kittest::Queryable};

    fn gallery(name: &str) -> Harness<'static, Studio> {
        let dir = scratch(name);
        let bytes = pes_bytes();
        for path in ["a.pes", "b.pes", "c.pes", "d.pes", "e.pes", "f.pes"] {
            std::fs::write(dir.join(path), &bytes).unwrap();
        }
        let drives = zigzag::machine::usb::SimDrives::new();
        drives.plug(&dir.join("Drive"), "Test", "Brother SE600");
        let mut s = Studio::with_file(None, None);
        s.choose_machine(Some("brother-4x4"));
        s.wlan.sim_drives = Some(drives);
        s.wlan.list_drives_now();
        s.library.open = true;
        s.library.sort = Sort::Name;
        s.library.reversed = false;
        s.library.list = false;
        s.browse.folder = Some(dir.clone());
        s.browse.entries = Some(list(&dir).unwrap().into());
        let mut h = Harness::builder()
            .with_step_dt(1.0 / 60.0)
            .with_size(Vec2::new(1200., 900.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), s);
        h.run_steps(4);
        h
    }

    fn selected(h: &mut Harness<'_, Studio>) -> Vec<String> {
        h.state_mut()
            .browse_selected_files()
            .into_iter()
            .map(|e| e.name)
            .collect()
    }

    fn drag(h: &mut Harness<'_, Studio>, start: egui::Pos2, end: egui::Pos2) {
        h.hover_at(start);
        h.run_steps(1);
        h.drag_at(start);
        h.run_steps(1);
        h.hover_at(start.lerp(end, 0.5));
        h.run_steps(1);
        h.hover_at(end);
        h.run_steps(1);
        h.drop_at(end);
        h.run_steps(3);
    }

    #[test]
    fn drag_selects_a_rectangle_or_rows_and_never_opens_a_design() {
        let mut h = gallery("rectangle");
        // The first tile is a folder. A rectangle across two columns
        // picks a,b and e,f, rather than a continuous range of six.
        let start = h.get_by_label("a.pes").rect().center();
        let end = h.get_by_label("f.pes").rect().center();
        drag(&mut h, start, end);
        assert_eq!(selected(&mut h), ["a.pes", "b.pes", "e.pes", "f.pes"]);
        assert!(h.state().library.open);
        h.get_by_label("As List").click();
        h.run_steps(3);
        let start = h.get_by_label("d.pes").rect().center();
        let end = h.get_by_label("b.pes").rect().center();
        drag(&mut h, start, end);
        assert_eq!(selected(&mut h), ["b.pes", "c.pes", "d.pes"]);
        h.get_by_label("Send to Device…").click();
        h.run_steps(3);
        assert!(h.state().browse_send_open());
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert_eq!(selected(&mut h), ["b.pes", "c.pes", "d.pes"]);
    }

    #[test]
    fn drag_from_empty_space_can_shrink_before_release() {
        let mut h = gallery("empty-space");
        let start = h.get_by_label("f.pes").rect().right_center() + Vec2::new(64., 0.);
        let far = h.get_by_label("a.pes").rect().center();
        let near = h.get_by_label("f.pes").rect().center();
        h.hover_at(start);
        h.run_steps(1);
        h.drag_at(start);
        h.run_steps(1);
        h.hover_at(far);
        h.run_steps(2);
        assert_eq!(selected(&mut h), ["a.pes", "b.pes", "c.pes", "e.pes", "f.pes"]);
        h.hover_at(near);
        h.run_steps(1);
        h.drop_at(near);
        h.run_steps(2);
        assert_eq!(selected(&mut h), ["f.pes"]);
    }

    #[test]
    fn shift_and_select_all_follow_the_visible_order_and_exclude_folders() {
        let mut h = gallery("range");
        h.get_by_label("b.pes").click_modifiers(egui::Modifiers::COMMAND);
        h.run_steps(3);
        assert_eq!(selected(&mut h), ["b.pes"]);
        h.get_by_label("As List").click();
        h.run_steps(3);
        h.get_by_label("Sort by Name").click();
        h.run_steps(3);
        h.get_by_label("e.pes").click_modifiers(egui::Modifiers::SHIFT);
        h.run_steps(3);
        assert_eq!(selected(&mut h), ["e.pes", "d.pes", "c.pes", "b.pes"]);
        h.get_by_label("c.pes").click_modifiers(egui::Modifiers::COMMAND);
        h.run_steps(3);
        assert_eq!(selected(&mut h), ["e.pes", "d.pes", "b.pes"]);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(3);
        assert_eq!(selected(&mut h).len(), 6);
        h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::A);
        h.run_steps(2);
        assert!(selected(&mut h).is_empty());
        h.state_mut().run_action(crate::commands::Action::SelectAll);
        assert_eq!(selected(&mut h).len(), 6);
        let dir = h.state().browse.folder.clone().unwrap();
        std::fs::remove_file(dir.join("c.pes")).unwrap();
        h.state_mut().browse_refresh();
        for _ in 0..40 {
            h.run_steps(1);
            if !h.state().browse.listing { break; }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(selected(&mut h).len(), 5);
        assert_eq!(h.state().browse.selection.files.len(), 5);
        h.state_mut().browse_to(dir.join("Drive"));
        assert!(h.state().browse.selection.files.is_empty());
    }

    #[test]
    fn send_dialog_keeps_browse_shortcuts_and_selection_separate() {
        let mut h = gallery("modal");
        h.get_by_label("a.pes").click();
        h.run_steps(3);
        h.get_by_label("Send to Device…").click();
        h.run_steps(4);
        assert!(!h.state().browse_can_select());
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert!(h.state().browse_send_open());
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(!h.state().browse_send_open());
        assert!(h.state().library.open);
        assert_eq!(selected(&mut h), ["a.pes"]);
        let dir = h.state().browse.folder.clone().unwrap().join("Drive");
        assert!(list(&dir).unwrap().is_empty());
    }

    #[test]
    fn right_click_sends_only_the_selected_files_and_reports_each_in_popup() {
        let mut h = gallery("right-click");
        for path in ["b.pes", "f.pes"] {
            h.get_by_label(path).click_modifiers(egui::Modifiers::COMMAND);
            h.run_steps(3);
        }
        h.get_by_label("b.pes").click_secondary();
        h.run_steps(3);
        assert_eq!(selected(&mut h), ["b.pes", "f.pes"]);
        // The context menu is above the button in the footer.
        h.get_all_by_label("Send to Device…").min_by_key(|n| n.rect().top() as i32).unwrap().click();
        h.run_steps(4);
        assert!(h.state().browse_send_open() && h.state().wlan.open);
        let dir = h.state().browse.folder.clone().unwrap().join("Drive");
        assert!(list(&dir).unwrap().is_empty());
        h.get_by_label("Send Design").click();
        for _ in 0..80 {
            h.run_steps(1);
            if h.state().wlan.snapshot().sending.is_none() && h.query_by_label("Eject").is_some() { break; }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(h.state().library.open && h.state().browse_send_open());
        assert_eq!(list(&dir).unwrap().len(), 2);
        for path in ["b.pes", "f.pes"] {
            assert_eq!(std::fs::read(dir.join(path)).unwrap(), pes_bytes());
            assert!(h.get_all_by_label(path).count() >= 2);
        }
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(!h.state().browse_send_open());
        assert_eq!(selected(&mut h), ["b.pes", "f.pes"]);
        h.get_by_label("a.pes").click_secondary();
        h.run_steps(3);
        assert_eq!(selected(&mut h), ["a.pes"]);
    }

    fn wait_for_batch(s: &mut Studio) {
        let ctx = egui::Context::default();
        let start = std::time::Instant::now();
        while s.browse.opening.is_some() {
            s.poll_open(&ctx);
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn batch_reports_failures_after_later_files_succeed() {
        let mut h = gallery("mixed");
        let s = h.state_mut();
        let dir = s.browse.folder.as_ref().unwrap().clone();
        std::fs::write(dir.join("b.pes"), b"bad data").unwrap();
        s.browse_select_all();
        s.browse_do(Do::Open);
        assert!(s.browse.opening.is_some());
        wait_for_batch(s);
        assert_eq!(s.tab_count(), 5);
        assert!(s.ws.status.contains("b.pes") && s.ws.status.contains("5/6"));
    }

    #[test]
    fn batch_says_which_file_is_cut_short() {
        let mut h = gallery("cutshort");
        let s = h.state_mut();
        let dir = s.browse.folder.as_ref().unwrap().clone();
        let design = zigzag::document::Document::open(&dir.join("a.pes")).unwrap().plan();
        let whole = zigzag::formats::write_format_with(&design, "vp3", &Default::default()).unwrap();
        std::fs::write(dir.join("b.pes"), pes_bytes()).unwrap();
        std::fs::write(dir.join("a0.vp3"), &whole[..whole.len() - 4]).unwrap();
        s.browse.entries = Some(list(&dir).unwrap().into());
        s.browse_select_all();
        let n = s.browse_selected_files().len();
        s.browse_do(Do::Open);
        wait_for_batch(s);
        assert_eq!(s.tab_count(), n);
        assert!(s.ws.status.contains("a0.vp3 may be damaged") && s.ws.status.starts_with(&format!("{n}/{n}")),
            "{}", s.ws.status);
    }

    #[test]
    #[ignore = "timing batch open"]
    fn batch_open_cost() {
        let dir = scratch("bulk");
        let bytes = pes_bytes();
        for n in [50, 100, 200] {
            let mut s = Studio::with_file(None, None);
            s.library.sort = Sort::Name;
            for i in 0..n {
                std::fs::write(dir.join(format!("file{i:03}.pes")), &bytes).unwrap();
            }
            s.library.open = true;
            s.browse.folder = Some(dir.clone());
            s.browse.entries = Some(list(&dir).unwrap().into());
            s.browse_select_all();
            let now = std::time::Instant::now();
            s.browse_do(Do::Open);
            let dispatch = now.elapsed();
            wait_for_batch(&mut s);
            assert_eq!(s.tab_count(), n);
            eprintln!("{n} files, dispatch {dispatch:?}, total {:?}", now.elapsed());
        }
    }

    #[test]
    fn open_is_primary_with_no_machine_and_opens_each_file_in_a_tab() {
        let mut h = gallery("ordinary");
        h.state_mut().choose_machine(None);
        h.run_steps(3);
        h.get_by_label("b.pes").click();
        h.run_steps(3);
        h.get_by_label("d.pes").click_modifiers(egui::Modifiers::SHIFT);
        h.run_steps(3);
        assert_eq!(selected(&mut h), ["b.pes", "c.pes", "d.pes"]);
        assert!(h.query_by_label("Send to Device…").is_none());
        h.get_all_by_label("Open").find(|n| n.rect().width() >= 70.).unwrap().click();
        h.run_steps(3);
        assert!(!h.state().library.open);
        wait_for_batch(h.state_mut());
        assert_eq!(h.state().tab_count(), 3);
        assert_eq!(h.state().tab_infos().iter().map(|t| t.name.clone()).collect::<Vec<_>>(), ["b", "c", "d"]);
    }

    #[test]
    fn open_from_the_context_menu_keeps_the_selection() {
        let mut h = gallery("menu-open");
        h.get_by_label("a.pes").click();
        h.run_steps(3);
        h.get_by_label("d.pes").click_modifiers(egui::Modifiers::COMMAND);
        h.run_steps(3);
        h.get_by_label("a.pes").click_secondary();
        h.run_steps(3);
        h.get_all_by_label("Open").filter(|n| n.rect().left() > 280.).min_by_key(|n| n.rect().top() as i32).unwrap().click();
        h.run_steps(3);
        assert!(!h.state().library.open);
        wait_for_batch(h.state_mut());
        assert_eq!(h.state().tab_count(), 2);
    }

    /// The Recent tab over a, b and c, opened in that order.
    fn recent_gallery(name: &str) -> (Harness<'static, Studio>, PathBuf) {
        let dir = scratch(name);
        let bytes = pes_bytes();
        let mut s = Studio::with_file(None, None);
        for f in ["a.pes", "b.pes", "c.pes"] {
            std::fs::write(dir.join(f), &bytes).unwrap();
            s.recent.note(&dir.join(f));
        }
        s.open_recent_gallery();
        let mut h = Harness::builder()
            .with_step_dt(1.0 / 60.0)
            .with_size(Vec2::new(1200., 900.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), s);
        wait_for_recent(&mut h);
        (h, dir)
    }

    fn wait_for_recent(h: &mut Harness<'_, Studio>) {
        for _ in 0..200 {
            h.run_steps(1);
            if !h.state().browse.recent_listing {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        h.run_steps(3);
    }

    fn recent_names(h: &Harness<'_, Studio>) -> Vec<(String, bool)> {
        h.state()
            .browse
            .recent_entries
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|e| (e.name.clone(), e.missing))
            .collect()
    }

    #[test]
    fn the_recent_tab_lists_the_newest_first_and_marks_what_is_gone() {
        let (mut h, dir) = recent_gallery("recent-order");
        assert_eq!(h.state().library.tab, Tab::Recent);
        let names: Vec<_> = recent_names(&h).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["c.pes", "b.pes", "a.pes"]);
        h.get_by_label("c.pes");
        // One that's gone is still listed, and said to be.
        std::fs::remove_file(dir.join("b.pes")).unwrap();
        h.state_mut().recent_refresh();
        wait_for_recent(&mut h);
        assert_eq!(
            recent_names(&h),
            [("c.pes".to_string(), false), ("b.pes".to_string(), true), ("a.pes".to_string(), false)]
        );
        // It can't be selected, though everything else is.
        h.state_mut().browse_select_all();
        assert_eq!(selected(&mut h), ["c.pes", "a.pes"]);
        // Remove from Recent takes it off the list.
        h.state_mut().browse_do(Do::Forget(vec![dir.join("b.pes")]));
        wait_for_recent(&mut h);
        assert_eq!(h.state().recent.files().len(), 2);
        assert_eq!(recent_names(&h).len(), 2);
    }

    #[test]
    fn clearing_recent_empties_the_tab_at_once() {
        let (mut h, _dir) = recent_gallery("recent-clear");
        h.state_mut().browse_select_all();
        assert_eq!(selected(&mut h).len(), 3);
        h.state_mut().run_action(crate::commands::Action::ClearRecent);
        assert!(recent_names(&h).is_empty());
        assert!(selected(&mut h).is_empty());
        wait_for_recent(&mut h);
        assert!(recent_names(&h).is_empty());
        assert!(selected(&mut h).is_empty());
    }

    fn right_click_menu(h: &mut Harness<'_, Studio>, name: &str) {
        h.get_by_label(name).click_secondary();
        h.run_steps(3);
    }

    #[test]
    fn remove_from_recent_is_in_every_designs_menu() {
        let (mut h, dir) = recent_gallery("recent-remove");
        h.state_mut().browse_select_all();
        right_click_menu(&mut h, "b.pes");
        h.get_by_label("Remove from Recent").click();
        h.run_steps(3);
        wait_for_recent(&mut h);
        assert!(recent_names(&h).is_empty());
        assert!(h.state().recent.files().is_empty());

        let (mut h, _dir) = recent_gallery("recent-remove-one");
        h.get_by_label("c.pes").click();
        h.run_steps(3);
        right_click_menu(&mut h, "b.pes");
        h.get_by_label("Remove from Recent").click();
        h.run_steps(3);
        wait_for_recent(&mut h);
        let names: Vec<_> = recent_names(&h).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["c.pes", "a.pes"]);
        assert!(dir.join("b.pes").exists());
    }

    #[test]
    fn the_recent_tab_clears_its_history() {
        let (mut h, _dir) = recent_gallery("recent-clear-button");
        h.get_by_label("Clear History").click();
        h.run_steps(3);
        wait_for_recent(&mut h);
        assert!(h.state().recent.files().is_empty());
        assert!(recent_names(&h).is_empty());
        h.get_by_label("Designs you open or save show here.");
        use egui_kittest::kittest::NodeT as _;
        assert!(h.get_by_label("Clear History").accesskit_node().is_disabled());
    }

    #[test]
    fn forget_drops_the_entry_before_the_listing_returns() {
        let (mut h, dir) = recent_gallery("recent-forget");
        h.state_mut().browse_select_all();
        h.state_mut().browse_do(Do::Forget(vec![dir.join("b.pes")]));
        let names: Vec<_> = recent_names(&h).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["c.pes", "a.pes"]);
        assert_eq!(selected(&mut h), ["c.pes", "a.pes"]);
    }

    #[test]
    fn a_late_folder_listing_keeps_the_recent_selection() {
        let (mut h, _dir) = recent_gallery("recent-late");
        let other = scratch("recent-late-folder");
        std::fs::write(other.join("z.pes"), pes_bytes()).unwrap();
        h.state_mut().browse.folder = Some(other);
        h.state_mut().browse_select_all();
        h.state_mut().browse_refresh();
        for _ in 0..200 {
            h.run_steps(1);
            if !h.state().browse.listing {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!h.state().browse.listing);
        assert_eq!(selected(&mut h), ["c.pes", "b.pes", "a.pes"]);
    }

    #[test]
    fn a_late_recent_listing_keeps_the_folder_selection() {
        let mut h = gallery("computer-late");
        h.state_mut().library.tab = Tab::Computer;
        h.state_mut().browse_select_all();
        h.state_mut().recent_refresh();
        wait_for_recent(&mut h);
        assert_eq!(selected(&mut h).len(), 6);
    }

    #[test]
    fn a_recent_design_opens_from_its_tab() {
        for twice in [true, false] {
            let (mut h, _dir) = recent_gallery(if twice { "recent-double" } else { "recent-enter" });
            h.get_by_label("b.pes").click();
            h.run_steps(2);
            assert!(h.state().library.open);
            if twice {
                h.get_by_label("b.pes").click();
            } else {
                h.key_press(egui::Key::Enter);
            }
            h.run_steps(3);
            assert!(!h.state().library.open, "twice={twice}");
            assert_eq!(h.state().ed.doc.name, "b");
        }
    }

    #[test]
    fn double_click_and_enter_open_single_files() {
        for twice in [true, false] {
            let mut h = gallery(if twice { "double" } else { "enter" });
            h.get_by_label("a.pes").click();
            h.run_steps(2);
            assert!(h.state().library.open);
            if twice {
                h.get_by_label("a.pes").click();
            } else {
                h.key_press(egui::Key::Enter);
            }
            h.run_steps(3);
            assert!(!h.state().library.open, "twice={twice}");
            assert_eq!(h.state().ed.doc.name, "a");
        }
    }

    #[test]
    fn a_folder_lists_its_folders_first_then_its_machine_files() {
        let dir = scratch("folders");
        std::fs::create_dir(dir.join("Zebra")).unwrap();
        std::fs::create_dir(dir.join(".hidden")).unwrap();
        std::fs::write(dir.join("b.pes"), b"x").unwrap();
        std::fs::write(dir.join("a.DST"), b"xyz").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        let e = list(&dir).unwrap();
        let names: Vec<_> = order(&e, Sort::Name, false).into_iter().map(|i| e[i].name.clone()).collect();
        assert_eq!(names, ["Zebra", "a.DST", "b.pes"]);
        let by_size: Vec<_> = order(&e, Sort::Size, false).into_iter().map(|i| e[i].name.clone()).collect();
        assert_eq!(by_size, ["Zebra", "a.DST", "b.pes"]);
        assert_eq!(e.iter().find(|e| e.name == "a.DST").unwrap().ext, "dst");
    }

    #[test]
    fn browse_lists_svg_by_name_and_plans_only_for_preview() {
        let dir = scratch("svg");
        let good = dir.join("logo.SVG");
        let bad = dir.join("broken.svg");
        let xml = include_str!("../../examples/badge.svg");
        std::fs::write(&good, xml).unwrap();
        std::fs::write(&bad, "bad").unwrap();
        assert_eq!(list(&dir).unwrap().len(), 2);
        assert!(draw(&bad, 3).1.is_err());
        let (pix, info) = draw(&good, xml.len() as u64);
        assert!(pix.is_some());
        let expected = zigzag::document::Document::open(&good).unwrap().plan();
        assert_eq!(info.unwrap().stitches as usize, expected.stitch_count());
    }

    #[test]
    fn exp_preview_tracks_its_thread_chart() {
        let dir = scratch("exp-chart");
        let path = dir.join("one.exp");
        std::fs::write(&path, [30, 10]).unwrap();
        let preview = || {
            let e = list(&dir).unwrap().into_iter().find(|e| e.path == path).unwrap();
            let stamp = (e.size, e.preview_stamp);
            let (img, info, _) = picture(&path, stamp, Some(&dir.join("keep")));
            assert_eq!(info.unwrap().colors, 1);
            img.unwrap().pixels
        };
        let plain = preview();
        let d = zigzag::design::Design {
            blocks: vec![zigzag::design::Block { color: [255, 0, 0], runs: vec![] }],
            ..Default::default()
        };
        let chart = path.with_extension("inf");
        std::fs::write(&chart, zigzag::formats::more::write_inf(&d)).unwrap();
        assert_ne!(preview(), plain);
        std::fs::remove_file(chart).unwrap();
        assert_eq!(preview(), plain);
    }

    #[test]
    fn a_machine_file_is_drawn_read_and_kept() {
        let dir = scratch("kept");
        let f = dir.join("rect.pes");
        let bytes = pes_bytes();
        std::fs::write(&f, &bytes).unwrap();
        let keep = dir.join("keep");
        let stamp = (bytes.len() as u64, 1);
        let (img, info, wrote) = picture(&f, stamp, Some(&keep));
        assert!(wrote);
        let info = info.unwrap();
        let img = img.expect("a picture");
        assert!(img.size[0].max(img.size[1]) <= THUMB_PX as usize + 12);
        assert!((info.w_mm - 36.0).abs() < 3.0 && (info.h_mm - 16.0).abs() < 3.0, "{info:?}");
        assert!(info.stitches >= 60 && info.colors == 2, "{info:?}");
        // Kept: read back the same without the file.
        std::fs::remove_file(&f).unwrap();
        let (again, info2, wrote2) = picture(&f, stamp, Some(&keep));
        assert!(!wrote2);
        assert_eq!(info2.unwrap(), info);
        assert_eq!(again.unwrap().size, img.size);
    }

    #[test]
    fn a_file_that_isnt_one_says_why_and_that_is_kept_too() {
        let dir = scratch("junk");
        let f = dir.join("junk.pes");
        std::fs::write(&f, b"not at all").unwrap();
        let keep = dir.join("keep");
        let (img, info, wrote) = picture(&f, (10, 1), Some(&keep));
        assert!(wrote);
        assert!(img.is_none() && info.is_err());
        assert_eq!(std::fs::read_dir(&keep).unwrap().count(), 1);
        let (_, again, wrote2) = picture(&f, (10, 1), Some(&keep));
        assert!(!wrote2);
        assert_eq!(again, info);
    }

    #[test]
    fn decode_kept_rejects_corrupt_tags_and_overflowing_lengths() {
        let mut bad_tag = MAGIC.to_vec();
        bad_tag.push(2);
        bad_tag.extend_from_slice(&[0; 24]);
        assert!(decode_kept(&bad_tag).is_none());

        let mut overflow = MAGIC.to_vec();
        overflow.push(0);
        overflow.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_kept(&overflow).is_none());
    }

    #[test]
    fn trim_pics_evicts_by_texture_count_not_total_map_size() {
        let ctx = egui::Context::default();
        let mut ui = BrowseUi::default();
        // More textures than the cap, and many entries with none (pending
        // or failed), which aren't what the cap counts.
        for k in 0..PIC_CAP + 10 {
            let tex = ctx.load_texture(
                format!("t{k}"),
                egui::ColorImage::filled([1, 1], Color32::WHITE),
                egui::TextureOptions::LINEAR,
            );
            ui.pics.insert(
                PathBuf::from(format!("/tex/{k}.pes")),
                Pic {
                    tex: Some(tex),
                    used: k as u64 + 100,
                    ..Pic::default()
                },
            );
        }
        for k in 0..200 {
            ui.pics.insert(
                PathBuf::from(format!("/pending/{k}.pes")),
                Pic {
                    used: k as u64,
                    ..Pic::default()
                },
            );
        }
        // Ten textures go, the ten used longest ago.
        ui.trim_pics();
        let held = ui.pics.values().filter(|p| p.tex.is_some()).count();
        assert_eq!(held, PIC_CAP);
        for k in 0..10 {
            assert!(ui.pics.get(&PathBuf::from(format!("/tex/{k}.pes"))).is_none_or(|p| p.tex.is_none()));
        }
    }
}
