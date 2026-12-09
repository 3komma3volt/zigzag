//! Signing in to zigzag.diy with an email address and a code (the
//! server's `email.ts`). No password: the first code for an address makes
//! its account, so signing in and signing up are one step. What's kept,
//! and where, is each app's: the address, and the device token that
//! renews the session (only its hash is on the server).

use serde_json::{Value, json};

use super::{Api, Cred, encode};

/// Signed in on this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub email: String,
    /// Renews the session (`POST /v1/session {device}`).
    pub device: String,
}

/// Who you are on zigzag.diy (`GET /v1/me`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Me {
    /// Unique, chosen by you (a random one to start: "dreamy-applique-575").
    pub screen_name: String,
    /// Shown on your shared designs, if you give one.
    pub name: String,
}

/// Whether a screen name can be had (`GET /v1/screen-names/:name`).
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub name: String,
    pub available: bool,
    /// Why not, when it can't be had.
    pub reason: Option<String>,
}

/// What a job against the server says back.
pub enum Msg {
    CodeSent(String),
    SignedIn {
        account: Account,
        claimed: u64,
        created: bool,
    },
    Me(Me),
    Checked(Check),
    Saved(Me),
    SignedOut,
    /// This computer's guest was asked for again (`claim`): true when
    /// that's settled (its shares are the account's, or it's gone).
    Claimed(bool),
    Failed(String),
}

/// How long after a code another can be sent (the server's `RESEND_MS`).
pub const RESEND_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Ask for a code for `email`.
pub fn start(base: &str, email: &str) -> Msg {
    let api = Api::new(base);
    match api.json("POST", "/v1/email/start", &json!({ "email": email })) {
        Ok(_) => Msg::CodeSent(email.trim().to_string()),
        Err(e) => Msg::Failed(e.say()),
    }
}

/// Trade a code for this computer's sign-in, bringing the guest's shares.
pub fn verify(base: &str, email: &str, code: &str, guest: Option<&str>) -> Msg {
    let api = Api::new(base);
    let mut b = json!({ "email": email, "code": code });
    if let Some(g) = guest {
        b["guest"] = json!(g);
    }
    match api.json("POST", "/v1/email/verify", &b) {
        Ok(v) => match (v["user"]["email"].as_str(), v["device"].as_str()) {
            (Some(e), Some(d)) => Msg::SignedIn {
                account: Account {
                    email: e.to_string(),
                    device: d.to_string(),
                },
                claimed: v["claimed"].as_u64().unwrap_or(0),
                created: v["created"].as_bool().unwrap_or(false),
            },
            _ => Msg::Failed("zigzag.diy didn't sign this computer in.".into()),
        },
        Err(e) => Msg::Failed(e.say()),
    }
}

/// Bring this computer's guest's shares into the account, when signing
/// in didn't (the server couldn't just then).
pub fn claim(base: &str, device: &str, guest: &str) -> Msg {
    let Ok(api) = session(base, device) else {
        return Msg::Claimed(false);
    };
    match api.json("POST", "/v1/claim", &json!({ "guest": guest })) {
        Ok(_) => Msg::Claimed(true),
        // (A guest the server doesn't know: nothing left to bring.)
        Err(e) => Msg::Claimed(e.status == 404),
    }
}

fn me_from(v: &Value) -> Me {
    Me {
        screen_name: v["user"]["screenName"].as_str().unwrap_or("").to_string(),
        name: v["user"]["name"].as_str().unwrap_or("").to_string(),
    }
}

/// A session for this computer's account.
pub fn session(base: &str, device: &str) -> Result<Api, String> {
    let mut api = Api::new(base);
    api.sign_in(&Cred::Device(device.to_string()), &|_| {})
        .map_err(|e| e.say())?;
    Ok(api)
}

/// Who you are there.
pub fn fetch_me(base: &str, device: &str) -> Msg {
    match session(base, device)
        .and_then(|api| api.call("GET", "/v1/me", None, &[]).map_err(|e| e.say()))
    {
        Ok(v) => Msg::Me(me_from(&v)),
        Err(e) => Msg::Failed(e),
    }
}

/// Can this screen name be had?
pub fn check_name(base: &str, device: &str, name: &str) -> Msg {
    let path = format!("/v1/screen-names/{}", encode(name));
    match session(base, device)
        .and_then(|api| api.call("GET", &path, None, &[]).map_err(|e| e.say()))
    {
        Ok(v) => Msg::Checked(Check {
            name: name.to_string(),
            available: v["valid"].as_bool().unwrap_or(false)
                && v["available"].as_bool().unwrap_or(false),
            reason: v["reason"].as_str().map(String::from),
        }),
        Err(e) => Msg::Failed(e),
    }
}

/// Take a new screen name: checked first, so a taken or invalid one says
/// why without trying.
pub fn change_name(base: &str, device: &str, screen_name: &str) -> Msg {
    let api = match session(base, device) {
        Ok(api) => api,
        Err(e) => return Msg::Failed(e),
    };
    let path = format!("/v1/screen-names/{}", encode(screen_name));
    if let Ok(v) = api.call("GET", &path, None, &[]) {
        let available = v["valid"].as_bool().unwrap_or(false)
            && v["available"].as_bool().unwrap_or(false);
        if !available {
            return Msg::Failed(
                v["reason"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| "That screen name is taken.".into()),
            );
        }
    }
    let body = json!({ "screenName": screen_name });
    match api.json("PATCH", "/v1/me", &body).map_err(|e| e.say()) {
        Ok(v) => Msg::Saved(me_from(&v)),
        Err(e) => Msg::Failed(e),
    }
}

/// Sign this computer out on the server (its token stops working). Signed
/// out here whatever the server says.
pub fn sign_out(base: &str, device: &str) -> Msg {
    let mut api = Api::new(base);
    if api
        .sign_in(&Cred::Device(device.to_string()), &|_| {})
        .is_ok()
    {
        let _ = api.json("POST", "/v1/signout", &json!({}));
    }
    Msg::SignedOut
}

