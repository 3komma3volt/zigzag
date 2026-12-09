//! MCP server (Streamable HTTP transport, JSON responses) hosted by the studio.
//!
//! Listens on 127.0.0.1 only. Each `tools/call` is handed to the UI thread
//! through a channel and answered when the studio has applied it, so agents
//! edit the same live document (with undo) that the person sees.
//!
//! `zigzag-studio --mcp-stdio` serves the same tools over stdio with no
//! window (headless), for agents working while the app is closed.

use serde_json::{Value, json};
use std::io::Read;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const DEFAULT_PORT: u16 = 7878;

pub use zigzag::editor::tools::agent::{Content, ToolResult};

/// A tool's result as MCP's `tools/call` answers it.
pub(crate) fn result_json(r: &ToolResult) -> Value {
    use base64::Engine;
    let content: Vec<Value> = r
        .content
        .iter()
        .map(|c| match c {
            Content::Text(t) => json!({ "type": "text", "text": t }),
            Content::Image(png) => json!({
                "type": "image",
                "mimeType": "image/png",
                "data": base64::engine::general_purpose::STANDARD.encode(png),
            }),
        })
        .collect();
    json!({ "content": content, "isError": r.is_error })
}

/// A tool call waiting for the UI thread.
pub struct Call {
    pub name: String,
    pub args: Value,
    pub reply: Sender<ToolResult>,
    /// When whoever sent it stops waiting for the answer.
    pub deadline: Instant,
    /// From the Agent panel's own agent (its address says so), not one
    /// connected from outside: its calls go to the document it's working
    /// on, wherever that is.
    pub panel: bool,
    /// From an agent elsewhere, relayed through zigzag.diy (see `remote`):
    /// what the person allowed it.
    pub remote: Option<crate::tools::Scope>,
}

/// How long a tool call waits for the UI thread.
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// Cap on concurrent HTTP request threads so a burst of slow requests can't
/// exhaust OS thread limits.
const MAX_IN_FLIGHT: usize = 64;
/// Maximum HTTP request body size (bytes).
const MAX_BODY: u64 = 32 << 20;
/// Maximum messages in a single JSON-RPC batch array.
const MAX_RPC_BATCH: usize = 64;

impl Call {
    /// When it was sent.
    pub fn sent(&self) -> Instant {
        let timeout = if self.remote.is_some() {
            crate::remote::CALL_TIMEOUT
        } else {
            CALL_TIMEOUT
        };
        self.deadline.checked_sub(timeout).unwrap_or(self.deadline)
    }
}

pub struct Server {
    pub rx: Receiver<Call>,
    pub addr: SocketAddr,
    /// Who has connected and when the server last heard from anyone
    /// (written by the HTTP threads, read by the status bar's MCP chip).
    pub activity: Arc<Mutex<Activity>>,
    pending: Arc<AtomicUsize>,
    /// The HTTP side, which stops, and gives up the port, with this.
    http: Weak<tiny_http::Server>,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(http) = self.http.upgrade() {
            http.unblock();
        }
    }
}

impl Server {
    /// Whether any tool calls are queued for the UI thread.
    pub fn has_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire) > 0
    }

    /// Take the next queued tool call, if any.
    pub fn try_recv(&self) -> Option<Call> {
        let call = self.rx.try_recv().ok()?;
        self.pending.fetch_sub(1, Ordering::AcqRel);
        Some(call)
    }
}

/// What the HTTP side has seen.
#[derive(Default, Clone, Debug)]
pub struct Activity {
    /// Clients that said hello (`initialize`), newest last; one entry per
    /// name and version.
    pub clients: Vec<Client>,
    /// JSON-RPC requests answered (pings and lists too).
    pub requests: u64,
    pub last_request: Option<Instant>,
}

#[derive(Clone, Debug)]
pub struct Client {
    pub name: String,
    pub version: String,
    pub protocol: String,
    /// When it last initialized.
    pub at: Instant,
}

impl Activity {
    #[cfg(test)]
    pub fn note_for_test(&mut self, msg: &Value) {
        self.note(msg)
    }

    /// Note one incoming JSON-RPC message.
    fn note(&mut self, msg: &Value) {
        self.requests += 1;
        self.last_request = Some(Instant::now());
        if msg.get("method").and_then(Value::as_str) != Some("initialize") {
            return;
        }
        let params = msg.get("params");
        let info = params.and_then(|p| p.get("clientInfo"));
        let text = |v: Option<&Value>, k: &str| {
            v.and_then(|v| v.get(k))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let mut name = text(info, "title");
        if name.is_empty() {
            name = text(info, "name");
        }
        if name.is_empty() {
            name = "Unnamed client".into();
        }
        let version = text(info, "version");
        let protocol = text(params, "protocolVersion");
        self.clients
            .retain(|c| !(c.name == name && c.version == version));
        self.clients.push(Client {
            name,
            version,
            protocol,
            at: Instant::now(),
        });
        // Keep the list short: the most recent few.
        if self.clients.len() > 12 {
            self.clients.remove(0);
        }
    }
}

/// Start the HTTP server. `tools` is the `tools/list` result; `wake` nudges
/// the UI thread so it picks up queued calls even when idle.
pub fn start(
    port: u16,
    tools: Value,
    instructions: String,
    wake: impl Fn() + Send + Sync + 'static,
) -> std::io::Result<Server> {
    let server = Arc::new(
        tiny_http::Server::http(("127.0.0.1", port)).map_err(std::io::Error::other)?,
    );
    let http = Arc::downgrade(&server);
    let addr = server
        .server_addr()
        .to_ip()
        .ok_or_else(|| std::io::Error::other("no IP address"))?;
    let (tx, rx) = mpsc::channel::<Call>();
    let wake = std::sync::Arc::new(wake);
    // (What each of the Agent panel's two agents is given, and what any
    // other agent is: see `agent::Role`.)
    use crate::agent::Role;
    let given = |role: Option<Role>| -> (Value, String) {
        (crate::tools::specs_for(&tools, role), crate::tools::instructions_for(&instructions, role))
    };
    let roles = Arc::new([given(None), given(Some(Role::Work)), given(Some(Role::Teacher))]);
    let activity = Arc::new(Mutex::new(Activity::default()));
    let pending = Arc::new(AtomicUsize::new(0));
    let seen = activity.clone();
    let pending_tx = pending.clone();
    let in_flight = Arc::new(AtomicUsize::new(0));
    std::thread::Builder::new()
        .name("mcp-http".into())
        .spawn(move || {
            struct InFlightGuard(Arc<AtomicUsize>);
            impl Drop for InFlightGuard {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::AcqRel);
                }
            }
            for req in server.incoming_requests() {
                if in_flight.fetch_add(1, Ordering::AcqRel) >= MAX_IN_FLIGHT {
                    in_flight.fetch_sub(1, Ordering::AcqRel);
                    respond(
                        req,
                        503,
                        Some(json!({ "error": "too many concurrent requests" })),
                    );
                    continue;
                }
                let guard = InFlightGuard(Arc::clone(&in_flight));
                let tx = tx.clone();
                let roles = Arc::clone(&roles);
                let wake = wake.clone();
                let seen = seen.clone();
                let pending = Arc::clone(&pending_tx);
                // One thread per request: a slow tool call mustn't block pings.
                // (One that can't start drops the request: the client sees
                // the connection close, and the server keeps listening.)
                let _ = std::thread::Builder::new()
                    .name("mcp-http-req".into())
                    .spawn(move || {
                        let _guard = guard;
                        handle_http(req, &roles, &tx, &*wake, &seen, &pending)
                    });
            }
        })?;
    Ok(Server {
        rx,
        addr,
        activity,
        pending,
        http,
    })
}

fn header(req: &tiny_http::Request, name: &'static str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str().to_string())
}

/// Whether a request's `Host` names this machine (with or without a port).
fn local_host(host: &str) -> bool {
    let host = host.trim();
    let (name, port) = if let Some(rest) = host.strip_prefix('[') {
        // (An IPv6 address is in brackets, its colons its own.)
        let Some((addr, after)) = rest.split_once(']') else {
            return false;
        };
        if after.is_empty() {
            (addr, None)
        } else if let Some(p) = after.strip_prefix(':') {
            (addr, Some(p))
        } else {
            return false;
        }
    } else if let Some((addr, p)) = host.split_once(':') {
        (addr, Some(p))
    } else {
        (host, None)
    };
    if let Some(p) = port
        && (p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1" || name == "::1"
}

/// Whether a browser `Origin` header strictly names an HTTP/HTTPS origin on
/// this machine (no userinfo, path, or trailing host).
fn local_origin(origin: &str) -> bool {
    let origin = origin.trim();
    let rest = if origin.len() >= 7 && origin[..7].eq_ignore_ascii_case("http://") {
        &origin[7..]
    } else if origin.len() >= 8 && origin[..8].eq_ignore_ascii_case("https://") {
        &origin[8..]
    } else {
        return false;
    };
    local_host(rest)
}

fn respond(req: tiny_http::Request, status: u16, body: Option<Value>) {
    let mut resp = match body {
        Some(v) => tiny_http::Response::from_string(v.to_string())
            .with_status_code(status)
            .boxed(),
        None => tiny_http::Response::empty(status).boxed(),
    };
    if let Ok(h) = tiny_http::Header::from_bytes("Content-Type", "application/json") {
        resp.add_header(h);
    }
    let _ = req.respond(resp);
}

fn handle_http(
    mut req: tiny_http::Request,
    roles: &[(Value, String); 3],
    tx: &Sender<Call>,
    wake: &(dyn Fn() + Send + Sync),
    seen: &Mutex<Activity>,
    pending: &AtomicUsize,
) {
    // Web pages mustn't drive the studio (its tools write files). Browsers
    // say where a request comes from: only pages on this machine pass.
    // ("null" is a sandboxed iframe or a local file, which any website can
    // make: refused too. MCP clients send no Origin at all.)
    if !req
        .headers()
        .iter()
        .filter(|h| h.field.equiv("Origin"))
        .all(|h| local_origin(h.value.as_str()))
    {
        return respond(req, 403, Some(json!({ "error": "origin not allowed" })));
    }
    // And asked for by this machine's own name: a page whose domain is made
    // to point here (DNS rebinding) asks for it by that domain.
    let hosts: Vec<&str> = req
        .headers()
        .iter()
        .filter(|h| h.field.equiv("Host"))
        .map(|h| h.value.as_str())
        .collect();
    if hosts.is_empty() || !hosts.iter().all(|h| local_host(h)) {
        return respond(req, 403, Some(json!({ "error": "host not allowed" })));
    }
    // JSON only, as MCP clients send it: a browser can't send that to
    // another site without asking first (a CORS preflight, which this server
    // never allows), so a page can't slip a call through as a plain form or
    // text post either.
    let json_body = header(&req, "Content-Type").is_some_and(|t| {
        t.split(';')
            .next()
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"))
    });
    if *req.method() == tiny_http::Method::Post && !json_body {
        return respond(
            req,
            415,
            Some(json!({ "error": "Content-Type must be application/json" })),
        );
    }
    let path = req.url().split('?').next().unwrap_or("").to_string();
    let panel = req
        .url()
        .split('?')
        .nth(1)
        .is_some_and(|q| q.split('&').any(|p| p == "panel=1"));
    // (Which of the panel's two agents: its tools and instructions are
    // its role's. Any other agent is given all of them.)
    let role = req
        .url()
        .split('?')
        .nth(1)
        .and_then(|q| q.split('&').find_map(|p| p.strip_prefix("role=")))
        .and_then(crate::agent::Role::from_key)
        .filter(|_| panel);
    let (tools, instructions) = match role {
        None => &roles[0],
        Some(crate::agent::Role::Work) => &roles[1],
        Some(crate::agent::Role::Teacher) => &roles[2],
    };
    if path != "/mcp" && path != "/" {
        return respond(req, 404, None);
    }
    match req.method() {
        tiny_http::Method::Post => {}
        tiny_http::Method::Get => return respond(req, 405, None), // no server-initiated stream
        tiny_http::Method::Delete => return respond(req, 200, None),
        _ => return respond(req, 405, None),
    }
    let mut body = String::new();
    if req
        .as_reader()
        .take(MAX_BODY + 1)
        .read_to_string(&mut body)
        .is_err()
    {
        return respond(
            req,
            400,
            Some(rpc_error(Value::Null, -32700, "unreadable body")),
        );
    }
    if body.len() as u64 > MAX_BODY {
        return respond(
            req,
            413,
            Some(rpc_error(Value::Null, -32600, "request body too large")),
        );
    }
    let msg: Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            return respond(
                req,
                400,
                Some(rpc_error(Value::Null, -32700, &format!("parse error: {e}"))),
            );
        }
    };
    if let Value::Array(batch) = &msg
        && batch.len() > MAX_RPC_BATCH
    {
        return respond(
            req,
            400,
            Some(rpc_error(
                Value::Null,
                -32600,
                &format!("batch too large (max {MAX_RPC_BATCH})"),
            )),
        );
    }
    if let Ok(mut a) = seen.lock() {
        match &msg {
            Value::Array(batch) => batch.iter().for_each(|m| a.note(m)),
            m => a.note(m),
        }
    }
    // Wake the UI so the MCP chip shows the activity.
    wake();
    // Tool calls go to the UI thread, which answers when it has applied them.
    let mut call = |name: String, args: Value| -> ToolResult {
        let (rtx, rrx) = mpsc::channel();
        pending.fetch_add(1, Ordering::AcqRel);
        if tx
            .send(Call {
                name,
                args,
                reply: rtx,
                deadline: Instant::now() + CALL_TIMEOUT,
                panel,
                remote: None,
            })
            .is_err()
        {
            pending.fetch_sub(1, Ordering::AcqRel);
            return ToolResult::error("the studio is shutting down");
        }
        wake();
        rrx.recv_timeout(CALL_TIMEOUT).unwrap_or_else(|_| {
            ToolResult::error("the studio didn't answer in time (is a dialog open?)")
        })
    };
    let out = match &msg {
        Value::Array(batch) => {
            let rs: Vec<Value> = batch
                .iter()
                .filter_map(|m| handle_rpc(m, tools, instructions, &mut call))
                .collect();
            (!rs.is_empty()).then_some(Value::Array(rs))
        }
        m => handle_rpc(m, tools, instructions, &mut call),
    };
    match out {
        Some(v) => respond(req, 200, Some(v)),
        None => respond(req, 202, None),
    }
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Handle one JSON-RPC message, running tool calls with `call`. `None` for
/// notifications.
pub fn handle_rpc(
    msg: &Value,
    tools: &Value,
    instructions: &str,
    call: &mut dyn FnMut(String, Value) -> ToolResult,
) -> Option<Value> {
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let Some(id) = msg.get("id").cloned() else {
        return None; // notification (e.g. notifications/initialized)
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL_VERSION);
            let version = if ["2025-06-18", "2025-03-26", "2024-11-05"].contains(&requested) {
                requested
            } else {
                PROTOCOL_VERSION
            };
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "zigzag", "version": env!("CARGO_PKG_VERSION") },
                "instructions": instructions,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools }),
        "resources/list" => json!({ "resources": [] }),
        "prompts/list" => json!({ "prompts": [] }),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            result_json(&call(name, args))
        }
        _ => {
            return Some(rpc_error(
                id,
                -32601,
                &format!("method not found: {method}"),
            ));
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// Serve MCP over stdio (one JSON-RPC message per line), running tools with
/// `call` on this thread: the headless mode.
pub fn serve_stdio(
    tools: &Value,
    instructions: &str,
    mut call: impl FnMut(&str, &Value) -> ToolResult,
) {
    use std::io::{BufRead, Write};
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut run = |name: String, args: Value| call(&name, &args);
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) if batch.len() > MAX_RPC_BATCH => Some(rpc_error(
                Value::Null,
                -32600,
                &format!("batch too large (max {MAX_RPC_BATCH})"),
            )),
            Ok(Value::Array(batch)) => {
                let rs: Vec<Value> = batch
                    .iter()
                    .filter_map(|m| handle_rpc(m, tools, instructions, &mut run))
                    .collect();
                (!rs.is_empty()).then_some(Value::Array(rs))
            }
            Ok(m) => handle_rpc(&m, tools, instructions, &mut run),
            Err(e) => Some(rpc_error(Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(r) = reply {
            let _ = writeln!(out, "{r}");
            let _ = out.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::local_host;

    #[test]
    fn local_host_validates_brackets_and_ports() {
        for ok in ["localhost", "LOCALHOST:7878", "127.0.0.1", "127.0.0.1:7878", "[::1]", "[::1]:7878"] {
            assert!(local_host(ok), "{ok}");
        }
        for bad in [
            "",
            "example.com",
            "[::1]evil.example",
            "[localhost",
            "localhost:80@evil.example",
            "localhost:",
            "[::1]:",
        ] {
            assert!(!local_host(bad), "{bad}");
        }
    }

    #[test]
    fn local_origin_rejects_userinfo_paths_and_non_local_hosts() {
        use super::local_origin;
        for ok in [
            "http://localhost",
            "http://localhost:7878",
            "https://LOCALHOST:8443",
            "http://127.0.0.1:7878",
            "http://[::1]:7878",
        ] {
            assert!(local_origin(ok), "{ok}");
        }
        for bad in [
            "null",
            "http://localhost:@evil.example",
            "http://localhost:80@evil.example",
            "http://localhost:7878/path",
            "http://localhost.evil.example",
            "https://127.0.0.1.evil.example:7878",
            "file://localhost",
            "ws://localhost:7878",
        ] {
            assert!(!local_origin(bad), "{bad}");
        }
    }

    #[test]
    fn call_sent_uses_remote_timeout_for_remote_calls() {
        use super::{CALL_TIMEOUT, Call};
        use std::sync::mpsc;
        use std::time::Instant;
        let now = Instant::now();
        let (tx, _rx) = mpsc::channel();
        let local = Call {
            name: "get_design".into(),
            args: serde_json::json!({}),
            reply: tx.clone(),
            deadline: now + CALL_TIMEOUT,
            panel: false,
            remote: None,
        };
        let remote = Call {
            name: "get_design".into(),
            args: serde_json::json!({}),
            reply: tx,
            deadline: now + crate::remote::CALL_TIMEOUT,
            panel: false,
            remote: Some(crate::tools::Scope::Read),
        };
        assert_eq!(local.sent(), now);
        assert_eq!(remote.sent(), now);
    }
}
