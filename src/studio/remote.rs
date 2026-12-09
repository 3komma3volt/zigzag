//! Agents elsewhere: Claude.ai's connectors, cloud agents and the like,
//! signed in at zigzag.diy (zigzag-server's `oauth.ts`), reach the design
//! in front through zigzag.diy's relay (its `relay.ts`) while
//! Settings › Agent › Allow Remote Agents is on and this computer is
//! signed in.
//!
//! Nothing here listens: a thread asks zigzag.diy for calls (a long poll,
//! through curl like every other request the app makes), puts each one in
//! the same queue the studio's MCP server fills, with what the person
//! allowed that agent (`tools::Scope`), and sends the answer back. What a
//! remote agent may use is decided here, by `tools::remote_tool`, not by
//! the server. The window starts and stops it every frame from the setting
//! and the sign-in (`Studio::keep_remote`), so nothing else has to.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::mcp::{Call, ToolResult};
use crate::share::{Api, Cred, Refused};
use crate::tools::Scope;

/// How long a call waits for the window (the server waits 170 s for it).
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_secs(160);
/// Waits after a failed request: doubling from the first to the last.
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_LAST: Duration = Duration::from_secs(60);

/// How the connection is going, for Settings and the MCP chip.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Connecting,
    /// zigzag.diy is passing agents' calls on.
    Open,
    /// It couldn't connect, and says why; it keeps trying.
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub state: State,
    /// The agent that called last, and when.
    pub last_agent: Option<(String, Instant)>,
    pub calls: u64,
}

/// The connection to zigzag.diy's relay, while it's wanted. Dropping it
/// stops it (and tells zigzag.diy this ZigZag has gone).
pub struct Remote {
    rx: Receiver<Call>,
    pending: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    pub status: Arc<Mutex<Status>>,
    /// Who it's for: a different sign-in means another connection.
    pub device_token: String,
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Remote {
    /// Connect as the computer signed in with `device_token`, offering
    /// `tools` (the remote lists for each scope).
    pub fn start(
        base: String,
        device_token: String,
        tools: (Value, Value),
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Remote {
        let (tx, rx) = mpsc::channel();
        let pending = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(Status::default()));
        let link = Link {
            base,
            cred: Cred::Device(device_token.clone()),
            device: device_id(),
            tools,
            tx,
            pending: pending.clone(),
            stop: stop.clone(),
            status: status.clone(),
            wake: Arc::new(wake),
        };
        let _ = std::thread::Builder::new()
            .name("remote-agents".into())
            .spawn(move || link.run());
        Remote {
            rx,
            pending,
            stop,
            status,
            device_token,
        }
    }

    pub fn has_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire) > 0
    }

    pub fn try_recv(&self) -> Option<Call> {
        let call = self.rx.try_recv().ok()?;
        self.pending.fetch_sub(1, Ordering::AcqRel);
        Some(call)
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// The polling thread's side.
struct Link {
    base: String,
    cred: Cred,
    device: String,
    tools: (Value, Value),
    tx: Sender<Call>,
    pending: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<Status>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Link {
    fn set(&self, f: impl FnOnce(&mut Status)) {
        if let Ok(mut s) = self.status.lock() {
            f(&mut s);
        }
        (self.wake)();
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Sleep `d`, waking early to stop.
    fn rest(&self, d: Duration) {
        let until = Instant::now() + d;
        while !self.stopped() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn run(self) {
        let mut api = Api::new(&self.base);
        let mut retry = RETRY_FIRST;
        let mut hello = false;
        let mut quick_retries: u8 = 0;
        while !self.stopped() {
            let step = (|| -> Result<(), Refused> {
                if api.session().is_none() {
                    api.sign_in(&self.cred, &|_| {})?;
                }
                if !hello {
                    api.json("POST", "/v1/relay/hello", &self.hello())?;
                    hello = true;
                    self.set(|s| s.state = State::Open);
                }
                let v = api.json("POST", "/v1/relay/poll", &json!({ "device": self.device }))?;
                for c in v["calls"].as_array().into_iter().flatten() {
                    self.take(c, &api);
                }
                Ok(())
            })();
            match step {
                Ok(()) => {
                    retry = RETRY_FIRST;
                    quick_retries = 0;
                }
                Err(e) => {
                    match e.status {
                        // The session ran out, or was ended: sign in again.
                        401 => api.set_session(None),
                        // zigzag.diy forgot this ZigZag: say hello again.
                        409 => hello = false,
                        _ => {}
                    }
                    // Allow at most two immediate retries (e.g. 401 re-auth followed by 409 re-hello);
                    // repeated 401/409 (such as a revoked device token) must back off instead of spinning.
                    if matches!(e.status, 401 | 409) && quick_retries < 2 {
                        quick_retries += 1;
                    } else {
                        quick_retries = 0;
                        self.set(|s| s.state = State::Failed(e.say()));
                        hello = false;
                        self.rest(retry);
                        retry = (retry * 2).min(RETRY_LAST);
                    }
                }
            }
        }
        // (Gone: zigzag.diy stops offering this ZigZag at once.)
        if api.session().is_some() {
            let _ = api.json("POST", "/v1/relay/bye", &json!({ "device": self.device }));
        }
    }

    fn hello(&self) -> Value {
        json!({
            "device": self.device,
            "name": computer_name(),
            "version": env!("CARGO_PKG_VERSION"),
            "tools": { "read": self.tools.0, "edit": self.tools.1 },
        })
    }

    /// Queue one call for the window, and send its answer back when it
    /// comes (on a thread of its own: the next poll doesn't wait for it).
    fn take(&self, c: &Value, api: &Api) {
        let (Some(id), Some(name)) = (c["id"].as_str(), c["name"].as_str()) else {
            return;
        };
        let scope = if c["scope"] == "edit" { Scope::Edit } else { Scope::Read };
        let agent = c["client"].as_str().unwrap_or("An agent").to_string();
        self.set(|s| {
            s.calls += 1;
            s.last_agent = Some((agent, Instant::now()));
        });
        let (reply, answer) = mpsc::channel();
        self.pending.fetch_add(1, Ordering::AcqRel);
        let call = Call {
            name: name.to_string(),
            args: c["arguments"].clone(),
            reply,
            deadline: Instant::now() + CALL_TIMEOUT,
            panel: false,
            remote: Some(scope),
        };
        if self.tx.send(call).is_err() {
            self.pending.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        (self.wake)();
        let mut back = Api::new(&self.base);
        back.set_session(api.session());
        let cred = self.cred.clone();
        let id = id.to_string();
        let _ = std::thread::Builder::new()
            .name("remote-answer".into())
            .spawn(move || {
                let result = answer
                    .recv_timeout(CALL_TIMEOUT)
                    .unwrap_or_else(|_| ToolResult::error("ZigZag was busy and didn't get to this in time. Try again."));
                let payload = json!({ "id": id, "result": crate::mcp::result_json(&result) });
                if let Err(e) = back.json("POST", "/v1/relay/result", &payload)
                    && e.status == 401
                {
                    // Session may have expired while the UI ran a slow tool: re-auth once and retry.
                    back.set_session(None);
                    if back.sign_in(&cred, &|_| {}).is_ok() {
                        let _ = back.json("POST", "/v1/relay/result", &payload);
                    }
                }
            });
    }
}

/// This launch's name for itself at zigzag.diy (a call goes to the ZigZag
/// heard from last).
fn device_id() -> String {
    let mut b = [0u8; 12];
    for (i, x) in b.iter_mut().enumerate() {
        // (Not a secret: only to tell two open ZigZags apart.)
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        *x = ((t >> (i * 3)) as u8) ^ (std::process::id() >> (i % 4 * 8)) as u8;
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// What this computer is called ("Kelly's MacBook Pro"), for an agent to
/// say where ZigZag is open.
fn computer_name() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        && out.status.success()
    {
        let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !name.is_empty() {
            return name;
        }
    }
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "this computer".into())
}

impl crate::app::Studio {
    /// How it's going, in a line (Settings › Agent; `on`: the switch as
    /// it's set there now).
    pub(crate) fn remote_said(&mut self, on: bool) -> String {
        use zigzag::{i18n::tr, tr};
        if !on {
            return tr("Off").to_string();
        }
        if !self.prefs.ai {
            return tr("Off while the AI features are off").to_string();
        }
        if self.account.signed_in().is_none() {
            return tr("Sign in under Account to let agents in").to_string();
        }
        let Some(r) = &self.remote else {
            return tr("Connecting…").to_string();
        };
        let s = r.status();
        match (&s.state, &s.last_agent) {
            (State::Connecting, _) => tr("Connecting…").to_string(),
            (State::Failed(why), _) => tr!("Can't reach zigzag.diy ({error}). Trying again.", error = why),
            (State::Open, Some((agent, at))) => {
                tr!("Connected. {agent} worked here {ago}.", agent = agent, ago = crate::mcp_chip::ago(*at))
            }
            (State::Open, None) => tr("Connected, waiting for an agent").to_string(),
        }
    }

    /// Whether an agent elsewhere has worked here while connected (the MCP
    /// chip goes green for it).
    pub(crate) fn remote_connected(&self) -> bool {
        self.remote
            .as_ref()
            .is_some_and(|r| matches!(r.status(), Status { state: State::Open, last_agent: Some(_), .. }))
    }

    /// The MCP chip's part about agents elsewhere, while they're allowed.
    pub(crate) fn remote_section(&mut self, ui: &mut eframe::egui::Ui) {
        use crate::theme::{caption, section_break, space};
        use eframe::egui;
        use zigzag::i18n::tr;
        if self.remote.is_none() {
            return;
        }
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr("Agents Elsewhere")).strong().size(12.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(tr("Disconnect")).clicked() {
                    self.prefs.remote_agents = false;
                    self.prefs.save();
                    self.remote = None;
                }
            });
        });
        ui.add_space(space::XS);
        let said = self.remote_said(self.prefs.remote_agents);
        caption(ui, said);
        section_break(ui);
    }
}

// ── The agents let in ────────────────────────────────────────────────────
// Settings › Agent lists the agents this account has let in from elsewhere
// (zigzag-server's `agents.ts`), what each may do and did, with Revoke.
// Asked for when that page is drawn (at most once a minute) and after a
// Revoke, off the window's thread.

/** One agent let in. Times are milliseconds since 1970, as zigzag.diy keeps them. */
#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub id: String,
    pub name: String,
    /// It may change the design (else only look).
    pub edit: bool,
    pub allowed: i64,
    pub last_used: Option<i64>,
    pub calls: u64,
}

/// One call an agent made.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub agent: String,
    pub tool: String,
    pub ok: bool,
    pub at: i64,
}

pub enum AgentsMsg {
    Listed(Vec<Agent>, Vec<Done>),
    Failed(String),
}

#[derive(Default)]
pub struct AgentsUi {
    pub list: Option<(Vec<Agent>, Vec<Done>)>,
    pub error: Option<String>,
    busy: Option<Receiver<AgentsMsg>>,
    /// Optimistically removed agent while a revoke request is in flight,
    /// restored if the server rejects the revocation.
    pending_revoke: Option<Agent>,
    /// When it was last asked for, and for which sign-in.
    asked: Option<(Instant, String)>,
}

impl AgentsUi {
    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }
}

/// How long a list is good for while Settings shows it.
const AGENTS_FRESH: Duration = Duration::from_secs(60);

/// The list, after revoking `revoke` first if given.
fn agents(base: &str, device: &str, revoke: Option<&str>) -> AgentsMsg {
    let r = crate::account::session(base, device).and_then(|api| {
        if let Some(id) = revoke {
            let path = format!("/v1/agents/{}", zigzag::cloud::encode(id));
            api.call("DELETE", &path, None, &[]).map_err(|e| e.say())?;
        }
        api.call("GET", "/v1/agents", None, &[]).map_err(|e| e.say())
    });
    match r {
        Ok(v) => AgentsMsg::Listed(agents_from(&v), done_from(&v)),
        Err(e) => AgentsMsg::Failed(e),
    }
}

fn agents_from(v: &Value) -> Vec<Agent> {
    v["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            Some(Agent {
                id: a["id"].as_str()?.to_string(),
                name: a["name"].as_str().unwrap_or("An agent").to_string(),
                edit: a["access"] == "edit",
                allowed: a["allowed"].as_i64().unwrap_or(0),
                last_used: a["last_used"].as_i64(),
                calls: a["calls"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

fn done_from(v: &Value) -> Vec<Done> {
    v["recent"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some(Done {
                agent: r["agent"].as_str().unwrap_or("An agent").to_string(),
                tool: r["tool"].as_str()?.to_string(),
                ok: r["ok"].as_bool().unwrap_or(false),
                at: r["at"].as_i64().unwrap_or(0),
            })
        })
        .collect()
}

/// How long ago a time zigzag.diy gave was ("2 min ago"), as the MCP chip says it.
pub(crate) fn ago_ms(at: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(at);
    let secs = now.saturating_sub(at).max(0) as u64 / 1000;
    crate::mcp_chip::ago_secs(secs)
}

impl crate::app::Studio {
    /// Ask for the list if it's due (`force`: now), and take an answer
    /// that has come. Called while Settings › Agent is drawn.
    pub(crate) fn keep_agents_listed(&mut self, force: bool) {
        if let Some(rx) = &self.agents.busy {
            match rx.try_recv() {
                Ok(AgentsMsg::Listed(list, done)) => {
                    self.agents.list = Some((list, done));
                    self.agents.error = None;
                    self.agents.busy = None;
                    self.agents.pending_revoke = None;
                }
                Ok(AgentsMsg::Failed(e)) => {
                    if let Some(agent) = self.agents.pending_revoke.take()
                        && let Some((list, _)) = &mut self.agents.list
                        && !list.iter().any(|a| a.id == agent.id)
                    {
                        list.insert(0, agent);
                    }
                    self.agents.error = Some(e);
                    self.agents.busy = None;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if let Some(agent) = self.agents.pending_revoke.take()
                        && let Some((list, _)) = &mut self.agents.list
                        && !list.iter().any(|a| a.id == agent.id)
                    {
                        list.insert(0, agent);
                    }
                    self.agents.busy = None;
                }
            }
        }
        let Some(account) = self.account.signed_in() else {
            self.agents = AgentsUi::default();
            return;
        };
        let switched = self
            .agents
            .asked
            .as_ref()
            .is_some_and(|(_, who)| *who != account.device);
        if switched {
            self.agents.list = None;
            self.agents.error = None;
            self.agents.pending_revoke = None;
        }
        let due = force
            || switched
            || self
                .agents
                .asked
                .as_ref()
                .is_none_or(|(at, _)| at.elapsed() > AGENTS_FRESH);
        if due {
            self.agents_job(account.device, None);
        }
    }

    /// End agent `id`'s access, then list them again.
    pub(crate) fn revoke_agent(&mut self, id: String) {
        if let Some(account) = self.account.signed_in() {
            // (What's listed goes at once; the answer brings the rest, or restores it on failure.)
            if let Some((list, _)) = &mut self.agents.list
                && let Some(pos) = list.iter().position(|a| a.id == id)
            {
                self.agents.pending_revoke = Some(list.remove(pos));
            }
            self.agents_job(account.device, Some(id));
        }
    }

    fn agents_job(&mut self, device: String, revoke: Option<String>) {
        let Some(base) = self.account.base.clone().or_else(crate::share::server) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let ctx = self.egui_ctx.clone();
        self.agents.asked = Some((Instant::now(), device.clone()));
        self.agents.busy = Some(rx);
        let _ = std::thread::Builder::new()
            .name("remote-agents-list".into())
            .spawn(move || {
                let _ = tx.send(agents(&base, &device, revoke.as_deref()));
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Studio;

    const BADGE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect x="10" y="10" width="80" height="80" fill="#c0392b"/></svg>"##;

    /// A connection that's only a queue, for calls a test puts there.
    fn queue() -> (Remote, Sender<Call>, Arc<AtomicUsize>) {
        let (tx, rx) = mpsc::channel();
        let pending = Arc::new(AtomicUsize::new(0));
        let r = Remote {
            rx,
            pending: pending.clone(),
            stop: Arc::new(AtomicBool::new(false)),
            status: Arc::new(Mutex::new(Status { state: State::Open, ..Default::default() })),
            device_token: "test".into(),
        };
        (r, tx, pending)
    }

    fn ask(tx: &Sender<Call>, pending: &AtomicUsize, scope: Scope, name: &str, args: Value) -> Receiver<ToolResult> {
        let (reply, answer) = mpsc::channel();
        pending.fetch_add(1, Ordering::AcqRel);
        tx.send(Call {
            name: name.into(),
            args,
            reply,
            deadline: Instant::now() + CALL_TIMEOUT,
            panel: false,
            remote: Some(scope),
        })
        .unwrap();
        answer
    }

    fn text(r: &ToolResult) -> String {
        r.content
            .iter()
            .filter_map(|c| match c {
                crate::mcp::Content::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    /// A relayed call is answered on the design in front with what its
    /// agent was allowed, and refused the rest before anything runs it,
    /// lessons and pictures included (they're taken early in the queue).
    /// (Every call here is answered, refused or not: one left waiting
    /// would hang the test.)
    #[test]
    fn relayed_calls_get_only_what_their_agent_was_allowed() {
        let mut s = Studio::with_file(None, None);
        let r = s.run_tool("add_svg", &json!({ "svg": BADGE, "width_mm": 20.0 }));
        assert!(!r.is_error);
        let n = s.ed.doc.shapes.len();
        let (remote, tx, pending) = queue();
        s.remote = Some(remote);
        let look = ask(&tx, &pending, Scope::Read, "get_design", json!({}));
        let change = ask(&tx, &pending, Scope::Read, "delete_object", json!({ "object": 0 }));
        let lesson = ask(&tx, &pending, Scope::Edit, "teach", json!({ "steps": [] }));
        let picture = ask(&tx, &pending, Scope::Edit, "make_picture", json!({ "prompt": "a cat" }));
        s.handle_mcp(None);
        assert!(!look.recv().unwrap().is_error);
        let r = change.recv().unwrap();
        assert!(r.is_error && text(&r).contains("only to look"), "{}", text(&r));
        for (what, a) in [("teach", lesson), ("make_picture", picture)] {
            let r = a.recv().unwrap();
            assert!(r.is_error && text(&r).contains("isn't given to agents working from elsewhere"), "{what}: {}", text(&r));
        }
        assert_eq!(s.ed.doc.shapes.len(), n);
        // Allowed to change it, it does.
        let change = ask(&tx, &pending, Scope::Edit, "delete_object", json!({ "object": 0 }));
        s.handle_mcp(None);
        assert!(!change.recv().unwrap().is_error);
        assert!(s.ed.doc.shapes.len() < n);
        assert!(!s.remote.as_ref().unwrap().has_pending());
    }

    /// The whole loop against a stand-in for zigzag.diy on this computer:
    /// signed in with the device token, hello with the tool lists, a call
    /// from a poll, answered from the window and sent back.
    #[test]
    fn a_call_from_zigzag_diy_is_answered_there() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let (seen_tx, seen) = mpsc::channel::<(String, Value)>();
        std::thread::spawn(move || {
            let mut polls = 0;
            for mut req in server.incoming_requests() {
                let mut body = String::new();
                let _ = std::io::Read::read_to_string(req.as_reader(), &mut body);
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let path = req.url().to_string();
                let answer = match path.as_str() {
                    "/v1/session" => json!({ "token": "session-1" }),
                    "/v1/relay/poll" => {
                        polls += 1;
                        if polls == 1 {
                            json!({ "calls": [{ "id": "c1", "scope": "read", "client": "Tester", "name": "get_design", "arguments": {} }] })
                        } else {
                            std::thread::sleep(Duration::from_millis(200));
                            json!({ "calls": [] })
                        }
                    }
                    _ => json!({ "ok": true }),
                };
                let _ = seen_tx.send((path, v));
                let _ = req.respond(tiny_http::Response::from_string(answer.to_string()));
            }
        });
        let mut s = Studio::with_file(None, None);
        let all = crate::tools::tool_specs();
        let tools = (crate::tools::remote_specs(&all, Scope::Read), crate::tools::remote_specs(&all, Scope::Edit));
        s.remote = Some(Remote::start(base, "device-token".into(), tools, || {}));
        let mut heard: Vec<(String, Value)> = Vec::new();
        let until = Instant::now() + Duration::from_secs(20);
        while !heard.iter().any(|(p, _)| p == "/v1/relay/result") {
            assert!(Instant::now() < until, "no answer went back: {heard:?}");
            s.handle_mcp(None);
            while let Ok(x) = seen.try_recv() {
                heard.push(x);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let at = |p: &str| heard.iter().find(|(q, _)| q == p).map(|(_, v)| v.clone()).unwrap();
        assert_eq!(at("/v1/session")["device"], "device-token");
        let hello = at("/v1/relay/hello");
        let names = |v: &Value| v.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert!(names(&hello["tools"]["read"]).contains(&"get_design".to_string()));
        assert!(!names(&hello["tools"]["read"]).contains(&"set_object".to_string()));
        assert!(names(&hello["tools"]["edit"]).contains(&"set_object".to_string()));
        let result = at("/v1/relay/result");
        assert_eq!(result["id"], "c1");
        assert_eq!(result["result"]["isError"], false);
        let status = s.remote.as_ref().unwrap().status();
        assert_eq!(status.state, State::Open);
        assert_eq!(status.last_agent.map(|a| a.0).as_deref(), Some("Tester"));
        // Stopped, it says goodbye.
        s.remote = None;
        let until = Instant::now() + Duration::from_secs(10);
        while !heard.iter().any(|(p, _)| p == "/v1/relay/bye") {
            assert!(Instant::now() < until, "no goodbye");
            if let Ok(x) = seen.recv_timeout(Duration::from_millis(200)) {
                heard.push(x);
            }
        }
    }

    /// Settings' list of agents let in, from zigzag.diy, and Revoke: the
    /// agent goes from the list and zigzag.diy is told.
    #[test]
    fn agents_let_in_are_listed_and_revoked() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let (seen_tx, seen) = mpsc::channel::<(String, String)>();
        std::thread::spawn(move || {
            let mut revoked = false;
            for req in server.incoming_requests() {
                let (method, path) = (req.method().to_string(), req.url().to_string());
                if method == "DELETE" {
                    revoked = true;
                }
                let agent = |id: &str, name: &str, access: &str| {
                    json!({ "id": id, "name": name, "access": access, "allowed": 1_700_000_000_000i64, "last_used": null, "calls": 0 })
                };
                let answer = match (method.as_str(), path.as_str()) {
                    ("POST", "/v1/session") => json!({ "token": "t" }),
                    ("GET", "/v1/agents") => {
                        let mut agents = vec![agent("g2", "Cursor", "read")];
                        if !revoked {
                            agents.insert(0, agent("g1", "Claude", "edit"));
                        }
                        json!({ "agents": agents, "recent": [{ "agent": "Claude", "tool": "set_object", "ok": true, "at": 1_700_000_000_000i64 }] })
                    }
                    _ => json!({ "ok": true }),
                };
                let _ = seen_tx.send((method, path));
                let _ = req.respond(tiny_http::Response::from_string(answer.to_string()));
            }
        });
        let mut s = Studio::with_file(None, None);
        s.account.base = Some(base);
        let mut file = crate::account::AccountFile::default();
        file.account = Some(crate::account::Account { email: "a@example.com".into(), device: "dev".into() });
        s.account.file = Some(file);
        let wait_for = |s: &mut Studio, n: usize| {
            let until = Instant::now() + Duration::from_secs(10);
            loop {
                s.keep_agents_listed(false);
                if s.agents.list.as_ref().is_some_and(|(l, _)| l.len() == n) {
                    return;
                }
                assert!(Instant::now() < until, "no list of {n}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait_for(&mut s, 2);
        let (list, done) = s.agents.list.clone().unwrap();
        assert_eq!((list[0].name.as_str(), list[0].edit), ("Claude", true));
        assert_eq!((list[1].name.as_str(), list[1].edit), ("Cursor", false));
        assert_eq!(done[0].tool, "set_object");
        s.revoke_agent("g1".into());
        assert_eq!(s.agents.list.as_ref().unwrap().0.len(), 1, "gone from the list at once");
        let mut asked: Vec<(String, String)> = Vec::new();
        let until = Instant::now() + Duration::from_secs(10);
        while !asked.contains(&("DELETE".into(), "/v1/agents/g1".into())) {
            assert!(Instant::now() < until, "zigzag.diy wasn't told: {asked:?}");
            s.keep_agents_listed(false);
            asked.extend(seen.try_iter());
            std::thread::sleep(Duration::from_millis(20));
        }
        wait_for(&mut s, 1);
    }

    #[test]
    fn ago_ms_handles_timestamps_older_than_uptime() {
        // Nov 2023 timestamp: years in the past, far older than any system uptime.
        let s = ago_ms(1_700_000_000_000);
        assert!(s.ends_with("h ago"), "expected hours ago, got {s:?}");
    }

    #[test]
    fn failed_revoke_restores_agent_to_list() {
        let mut s = Studio::with_file(None, None);
        let mut file = crate::account::AccountFile::default();
        file.account = Some(crate::account::Account { email: "a@example.com".into(), device: "dev".into() });
        s.account.file = Some(file);
        s.agents.list = Some((
            vec![Agent { id: "g1".into(), name: "Claude".into(), edit: true, allowed: 0, last_used: None, calls: 0 }],
            Vec::new(),
        ));
        // Simulate optimistic removal + failed server response.
        let (tx, rx) = mpsc::channel();
        s.agents.pending_revoke = Some(s.agents.list.as_mut().unwrap().0.remove(0));
        s.agents.asked = Some((Instant::now(), "dev".into()));
        s.agents.busy = Some(rx);
        assert!(s.agents.list.as_ref().unwrap().0.is_empty());
        tx.send(AgentsMsg::Failed("network down".into())).unwrap();
        s.keep_agents_listed(false);
        assert_eq!(s.agents.list.as_ref().unwrap().0.len(), 1);
        assert_eq!(s.agents.list.as_ref().unwrap().0[0].id, "g1");
        assert_eq!(s.agents.error.as_deref(), Some("network down"));
    }
}
