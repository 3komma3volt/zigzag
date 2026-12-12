//! Pictures for lessons, for teachers that can't make one themselves
//! (Claude): `make_picture` asks zigzag.diy (`POST /v1/pictures`, FLUX on
//! Workers AI) for a flat picture of a subject, as the account this
//! computer is signed in with, and keeps it cut down to its subject. The
//! teacher reads it with `reference_shapes` and imports it in a lesson to
//! draw over, as it would a picture it made itself.
//!
//! The server limits who may ask and how often (signed-in accounts, a few a
//! day each); the answer comes on a thread of its own, so the window isn't
//! held while the picture is made.

use super::*;
use serde_json::json;
use std::sync::mpsc;

/// The longest subject the server takes, in characters.
const SUBJECT_MAX: usize = 500;

/// A picture being made: the call it answers, when it came, and the answer.
pub(crate) struct Making {
    call: crate::mcp::Call,
    at: std::time::Instant,
    rx: mpsc::Receiver<crate::mcp::ToolResult>,
}

/// The tool, as the agent is told of it.
pub(crate) fn spec() -> Value {
    json!({
        "name": "make_picture",
        "description": "Make a picture to draw a lesson over, when you can't make one yourself: a flat illustration of `subject` in solid colors on white, made by zigzag.diy (this computer has to be signed in there, in Settings › Account; a few pictures a day each). Takes about ten seconds. The answer is the picture's path: read it with reference_shapes (with the same `colors`), and import it in the lesson with File › Import Reference Image…. Describe only the subject (what it is, its pose, its colors), not the style: that's always flat shapes on white.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "subject": { "type": "string", "description": "What the picture is of, in at most 500 characters, e.g. \"a smiling girl in a red dress walking a green crocodile on a leash\"." },
                "colors": { "type": "integer", "description": "How many colors, 2–8 (default 6). Fewer colors, fewer shapes to draw." }
            },
            "required": ["subject"]
        }
    })
}

/// The subject and colors asked for, or why they can't be.
fn asked(args: &Value) -> Result<(String, u64), String> {
    let subject = args.get("subject").and_then(Value::as_str).map(str::trim).unwrap_or_default();
    if subject.is_empty() {
        return Err("subject is needed: what the picture is of".into());
    }
    if subject.chars().count() > SUBJECT_MAX {
        return Err(format!("describe the subject in at most {SUBJECT_MAX} characters"));
    }
    let colors = match args.get("colors") {
        None | Some(Value::Null) => 6,
        Some(v) => match v.as_u64() {
            Some(n) if (2..=8).contains(&n) => n,
            _ => return Err("colors must be 2–8".into()),
        },
    };
    Ok((subject.to_string(), colors))
}

/// Where pictures are kept: beside the lessons, in the settings folder.
fn folder() -> std::path::PathBuf {
    crate::dock::config_file("pictures").unwrap_or_else(|| std::env::temp_dir().join("zigzag-pictures"))
}

/// Make the picture (a while: off the window's thread): asked of `base` as
/// the account whose device token `device` is, kept in `dir`.
pub(crate) fn make(base: &str, device: &str, args: &Value, dir: &std::path::Path) -> crate::mcp::ToolResult {
    let err = crate::mcp::ToolResult::error;
    let (subject, colors) = match asked(args) {
        Ok(a) => a,
        Err(e) => return err(e),
    };
    let api = match crate::account::session(base, device) {
        Ok(api) => api,
        Err(e) => return err(format!("Couldn't sign in to zigzag.diy to make the picture: {e} Draw the subject from simple shapes instead, without a picture.")),
    };
    let bytes = match api.post_bytes("/v1/pictures", &json!({ "subject": subject, "colors": colors })) {
        Ok(b) => b,
        Err(e) => {
            let then = match e.code.as_str() {
                "picture_cap" | "pictures_busy" | "pictures_off" | "rate" => " Draw the subject from simple shapes instead, without a picture.",
                "moderation" => " Choose another subject.",
                _ => "",
            };
            return err(format!("The picture couldn't be made: {}{then}", e.say()));
        }
    };
    let (png, (w, h)) = match zigzag::trace::crop_to_subject(&bytes) {
        Ok(c) => c,
        Err(e) => return err(format!("zigzag.diy's picture couldn't be read: {e:#}")),
    };
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let name = format!(
        "picture-{}-{}-{}.png",
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()),
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    );
    let path = dir.join(&name);
    let part = dir.join(format!(".{name}.part"));
    if let Err(e) = std::fs::create_dir_all(dir)
        .and_then(|_| std::fs::write(&part, &png))
        .and_then(|_| std::fs::rename(&part, &path))
    {
        let _ = std::fs::remove_file(&part);
        return err(format!("The picture couldn't be kept at {}: {e}", path.display()));
    }
    crate::mcp::ToolResult::json(&json!({
        "path": path.to_string_lossy(),
        "width_px": w,
        "height_px": h,
        "colors": colors,
        "next": format!("Look at it (it's a picture file), then read it with reference_shapes (path, colors {colors}), and import it in the lesson's first step with File › Import Reference Image… before drawing over it."),
    }))
}

impl Studio {
    /// The account to make pictures as, or what to tell the agent.
    fn picture_account(&mut self) -> Result<(String, String), String> {
        let Some(base) = self.share.base.clone().or_else(crate::share::server) else {
            return Err("This copy of ZigZag was built from source and doesn't connect to zigzag.diy, which makes the pictures. Draw the subject from simple shapes, without a picture.".into());
        };
        match self.account.signed_in() {
            Some(a) => Ok((base, a.device)),
            None => Err("This computer isn't signed in to zigzag.diy, which makes the pictures: the person can sign in in Settings › Account (it's free). Until then, draw the subject from simple shapes without a picture.".into()),
        }
    }

    /// `make_picture` from outside the window (a batch, the headless
    /// server): made here and now.
    pub(crate) fn tool_make_picture(&mut self, args: &Value) -> Result<crate::mcp::ToolResult, String> {
        asked(args)?;
        let (base, device) = self.picture_account()?;
        Ok(make(&base, &device, args, &self.pictures_folder()))
    }

    fn pictures_folder(&self) -> std::path::PathBuf {
        #[cfg(test)]
        if let Some(d) = &self.teach.test_pictures {
            return d.clone();
        }
        folder()
    }

    /// `make_picture` from the window's calls: made on a thread of its
    /// own, answered by [`Studio::picture_tick`] when it's there.
    pub(crate) fn picture_start(&mut self, call: crate::mcp::Call, at: std::time::Instant) {
        let refused = if let Some(chat) = self.agent_tab().filter(|_| call.panel) {
            crate::tools::role_refuses(self.agent_role(chat), &call.name)
        } else {
            None
        };
        let ready = match refused {
            Some(no) => Err(no),
            None => asked(&call.args).and_then(|_| self.picture_account()),
        };
        let (base, device) = match ready {
            Ok(r) => r,
            Err(e) => {
                let result = crate::mcp::ToolResult::error(e);
                self.mcp_ui.note(&call.name, &call.args, at, &result);
                self.log_call(&call.name, &call.args, at, &result);
                let _ = call.reply.send(result);
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        let (args, dir, ctx) = (call.args.clone(), self.pictures_folder(), self.egui_ctx.clone());
        let _ = std::thread::Builder::new().name("zigzag-picture".into()).spawn(move || {
            let _ = tx.send(make(&base, &device, &args, &dir));
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
        self.teach.making_pictures.push(Making { call, at, rx });
    }

    /// A picture that's been made, on the canvas of the document its
    /// teacher is talking in.
    fn show_made(&mut self, result: &crate::mcp::ToolResult) {
        let Some(crate::mcp::Content::Text(t)) = result.content.first().filter(|_| !result.is_error) else { return };
        let Ok(v) = serde_json::from_str::<Value>(t) else { return };
        if let (Some(path), Some(i)) = (v["path"].as_str(), self.agent_tab()) {
            let rec = if i == self.tabs.active { self.session.rec } else { self.tabs.list[i].rec };
            self.show_early(std::path::Path::new(path), rec);
        }
    }

    /// Each frame: pictures that are ready, answered.
    pub(crate) fn picture_tick(&mut self) {
        if self.teach.making_pictures.is_empty() {
            return;
        }
        let now = std::time::Instant::now();
        let mut still = Vec::new();
        for m in std::mem::take(&mut self.teach.making_pictures) {
            if now > m.call.deadline {
                continue;
            }
            if m.call.panel
                && (self.agent_tab().is_none()
                    || crate::agent::run_ended_at().is_some_and(|ended| m.call.sent() <= ended))
            {
                let _ = m.call.reply.send(crate::mcp::ToolResult::error("That turn has ended."));
                continue;
            }
            match m.rx.try_recv() {
                Ok(result) => {
                    self.mcp_ui.note(&m.call.name, &m.call.args, m.at, &result);
                    self.log_call(&m.call.name, &m.call.args, m.at, &result);
                    self.show_made(&result);
                    let _ = m.call.reply.send(result);
                }
                Err(mpsc::TryRecvError::Empty) => still.push(m),
                Err(mpsc::TryRecvError::Disconnected) => {
                    let result = crate::mcp::ToolResult::error("The picture couldn't be made.");
                    self.mcp_ui.note(&m.call.name, &m.call.args, m.at, &result);
                    self.log_call(&m.call.name, &m.call.args, m.at, &result);
                    let _ = m.call.reply.send(result);
                }
            }
        }
        self.teach.making_pictures = still;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// zigzag.diy as far as pictures go: device "device-token" signs in;
    /// a picture is a red block on white; the subject "too many" is over
    /// the day's cap. What it was sent is written down.
    fn fake() -> (String, Arc<Mutex<Vec<Value>>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", server.server_addr().to_ip().unwrap().port());
        let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
        let log = sent.clone();
        std::thread::spawn(move || {
            for mut r in server.incoming_requests() {
                let mut body = Vec::new();
                let _ = std::io::Read::read_to_end(r.as_reader(), &mut body);
                let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let url = r.url().to_string();
                log.lock().unwrap().push(json!({ "url": url, "body": b }));
                let json_reply = |status: u16, v: Value| {
                    tiny_http::Response::from_data(v.to_string().into_bytes()).with_status_code(status)
                };
                let reply = match url.as_str() {
                    "/v1/session" if b["device"] == "device-token" => json_reply(200, json!({ "token": "tok" })),
                    "/v1/session" => json_reply(401, json!({ "error": { "code": "device", "message": "Sign in again." } })),
                    "/v1/pictures" if b["subject"] == "too many" => json_reply(
                        429,
                        json!({ "error": { "code": "picture_cap", "message": "That's as many pictures as can be made today. Try again tomorrow." } }),
                    ),
                    "/v1/pictures" => {
                        let r = vectorcraft_trace::Raster::from_fn(100, 100, |x, y| {
                            if (60..80).contains(&x) && (10..30).contains(&y) { [200, 20, 20, 255] } else { [255, 255, 255, 255] }
                        });
                        tiny_http::Response::from_data(r.encode_png())
                    }
                    _ => json_reply(404, json!({})),
                };
                let _ = r.respond(reply);
            }
        });
        (base, sent)
    }

    fn studio(base: &str, signed_in: bool) -> (Studio, std::path::PathBuf) {
        let mut s = Studio::with_file(None, None);
        s.share.base = Some(base.into());
        s.account.file().account =
            signed_in.then(|| crate::account::Account { email: "a@example.com".into(), device: "device-token".into() });
        let dir = std::env::temp_dir().join(format!("zigzag-pictures-test-{}", std::process::id()));
        let dir = dir.join(format!("{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        s.teach.test_pictures = Some(dir.clone());
        (s, dir)
    }

    fn text(r: &crate::mcp::ToolResult) -> String {
        match r.content.first() {
            Some(crate::mcp::Content::Text(t)) => t.clone(),
            _ => String::new(),
        }
    }

    #[test]
    fn a_picture_is_made_as_the_account_and_kept_cut_to_its_subject() {
        let (base, sent) = fake();
        let (mut s, dir) = studio(&base, true);
        let r = s.run_tool("make_picture", &json!({ "subject": "a red block", "colors": 3 }));
        assert!(!r.is_error, "{}", text(&r));
        let v: Value = serde_json::from_str(&text(&r)).unwrap();
        let path = std::path::PathBuf::from(v["path"].as_str().unwrap());
        assert!(path.starts_with(&dir) && path.is_file());
        // Cut down to the 20 px block and a little margin, not the 100 px square.
        assert!(v["width_px"].as_u64().unwrap() < 30, "{v}");
        assert_eq!(v["colors"], 3);
        let asked = sent.lock().unwrap().iter().find(|m| m["url"] == "/v1/pictures").cloned().unwrap();
        assert_eq!(asked["body"], json!({ "subject": "a red block", "colors": 3 }));
        // What it's for comes next: reading it and importing it.
        assert!(v["next"].as_str().unwrap().contains("reference_shapes"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_picture_needs_the_computer_signed_in_and_says_what_to_do_instead() {
        let (base, sent) = fake();
        let (mut s, _) = studio(&base, false);
        let r = s.run_tool("make_picture", &json!({ "subject": "a cat" }));
        assert!(r.is_error);
        assert!(text(&r).contains("Settings › Account") && text(&r).contains("simple shapes"), "{}", text(&r));
        assert!(sent.lock().unwrap().is_empty(), "nothing asked of the server");
    }

    #[test]
    fn the_days_cap_is_passed_on_with_what_to_do_instead() {
        let (base, _) = fake();
        let (mut s, _) = studio(&base, true);
        let r = s.run_tool("make_picture", &json!({ "subject": "too many" }));
        assert!(r.is_error);
        assert!(text(&r).contains("as many pictures as can be made today") && text(&r).contains("simple shapes"), "{}", text(&r));
    }

    #[test]
    fn a_subject_is_needed_short_and_colors_are_two_to_eight() {
        let (base, sent) = fake();
        let (mut s, _) = studio(&base, true);
        assert!(s.run_tool("make_picture", &json!({ "subject": " " })).is_error);
        assert!(s.run_tool("make_picture", &json!({ "subject": "x".repeat(501) })).is_error);
        assert!(s.run_tool("make_picture", &json!({ "subject": "a cat", "colors": 12 })).is_error);
        assert!(sent.lock().unwrap().is_empty());
    }

    #[test]
    fn only_the_teacher_makes_pictures() {
        assert!(crate::tools::teacher_tool("make_picture"));
        assert!(crate::tools::role_refuses(crate::agent::Role::Work, "make_picture").is_some());
        assert!(crate::tools::role_refuses(crate::agent::Role::Teacher, "make_picture").is_none());
    }

    #[test]
    fn the_window_answers_once_the_picture_is_there() {
        let (base, _) = fake();
        let (mut s, dir) = studio(&base, true);
        let (tx, rx) = mpsc::channel();
        let call = crate::mcp::Call {
            name: "make_picture".into(),
            args: json!({ "subject": "a red block" }),
            reply: tx,
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(60),
            panel: false,
            remote: None,
        };
        s.picture_start(call, std::time::Instant::now());
        // Not answered on the spot: the window goes on.
        assert!(rx.try_recv().is_err());
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let r = loop {
            s.picture_tick();
            if let Ok(r) = rx.try_recv() {
                break r;
            }
            assert!(std::time::Instant::now() < until, "no answer");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(!r.is_error, "{}", text(&r));
        assert!(s.teach.making_pictures.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
