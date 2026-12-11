//! zigzag.diy's lettering fonts: the catalogue (`GET /v1/fonts`) lists
//! each family's files at addresses that never change, each with its
//! SHA-256, and a download is kept only when it matches. The catalogue is
//! kept too, so the font menu lists all of it offline (what isn't
//! downloaded marked so). Where they're kept, and how they're fetched, is
//! each app's (see [`FontStore`]).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use serde_json::Value;

use crate::{i18n::tr, tr, trn};

/// One family in the catalogue.
#[derive(Clone, Debug, PartialEq)]
pub struct CatFont {
    pub family: String,
    pub slug: String,
    /// display, serif, handwriting…
    pub category: String,
    pub license: String,
    /// Made for embroidery (single-line fonts for running stitch, say),
    /// rather than an ordinary font that sews well.
    pub embroidery: bool,
    pub variants: Vec<Variant>,
}

/// One font file of a family.
#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    /// normal or italic.
    pub style: String,
    pub weight: u16,
    /// A variable font's weights, least to most.
    pub weights: Option<(u16, u16)>,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

/// The catalogue's families, from its JSON (entries it can't use left out).
pub fn parse_catalogue(v: &Value) -> Vec<CatFont> {
    let Some(list) = v["fonts"].as_array() else {
        return Vec::new();
    };
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    list.iter()
        .filter_map(|f| {
            let variants: Vec<Variant> = f["variants"]
                .as_array()?
                .iter()
                .filter_map(|v| {
                    let url = v["url"].as_str()?;
                    let sha = v["sha256"].as_str()?;
                    // (Only over https, and only a whole hash.)
                    // (This computer only: not `http://127.0.0.1.example.com` or
                    // `http://127.0.0.1:80@example.com`.)
                    let local = url.strip_prefix("http://127.0.0.1").is_some_and(|rest| {
                        rest.starts_with('/')
                            || rest.strip_prefix(':').is_some_and(|p| {
                                let port = p.split('/').next().unwrap_or("");
                                !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
                            })
                    });
                    (url.starts_with("https://") || local).then_some(())?;
                    (sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit())).then_some(())?;
                    let w = v["weights"].as_array();
                    Some(Variant {
                        style: v["style"].as_str().unwrap_or("normal").to_string(),
                        weight: v["weight"].as_u64().unwrap_or(400) as u16,
                        weights: w.and_then(|w| {
                            Some((w.first()?.as_u64()? as u16, w.last()?.as_u64()? as u16))
                        }),
                        url: url.to_string(),
                        size: v["size"].as_u64().unwrap_or(0),
                        sha256: sha.to_ascii_lowercase(),
                    })
                })
                .collect();
            let family = text(f, "family");
            let slug = text(f, "slug");
            // (The slug names a folder: nothing that could leave it.)
            let slug_ok = !slug.is_empty()
                && slug
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
            if family.is_empty() || !slug_ok || variants.is_empty() {
                return None;
            }
            let category = text(f, "category");
            Some(CatFont {
                embroidery: f["embroidery"].as_bool().unwrap_or(false)
                    || matches!(category.as_str(), "embroidery" | "single-line"),
                family,
                slug,
                category,
                license: text(f, "license"),
                variants,
            })
        })
        .collect()
}

/// The files of a family lettering needs: regular, bold and their
/// italics. A variable file covers every weight it has; of static files
/// (Lato comes as eighteen) only the 400 and 700 weights are taken, or
/// the nearest there is to each.
pub fn files_to_fetch(f: &CatFont) -> Vec<&Variant> {
    let mut out: Vec<&Variant> = Vec::new();
    for style in ["normal", "italic"] {
        let of: Vec<&Variant> = f.variants.iter().filter(|v| v.style == style).collect();
        for want in [400u16, 700] {
            let covers = |v: &Variant| match v.weights {
                Some((lo, hi)) => lo <= want && want <= hi,
                None => v.weight == want,
            };
            let pick = of.iter().find(|v| covers(v)).or_else(|| {
                of.iter()
                    .min_by_key(|v| (v.weight as i32 - want as i32).unsigned_abs())
            });
            if let Some(v) = pick
                && !out.iter().any(|o| o.url == v.url)
            {
                out.push(v);
            }
        }
    }
    out
}

/// SHA-256 of `data`, as lowercase hex (FIPS 180-4).
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_be_bytes());
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, c) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// Where a downloaded file is kept: under the family's slug, named by its
/// hash (a new version of the font is a new file).
pub fn cached_path(dir: &Path, f: &CatFont, v: &Variant) -> PathBuf {
    let ext = match v.url.rsplit('.').next() {
        Some(e) if matches!(e, "ttf" | "otf" | "ttc") => e,
        _ => "ttf",
    };
    dir.join(&f.slug).join(format!("{}.{ext}", &v.sha256[..16]))
}

/// The family's files, downloaded with `get` into `dir` where they aren't
/// there yet, each checked against its hash. The files, or why not.
pub fn fetch_family(
    dir: &Path,
    f: &CatFont,
    get: &dyn Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for v in files_to_fetch(f) {
        let path = cached_path(dir, f, v);
        if !path.exists() {
            let bytes = get(&v.url)?;
            if sha256_hex(&bytes) != v.sha256 {
                return Err(tr!(
                    "the download of {font} didn't match the catalogue (it may have been cut short)",
                    font = f.family
                ));
            }
            let folder = path.parent().ok_or("no folder")?;
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
            // (Written beside it and moved into place: a file there is whole.)
            let part = path.with_extension("part");
            std::fs::write(&part, &bytes).map_err(|e| e.to_string())?;
            std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
        }
        out.push(path);
    }
    Ok(out)
}

/// The bundled fonts' list (`fonts/fonts.json`): family and whether it was
/// made for embroidery.
pub fn bundled_list(dir: &Path) -> Vec<(String, bool)> {
    let Ok(text) = std::fs::read_to_string(dir.join("fonts.json")) else {
        return Vec::new();
    };
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    v["fonts"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    Some((
                        f["family"].as_str()?.to_string(),
                        f["embroidery"].as_bool().unwrap_or(false),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Where a font in the menu stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Have {
    /// On this computer (its own, bundled, or downloaded).
    Here,
    /// In the catalogue, not downloaded yet.
    Download,
    /// Downloading now.
    Getting,
}

/// A font as the menu lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct FontItem {
    pub name: String,
    pub have: Have,
    /// Made for embroidery: marked in the menu.
    pub embroidery: bool,
    /// Embrilliance BX stitch-based font (cached so the font menu avoids locking per row).
    pub bx: bool,
    /// Added since ZigZag opened (Add Fonts): marked with a blue dot.
    pub new: bool,
}

/// What the background work reports.
enum Done {
    Catalogue(Result<Value, String>),
    Family(String, Result<Vec<PathBuf>, String>),
}

/// The catalogue, what's downloading, and what came of it.
pub struct FontStore {
    pub catalogue: Vec<CatFont>,
    /// The catalogue was read (from the server or the kept copy).
    catalogue_read: bool,
    asked_catalogue: bool,
    /// The server answered about the catalogue this launch (or couldn't be
    /// reached): until then a font the kept copy lacks may be a new one.
    catalogue_settled: bool,
    /// Bumped whenever the catalogue or in-progress downloads change (invalidates cached font menu).
    catalogue_rev: u64,
    getting: HashSet<String>,
    /// Families that couldn't be downloaded, and why.
    pub failed: HashMap<String, String>,
    /// Families made for embroidery (bundled or in the catalogue).
    embroidery: HashSet<String>,
    tx: mpsc::Sender<Done>,
    rx: mpsc::Receiver<Done>,
    /// Families wanted before the catalogue was read, to look up in it
    /// once it is.
    pub wanted: HashSet<String>,
    /// Per tab (its record), the fonts its document named that weren't
    /// here when it was read: drawn in a stand-in until they are.
    pub stand_in: HashMap<u32, Vec<String>>,
    /// Lettering set in a font that wasn't here yet: measured in a
    /// stand-in, so set again (its size worked out anew) once it's here.
    pub reset: HashSet<(u32, String)>,
    /// What to tell about a font that can't be had.
    pub warning: Option<FontWarning>,
    /// Fonts already warned about (once a launch each).
    pub warned: HashSet<String>,
    /// Planning waits for fonts on their way until then (not for long: a
    /// slow line shouldn't keep the stitches from showing).
    pub hold_until: Option<std::time::Instant>,
    /// For tests: where files come from instead of the network.
    #[allow(clippy::type_complexity)]
    pub get: Option<std::sync::Arc<dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync>>,
    /// Where downloads and the catalogue are kept (each app's own folder).
    pub dir: Option<PathBuf>,
    /// The server whose catalogue this is (none: a copy that doesn't reach
    /// one, built from source).
    pub server: Option<String>,
    /// How files are fetched: through the server client's transport unless
    /// the app has a way of its own.
    pub fetch: fn(&str) -> Result<Vec<u8>, String>,
}

impl Default for FontStore {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        let embroidery = crate::svg::bundled_font_dir()
            .map(|d| bundled_list(&d))
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, e)| *e)
            .map(|(f, _)| f.to_lowercase())
            .collect();
        FontStore {
            catalogue: Vec::new(),
            catalogue_read: false,
            catalogue_settled: false,
            catalogue_rev: 0,
            asked_catalogue: false,
            getting: HashSet::new(),
            failed: HashMap::new(),
            embroidery,
            tx,
            rx,
            wanted: HashSet::new(),
            stand_in: HashMap::new(),
            reset: HashSet::new(),
            warning: None,
            warned: HashSet::new(),
            hold_until: None,
            get: None,
            dir: None,
            server: None,
            fetch: super::get_url,
        }
    }
}

/// What came in since last asked.
#[derive(Debug, Default, PartialEq)]
pub struct Arrived {
    /// Families downloaded and added.
    pub fonts: Vec<String>,
    /// Families that couldn't be, with why.
    pub failed: Vec<(String, String)>,
    /// The catalogue came (or was found not to).
    pub catalogue: bool,
}

impl FontStore {
    fn dir(&self) -> Option<PathBuf> {
        self.dir.clone()
    }

    fn getter(&self) -> std::sync::Arc<dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync> {
        self.get
            .clone()
            .unwrap_or_else(|| std::sync::Arc::new(self.fetch))
    }

    /// The catalogue: the kept copy at once, and a fresh one from the
    /// server in the background (once a launch).
    pub fn want_catalogue(&mut self) {
        // (A copy built from source has the fonts beside it, and no more:
        // not even a catalogue an official copy kept, whose fonts come from
        // zigzag.diy. Tests answer for the server themselves.)
        let Some(server) = self.server.clone()
            .or_else(|| self.get.is_some().then(|| super::SERVER.to_string()))
        else {
            // (Nothing more is coming: what isn't here is missing, and
            // nothing waits for a catalogue to say so.)
            self.catalogue_read = true;
            self.catalogue_settled = true;
            return;
        };
        if !self.catalogue_read
            && let Some(d) = self.dir()
            && let Ok(text) = std::fs::read_to_string(d.join("catalogue.json"))
            && let Ok(v) = serde_json::from_str::<Value>(&text)
        {
            self.set_catalogue(&v);
        }
        if self.asked_catalogue {
            return;
        }
        self.asked_catalogue = true;
        let tx = self.tx.clone();
        let get = self.getter();
        let url = format!("{server}/v1/fonts");
        std::thread::spawn(move || {
            let v = get(&url).and_then(|b| {
                serde_json::from_slice::<Value>(&b).map_err(|_| "unreadable catalogue".into())
            });
            let _ = tx.send(Done::Catalogue(v));
        });
    }

    pub fn set_catalogue(&mut self, v: &Value) {
        self.catalogue = parse_catalogue(v);
        self.catalogue_read = true;
        self.catalogue_rev += 1;
        for f in &self.catalogue {
            if f.embroidery {
                self.embroidery.insert(f.family.to_lowercase());
            }
        }
    }

    pub fn catalogue_rev(&self) -> u64 {
        self.catalogue_rev
    }

    pub fn find(&self, family: &str) -> Option<&CatFont> {
        self.catalogue
            .iter()
            .find(|f| f.family.eq_ignore_ascii_case(family))
    }

    /// Whether what the catalogue lacks is known to be missing: the server
    /// has answered this launch, or couldn't be reached. (The copy kept
    /// from last time may be older than a font a design names.)
    pub fn catalogue_known(&self) -> bool {
        self.catalogue_settled
    }

    /// Download `family` (in the background) unless it's on its way.
    /// False if the catalogue doesn't have it.
    pub fn fetch(&mut self, family: &str) -> bool {
        let Some(f) = self.find(family).cloned() else {
            return false;
        };
        if !self.getting.insert(f.family.clone()) {
            return true;
        }
        self.catalogue_rev += 1;
        self.failed.remove(&f.family);
        let Some(dir) = self.dir() else {
            self.getting.remove(&f.family);
            self.catalogue_rev += 1;
            self.failed
                .insert(f.family.clone(), tr("there's no settings folder to keep it in").into());
            return true;
        };
        let tx = self.tx.clone();
        let get = self.getter();
        std::thread::spawn(move || {
            let r = fetch_family(&dir, &f, &*get);
            let _ = tx.send(Done::Family(f.family.clone(), r));
        });
        true
    }

    pub fn getting(&self, family: &str) -> bool {
        self.getting.iter().any(|f| f.eq_ignore_ascii_case(family))
    }

    pub fn busy(&self) -> bool {
        !self.getting.is_empty()
    }

    /// Take in what the background work finished: downloaded fonts are
    /// added for lettering, the catalogue is kept.
    pub fn poll(&mut self) -> Arrived {
        let mut out = Arrived::default();
        while let Ok(d) = self.rx.try_recv() {
            match d {
                Done::Catalogue(r) => {
                    out.catalogue = true;
                    self.catalogue_settled = true;
                    match r {
                        Ok(v) if v["fonts"].is_array() => {
                            self.set_catalogue(&v);
                            if let Some(d) = self.dir() {
                                let _ = std::fs::create_dir_all(&d);
                                let _ = std::fs::write(d.join("catalogue.json"), v.to_string());
                            }
                        }
                        // (Offline: the kept copy, if any, stands.)
                        _ => self.catalogue_read = true,
                    }
                }
                Done::Family(family, r) => {
                    if self.getting.remove(&family) {
                        self.catalogue_rev += 1;
                    }
                    match r {
                        Ok(files) => {
                            crate::svg::add_fonts(&files);
                            out.fonts.push(family);
                        }
                        Err(why) => {
                            self.failed.insert(family.clone(), why.clone());
                            out.failed.push((family, why));
                        }
                    }
                }
            }
        }
        out
    }

    pub fn is_embroidery(&self, family: &str) -> bool {
        self.embroidery.contains(&family.to_lowercase())
    }

    /// The font menu's list: the fonts here, and the catalogue's others
    /// (marked to download), sorted by name.
    pub fn menu(&self, here: &[String]) -> Vec<FontItem> {
        let bx_names: HashSet<String> = crate::formats::bx::names()
            .into_iter()
            .map(|n| n.to_lowercase())
            .collect();
        let mut out: Vec<FontItem> = here
            .iter()
            .map(|n| {
                let bx = bx_names.contains(&n.to_lowercase());
                FontItem {
                    name: n.clone(),
                    have: Have::Here,
                    embroidery: self.is_embroidery(n) || bx,
                    bx,
                    new: false,
                }
            })
            .collect();
        let have: HashSet<String> = here.iter().map(|n| n.to_lowercase()).collect();
        for f in &self.catalogue {
            if !have.contains(&f.family.to_lowercase()) {
                out.push(FontItem {
                    name: f.family.clone(),
                    have: if self.getting(&f.family) {
                        Have::Getting
                    } else {
                        Have::Download
                    },
                    embroidery: f.embroidery || self.is_embroidery(&f.family),
                    bx: false,
                    new: false,
                });
            }
        }
        out.sort_by_key(|i| i.name.to_lowercase());
        out
    }
}

/// Of the lettering fonts `named`, those another device can't get: neither
/// bundled with ZigZag nor in zigzag.diy's catalogue (fonts this computer
/// has of its own, which aren't ours to pass on). Nothing is said while the
/// catalogue isn't known (offline, at first), rather than guess.
pub fn only_here(named: &[String], bundled: &[String], catalogue: &[CatFont], known: bool) -> Vec<String> {
    if !known {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for f in named {
        let shared = bundled.iter().any(|b| b.eq_ignore_ascii_case(f))
            || catalogue.iter().any(|c| c.family.eq_ignore_ascii_case(f));
        if !shared && !out.iter().any(|o| o.eq_ignore_ascii_case(f)) {
            out.push(f.clone());
        }
    }
    out
}

/// What the Share panel says about such fonts.
pub fn only_here_note(fonts: &[String]) -> String {
    let names = match fonts {
        [one] => one.clone(),
        [rest @ .., last] => tr!(
            "{list} and {last}",
            list = rest.iter().map(String::as_str).collect::<Vec<_>>().join(", "),
            last = last
        ),
        [] => String::new(),
    };
    trn!(
        "The lettering is in a font only this computer has ({names}). Elsewhere it's shown in a font like it until that one's installed. The machine files sew the same either way.",
        "The lettering is in fonts only this computer has ({names}). Elsewhere it's shown in fonts like them until they're installed. The machine files sew the same either way.",
        n = fonts.len(),
        names = names
    )
}

/// A font that can't be had, said in a dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct FontWarning {
    pub family: String,
    pub title: String,
    pub body: String,
    /// A download that failed can be tried again.
    pub retry: bool,
}


#[cfg(test)]
mod tests {
    use super::*;

    /// With no server (a copy built from source), a font that isn't here
    /// is known to be missing at once: nothing waits for a catalogue that
    /// isn't coming.
    #[test]
    fn with_no_server_the_catalogue_is_settled_at_once() {
        let mut s = FontStore::default();
        (s.server, s.get) = (None, None);
        assert!(!s.catalogue_known());
        s.want_catalogue();
        assert!(s.catalogue_known());
        assert!(!s.fetch("No Such Font") && !s.busy());
        assert!(!s.poll().catalogue, "and nothing was asked for");
    }
}
