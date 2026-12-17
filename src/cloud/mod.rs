//! zigzag.diy, ZigZag's server: the client every feature that uses it
//! goes through (signing in, Cloud Designs, sharing, fonts, support),
//! and the way its requests are carried, which is each app's own: the
//! system's `curl` on Mac, Windows and Linux, which handles every proxy
//! and certificate store the computer has; on iPad, URLSession (an iPad
//! can't run programs, and a TLS library of our own would change the
//! app's export compliance). Set with [`set_transport`].

pub mod account;
pub mod designs;
pub mod fonts;
pub mod share;

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde_json::{Value, json};

use crate::i18n::tr;
use crate::tr;

/// ZigZag's server.
pub const SERVER: &str = "https://api.zigzag.diy";

/// A request, as a transport carries it.
pub struct Request {
    pub method: String,
    /// The whole address.
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// Its content type and bytes.
    pub body: Option<(String, Vec<u8>)>,
    /// How long it may take, all told.
    pub max_time: std::time::Duration,
}

/// What carries requests to the server: the answer's status and body, or
/// why there was none (couldn't connect, timed out).
pub trait Transport: Send + Sync {
    fn send(&self, req: &Request) -> Result<(u16, Vec<u8>), String>;
}

static TRANSPORT: RwLock<Option<Arc<dyn Transport>>> = RwLock::new(None);

/// Carry requests with `t` from now on.
pub fn set_transport(t: Arc<dyn Transport>) {
    *TRANSPORT.write().unwrap() = Some(t);
}

fn transport() -> Arc<dyn Transport> {
    if let Some(t) = TRANSPORT.read().unwrap().clone() {
        return t;
    }
    Arc::new(Curl { program: || "curl" })
}

/// Requests through the system's `curl`, run as `program` names it (a
/// desktop lesson rehearsing names one that isn't there, so nothing's
/// reached).
pub struct Curl {
    pub program: fn() -> &'static str,
}

// Conditional asset downloads must also work with servers that return
// a strong ETag but do not yet enforce If-Match on GET. Only these requests
// include headers. Suppress proxy handshakes and skip interim responses.
fn matching_body<'a>(mut reply: &'a [u8], wanted: &str) -> Option<&'a [u8]> {
    loop {
        let end = reply.windows(4).position(|w| w == b"\r\n\r\n")?;
        let mut lines = std::str::from_utf8(&reply[..end]).ok()?.lines();
        let status = lines
            .next()?
            .strip_prefix("HTTP/")?
            .split_whitespace()
            .nth(1)?;
        reply = &reply[end + 4..];
        if status.starts_with('1') {
            continue;
        }
        let mut tags = lines.filter_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("etag").then(|| v.trim())
        });
        return (status == "200" && tags.next()? == wanted && tags.next().is_none())
            .then_some(reply);
    }
}

impl Transport for Curl {
    fn send(&self, req: &Request) -> Result<(u16, Vec<u8>), String> {
        use std::process::{Command, Stdio};
        let mut config = String::new();
        // (As curl reads a quoted value: a line break in one would start
        // another option.)
        let quote = |s: &str| {
            s.replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n")
                .replace('\r', "\\r")
                .replace('\t', "\\t")
        };
        config.push_str(&format!("url = \"{}\"\n", quote(&req.url)));
        for (k, v) in &req.headers {
            config.push_str(&format!("header = \"{}: {}\"\n", quote(k), quote(v)));
        }
        // The body from a file only this user can read (stdin has the config).
        let body_file = match &req.body {
            Some((ctype, bytes)) => {
                config.push_str(&format!("header = \"Content-Type: {}\"\n", quote(ctype)));
                let f = temp_file();
                write_private_bytes(&f, bytes).map_err(|e| e.to_string())?;
                config.push_str(&format!("data-binary = \"@{}\"\n", quote(&f.to_string_lossy())));
                Some(f)
            }
            None => None,
        };
        let max_time = req.max_time.as_secs().max(1).to_string();
        let mut cmd = Command::new((self.program)());
        let expected = req.headers.iter()
            .find(|(k, _)| req.method == "GET" && k.eq_ignore_ascii_case("if-match"));
        if expected.is_some() {
            cmd.args(["--include", "--suppress-connect-headers"]);
        }
        cmd.args(["--silent", "--show-error", "--request", &req.method])
            .args([
                "--proto",
                "=https,http",
                "--connect-timeout",
                "20",
                "--max-time",
                &max_time,
                // (An answer is a little JSON, or a design or its
                // picture: never more than this.)
                "--max-filesize",
                "64000000",
            ])
            .args([
                "--user-agent",
                concat!("ZigZag/", env!("CARGO_PKG_VERSION")),
            ])
            .args(["--write-out", "\n%{http_code}", "--config", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let result = (|| {
            let mut child = cmd.spawn().map_err(|e| format!("curl: {e}"))?;
            {
                use std::io::Write;
                let mut stdin = child.stdin.take().ok_or_else(|| "curl".to_string())?;
                stdin
                    .write_all(config.as_bytes())
                    .map_err(|e| e.to_string())?;
            }
            let out = child.wait_with_output().map_err(|e| e.to_string())?;
            // (The answer, then a line with the status: `--write-out`.)
            let cut = out.stdout.iter().rposition(|&b| b == b'\n');
            let (reply, code) = match cut {
                Some(i) => (out.stdout[..i].to_vec(), &out.stdout[i + 1..]),
                None => (Vec::new(), &out.stdout[..]),
            };
            let status: u16 = String::from_utf8_lossy(code).trim().parse().unwrap_or(0);
            if !out.status.success() || status == 0 {
                let why = String::from_utf8_lossy(&out.stderr)
                    .trim()
                    .trim_start_matches("curl: ")
                    .to_string();
                return Err(if why.is_empty() { tr("no answer").into() } else { why });
            }
            if let Some((_, tag)) = expected {
                if (200..300).contains(&status) {
                    return Ok(match matching_body(&reply, tag) {
                        Some(body) => (status, body.to_vec()),
                        None => (412, Vec::new()),
                    });
                }
                // Use the status when the response also includes HTTP headers.
                return Ok((status, Vec::new()));
            }
            Ok((status, reply))
        })();
        if let Some(f) = body_file {
            let _ = std::fs::remove_file(f);
        }
        result
    }
}

fn temp_file() -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    std::env::temp_dir().join(format!(
        "zigzag-share-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

fn write_private_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_private_file(path, bytes, false)
}

/// `synced`: on disk before this returns (where the volume can do that).
fn write_private_file(path: &Path, bytes: &[u8], synced: bool) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    #[cfg(not(target_arch = "wasm32"))]
    if synced
        && let Err(e) = f.sync_all()
        && !crate::safe_write::sync_unsupported(&e)
    {
        return Err(e);
    }
    let _ = synced;
    Ok(())
}

/// The bytes at `url` (a whole address, as the font catalogue gives),
/// through the transport.
pub fn get_url(url: &str) -> Result<Vec<u8>, String> {
    let req = Request {
        method: "GET".into(),
        url: url.to_string(),
        headers: Vec::new(),
        body: None,
        max_time: std::time::Duration::from_secs(120),
    };
    match transport().send(&req)? {
        (s, body) if (200..300).contains(&s) => Ok(body),
        (s, _) => Err(tr!("zigzag.diy answered {status}.", status = s)),
    }
}

/// Write `text` to `path` whole (beside it, then in its place), readable
/// by this user only: what holds a secret (a guest's, a session's).
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // (Never through a link put where the file goes.)
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "cannot replace a symbolic link"));
    }
    let tmp = path.with_extension("tmp");
    // (A crash can leave one: gone first, so a link there can't take the write.)
    let _ = std::fs::remove_file(&tmp);
    // On disk before it takes the old file's place: a power cut right
    // after can't leave the file empty, and a guest's secret with it gone.
    let written =
        write_private_file(&tmp, text.as_bytes(), true).and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written?;
    // (And its name in the folder. Where a folder can't be synced, the
    // file is in place all the same.)
    #[cfg(unix)]
    if let Some(dir) = path.parent()
        && let Ok(d) = std::fs::File::open(dir)
    {
        let _ = d.sync_all();
    }
    Ok(())
}

/// A path segment, percent-encoded.
pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[derive(Debug)]
pub struct Refused {
    pub status: u16,
    pub code: String,
    pub message: String,
}

impl Refused {
    pub fn say(&self) -> String {
        if self.status == 0 {
            tr!("Couldn't reach zigzag.diy ({error}).", error = self.message)
        } else {
            self.message.clone()
        }
    }
}

pub struct Api {
    pub base: String,
    token: Option<String>,
}

impl Api {
    pub fn new(base: &str) -> Api {
        Api {
            base: base.trim_end_matches('/').into(),
            token: None,
        }
    }

    /// One call: JSON back, or why not.
    pub fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<(&str, &[u8])>,
        headers: &[(&str, &str)],
    ) -> Result<Value, Refused> {
        let (status, reply) = self.raw(method, path, body, headers)?;
        if (200..300).contains(&status) {
            if reply.is_empty() {
                return Ok(Value::Null);
            }
            serde_json::from_slice(&reply).map_err(|e| Refused {
                status: 0,
                code: "network".into(),
                message: e.to_string(),
            })
        } else {
            let v: Value = serde_json::from_slice(&reply).unwrap_or(Value::Null);
            Err(Refused {
                status,
                code: v["error"]["code"].as_str().unwrap_or("").into(),
                message: v["error"]["message"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| tr!("zigzag.diy answered {status}.", status = status)),
            })
        }
    }

    fn put_plan(&self, id: &str, etag: &str, plan: &[u8]) -> Result<(), Refused> {
        let path = format!("/v1/assets/{id}/plan");
        send_plan(plan, |bytes| {
            self.call(
                "PUT",
                &path,
                Some(("application/octet-stream", bytes)),
                &[("X-Design-Etag", etag)],
            ).map(|_| ())
        })
    }

    /// A file's bytes (a design, a picture), or why not.
    pub fn fetch(&self, path: &str) -> Result<Vec<u8>, Refused> {
        self.fetch_with_headers(path, &[])
    }

    /// Download only the saved revision the user selected.
    pub fn fetch_version(&self, path: &str, etag: &str) -> Result<Vec<u8>, Refused> {
        if etag.is_empty() || !etag.bytes().all(|b| b.is_ascii_graphic() && b != b'"') {
            return Err(Refused {
                status: 412,
                code: "changed".into(),
                message: String::new(),
            });
        }
        self.fetch_with_headers(path, &[("If-Match", &format!("\"{etag}\""))])
    }

    fn fetch_with_headers(&self, path: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, Refused> {
        let (status, reply) = self.raw("GET", path, None, headers)?;
        if (200..300).contains(&status) {
            return Ok(reply);
        }
        let v: Value = serde_json::from_slice(&reply).unwrap_or(Value::Null);
        Err(Refused {
            status,
            code: v["error"]["code"].as_str().unwrap_or("").into(),
            message: v["error"]["message"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| tr!("zigzag.diy answered {status}.", status = status)),
        })
    }

    /// A POST of `v` whose answer is a file's bytes (a picture), or why not.
    pub fn post_bytes(&self, path: &str, v: &Value) -> Result<Vec<u8>, Refused> {
        let (status, reply) = self.raw("POST", path, Some(("application/json", v.to_string().as_bytes())), &[])?;
        if (200..300).contains(&status) {
            return Ok(reply);
        }
        let v: Value = serde_json::from_slice(&reply).unwrap_or(Value::Null);
        Err(Refused {
            status,
            code: v["error"]["code"].as_str().unwrap_or("").into(),
            message: v["error"]["message"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| tr!("zigzag.diy answered {status}.", status = status)),
        })
    }

    /// One call: the status and the bytes of the answer. The session token
    /// and the address go to curl on its standard input (`--config -`), not
    /// its command line, where other users' programs could read them.
    fn raw(
        &self,
        method: &str,
        path: &str,
        body: Option<(&str, &[u8])>,
        headers: &[(&str, &str)],
    ) -> Result<(u16, Vec<u8>), Refused> {
        let mut all: Vec<(String, String)> = Vec::new();
        if let Some(t) = &self.token {
            all.push(("Authorization".into(), format!("Bearer {t}")));
        }
        all.extend(headers.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let req = Request {
            method: method.to_string(),
            url: format!("{}{}", self.base, path),
            headers: all,
            body: body.map(|(t, b)| (t.to_string(), b.to_vec())),
            // Two minutes, and longer for a big upload on a slow line (as
            // if at 20 kB a second).
            max_time: std::time::Duration::from_secs(120 + body.map_or(0, |b| b.1.len()) as u64 / 20_000),
        };
        transport().send(&req).map_err(|m| Refused {
            status: 0,
            code: "network".into(),
            message: m,
        })
    }

    pub fn json(&self, method: &str, path: &str, v: &Value) -> Result<Value, Refused> {
        self.call(
            method,
            path,
            Some(("application/json", v.to_string().as_bytes())),
            &[],
        )
    }

    /// The session it has, to use again; and one from before, to use.
    pub fn session(&self) -> Option<String> {
        self.token.clone()
    }
    pub fn set_session(&mut self, token: Option<String>) {
        self.token = token;
    }

    /// A session: for this computer's account (its device token), for the
    /// guest whose secret this is, or for a new guest (then its secret is
    /// handed to `keep` before anything else happens).
    pub fn sign_in(&mut self, cred: &Cred, keep: &dyn Fn(String)) -> Result<(), Refused> {
        let v = match cred {
            Cred::Device(device) => {
                self.json("POST", "/v1/session", &json!({ "device": device }))?
            }
            Cred::Guest(Some(secret)) => {
                self.json("POST", "/v1/session", &json!({ "guest": secret }))?
            }
            Cred::Guest(None) => {
                let v = self.json("POST", "/v1/guest", &json!({}))?;
                if let Some(s) = v["secret"].as_str() {
                    keep(s.to_string());
                }
                v
            }
        };
        self.token = v["token"].as_str().map(String::from);
        if self.token.is_none() {
            return Err(Refused {
                status: 500,
                code: "session".into(),
                message: tr("zigzag.diy didn't sign this computer in.").into(),
            });
        }
        Ok(())
    }
}

/// Who the app is to the server: this computer's account, or its guest.
#[derive(Clone, Debug)]
pub enum Cred {
    /// Signed in (Settings › Account): the device token that renews it.
    Device(String),
    /// Not signed in: the guest's secret, or none yet (one is made).
    Guest(Option<String>),
}

/// A fingerprint of the design's text (FNV-1a): enough to tell it changed.
pub fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// What an upload is made from: the design as saved, and what its
/// picture and stitch plan are drawn from (slow, so made on the job's
/// thread by [`UploadParts::make`]).
pub struct UploadParts {
    svg: String,
    stitched: Option<(
        crate::design::Design,
        [u8; 3],
        crate::formats::ExportOptions,
    )>,
}

impl UploadParts {
    pub fn new(svg: String, stitched: Option<(crate::design::Design, [u8; 3], crate::formats::ExportOptions)>) -> UploadParts {
        UploadParts { svg, stitched }
    }

    /// The design alone: no picture or stitch plan (they'd be of something
    /// other than `svg`).
    pub fn design_only(mut self) -> UploadParts {
        self.stitched = None;
        self
    }

    /// The upload: the picture drawn and the plan written (slow for a
    /// big design, so on the job's thread).
    pub fn make(self) -> Upload {
        let (picture, plan) = match &self.stitched {
            Some((design, cloth, export)) => {
                let opt = crate::formats::preview::PreviewOptions {
                    hoop_mm: None,
                    background: *cloth,
                    show_jumps: false,
                    ..Default::default()
                };
                (
                    crate::formats::preview::render_png(design, &opt, 1200).ok(),
                    Some(crate::formats::plan::write(design, export)),
                )
            }
            None => (None, None),
        };
        Upload {
            svg: self.svg,
            picture,
            plan,
        }
    }
}

/// What's uploaded: the design and what's made from it.
pub struct Upload {
    /// The design as ZigZag saves it.
    pub svg: String,
    /// Its picture (PNG), when it has stitches.
    pub picture: Option<Vec<u8>>,
    /// Its stitch plan (`formats::plan`), when it has stitches.
    pub plan: Option<Vec<u8>>,
}

/// Older exporters reject extra bytes after the geometry. Only for that
/// refusal, retry the same revision with the original plan layout. The
/// editable SVG always keeps the full thread records.
fn send_plan(plan: &[u8], mut put: impl FnMut(&[u8]) -> Result<(), Refused>) -> Result<(), Refused> {
    let mut current = std::borrow::Cow::Borrowed(plan);
    loop {
        match put(&current) {
            Err(e) if e.status == 400 && e.code == "plan"
                && e.message.ends_with("the plan file has more after its end") => {
                let Some(legacy) = crate::formats::plan::older_vp3_plan(&current) else {
                    return Err(e);
                };
                current = std::borrow::Cow::Owned(legacy);
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vp3_plan_retries_only_the_legacy_exporters_trailing_data_error() {
        use crate::design::{Block, Design};
        use crate::formats::{ExportOptions, plan, read::Vp3Thread};
        let mut d = Design::default();
        let t = Vp3Thread::parse("AgESNnICAFqbNlEDASoHHg==").unwrap();
        d.blocks.push(Block { color: t.color(), runs: Vec::new() });
        let opt = ExportOptions::default();
        let plain = plan::write(&d, &opt);
        d.vp3_threads.insert(0, t);
        let full = plan::write(&d, &opt);
        let refusal = |status| Refused {
            status,
            code: "plan".into(),
            message: "That isn't a stitch plan: the plan file has more after its end".into(),
        };
        let mut sent = Vec::new();
        send_plan(&full, |b| {
            sent.push(b.to_vec());
            if b == full { Err(refusal(400)) } else { Ok(()) }
        }).unwrap();
        assert_eq!(sent, [full.clone(), plain.clone()]);
        d.vp3_threads.get_mut(&0).unwrap().label = Some(crate::formats::read::FileThread {
            number: "123".into(), ..Default::default()
        });
        let named = plan::write(&d, &opt);
        sent.clear();
        send_plan(&named, |b| {
            sent.push(b.to_vec());
            if b == plain { Ok(()) } else { Err(refusal(400)) }
        }).unwrap();
        assert_eq!(sent, [named, full.clone(), plain.clone()]);
        for (bytes, status) in [(&full, 412), (&plain, 400)] {
            let mut tries = 0;
            let err = send_plan(bytes, |_| {
                tries += 1;
                Err(refusal(status))
            }).unwrap_err();
            assert_eq!((tries, err.status), (1, status));
        }
    }

    /// A secret's file is written whole, for this user only, never through
    /// a link put in its place, and leaves no temporary file behind.
    #[test]
    fn a_private_file_is_swapped_in_whole() {
        let dir = std::env::temp_dir().join(format!("zigzag-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("deep").join("shares.json");
        write_private(&path, "one").unwrap();
        write_private(&path, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        assert!(!path.with_extension("tmp").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            let (elsewhere, link) = (dir.join("elsewhere"), dir.join("link.json"));
            std::fs::write(&elsewhere, "theirs").unwrap();
            std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
            assert!(write_private(&link, "ours").is_err());
            assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "theirs");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn conditional_download_matches_final_strong_etag_only() {
        let raw = b"HTTP/1.1 103 Early Hints\r\n\r\nHTTP/2 200\r\nETag: \"v1\"\r\n\r\n<svg/>";
        assert_eq!(matching_body(raw, "\"v1\""), Some(&b"<svg/>"[..]));
        assert!(matching_body(raw, "\"v2\"").is_none());
        assert!(matching_body(b"HTTP/2 200\r\n\r\n<svg/>", "\"v1\"").is_none());
        assert!(matching_body(b"HTTP/2 200\r\nETag: W/\"v1\"\r\n\r\n<svg/>", "\"v1\"").is_none());
    }
}
