//! Google sign-in (OAuth 2.0 for desktop apps with PKCE and a loopback redirect) and token storage.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const UA: &str = "Foyer/0.1 (Asmit Labs)";
const LOOPBACK_PORTS: [u16; 5] = [53127, 53128, 53129, 53130, 53131];
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const SCOPE: &str = "https://www.googleapis.com/auth/drive.readonly openid email";

pub fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(v) = hex {
                out.push(v);
                i += 3;
                continue;
            }
        }
        if b[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(b[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn random_token(n: usize) -> String {
    let mut b = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut b);
    B64.encode(b)
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><meta charset=utf-8><title>Foyer</title><body style=\"margin:0;background:#15171d;color:#f4f1ea;font-family:Segoe UI,Arial,sans-serif;display:flex;align-items:center;justify-content:center;height:100vh\"><div style=\"text-align:center;max-width:420px\"><div style=\"font-size:34px;font-weight:700\">Foyer</div><div style=\"color:#a9acb5;margin-bottom:28px\">by Asmit Labs</div><div style=\"font-size:22px;color:#f2a93b;margin-bottom:10px\">{}</div><div style=\"color:#a9acb5\">{}</div></div></body>",
        html_escape(title),
        html_escape(body)
    )
}

fn html_response(status: u16, html: String) -> tiny_http::Response<std::io::Cursor<Vec<u8>>> {
    let mut r = tiny_http::Response::from_string(html).with_status_code(status);
    if let Ok(h) = tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..]) {
        r = r.with_header(h);
    }
    r
}

fn bind() -> Result<(tiny_http::Server, String), String> {
    for p in LOOPBACK_PORTS {
        if let Ok(s) = tiny_http::Server::http(("127.0.0.1", p)) {
            return Ok((s, format!("http://127.0.0.1:{}", p)));
        }
    }
    Err("Foyer needs one of the local ports 53127 to 53131 to be free for sign-in".into())
}

struct Flow {
    code: String,
    verifier: String,
    redirect_uri: String,
}

fn browser_flow(client_id: &str, extra: &[(&str, &str)]) -> Result<Flow, String> {
    let (server, base) = bind()?;
    let redirect_uri = format!("{}/callback", base);
    let verifier = random_token(48);
    let challenge = B64.encode(Sha256::digest(verifier.as_bytes()));
    let state = random_token(18);
    let mut q: Vec<(String, String)> = vec![
        ("response_type".into(), "code".into()),
        ("client_id".into(), client_id.into()),
        ("redirect_uri".into(), redirect_uri.clone()),
        ("scope".into(), SCOPE.into()),
        ("state".into(), state.clone()),
        ("code_challenge".into(), challenge),
        ("code_challenge_method".into(), "S256".into()),
        ("access_type".into(), "offline".into()),
        ("prompt".into(), "consent".into()),
    ];
    for (k, v) in extra {
        q.push(((*k).into(), (*v).into()));
    }
    let query: Vec<String> = q.iter().map(|(k, v)| format!("{}={}", pct_encode(k), pct_encode(v))).collect();
    let url = format!("{}?{}", AUTH_URL, query.join("&"));
    webbrowser::open(&url).map_err(|e| format!("Could not open your browser: {}", e))?;

    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("Timed out waiting for sign-in".into());
        }
        match server.recv_timeout(left.min(Duration::from_secs(1))) {
            Ok(Some(req)) => {
                let url = req.url().to_string();
                if !url.starts_with("/callback") {
                    let _ = req.respond(tiny_http::Response::empty(404));
                    continue;
                }
                let qs = url.splitn(2, '?').nth(1).unwrap_or("");
                let mut code = None;
                let mut got_state = None;
                let mut error = None;
                for pair in qs.split('&') {
                    let mut it = pair.splitn(2, '=');
                    let (k, v) = (it.next().unwrap_or(""), pct_decode(it.next().unwrap_or("")));
                    match k {
                        "code" => code = Some(v),
                        "state" => got_state = Some(v),
                        "error" => error = Some(v),
                        _ => {}
                    }
                }
                if got_state.as_deref() != Some(state.as_str()) {
                    let _ = req.respond(html_response(400, page("Sign-in failed", "This sign-in link did not come from Foyer.")));
                    continue;
                }
                if let Some(e) = error {
                    let _ = req.respond(html_response(400, page("Sign-in cancelled", &e)));
                    return Err(format!("Google sign-in was not completed ({})", e));
                }
                if let Some(code) = code {
                    let _ = req.respond(html_response(200, page("You are signed in", "You can close this tab and go back to Foyer.")));
                    return Ok(Flow { code, verifier, redirect_uri });
                }
                let _ = req.respond(html_response(400, page("Sign-in failed", "No sign-in code was received.")));
            }
            Ok(None) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
}

#[derive(Deserialize)]
struct TokenResp {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

fn post_form(url: &str, form: &[(&str, &str)]) -> Result<TokenResp, String> {
    match ureq::post(url).set("User-Agent", UA).timeout(Duration::from_secs(30)).send_form(form) {
        Ok(r) => r.into_json::<TokenResp>().map_err(|e| format!("Unexpected sign-in response: {}", e)),
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            Err(format!("Google said {}: {}", code, body.chars().take(200).collect::<String>()))
        }
        Err(e) => Err(e.to_string()),
    }
}

fn creds() -> Result<(String, String), String> {
    let id = std::env::var("FOYER_GOOGLE_CLIENT_ID").ok().or_else(|| option_env!("FOYER_GOOGLE_CLIENT_ID").map(String::from));
    let secret = std::env::var("FOYER_GOOGLE_CLIENT_SECRET").ok().or_else(|| option_env!("FOYER_GOOGLE_CLIENT_SECRET").map(String::from));
    match (id, secret) {
        (Some(i), Some(s)) if !i.is_empty() && !s.is_empty() => Ok((i, s)),
        _ => Err("This build has no Google sign-in key (developer build)".into()),
    }
}

fn claims(jwt: &str) -> serde_json::Value {
    jwt.split('.')
        .nth(1)
        .and_then(|p| B64.decode(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// Opens the browser for Google sign-in. Returns (refresh token, account email).
pub fn sign_in(email_hint: &str) -> Result<(String, String), String> {
    let (id, secret) = creds()?;
    let mut extra: Vec<(&str, &str)> = vec![];
    if !email_hint.is_empty() {
        extra.push(("login_hint", email_hint));
    }
    let flow = browser_flow(&id, &extra)?;
    let t = post_form(
        TOKEN_URL,
        &[
            ("grant_type", "authorization_code"),
            ("code", &flow.code),
            ("redirect_uri", &flow.redirect_uri),
            ("client_id", &id),
            ("client_secret", &secret),
            ("code_verifier", &flow.verifier),
        ],
    )?;
    let refresh = t.refresh_token.ok_or("Google did not return a long-lived sign-in. Try again.")?;
    let email = t.id_token.as_deref().map(claims).and_then(|c| c["email"].as_str().map(String::from)).unwrap_or_default();
    Ok((refresh, email))
}

/// Holds the Google login and hands out fresh access tokens. Shared with the streaming proxy.
pub struct GoogleAuth {
    refresh: Mutex<Option<String>>,
    access: Mutex<Option<(String, Instant)>>,
}

impl GoogleAuth {
    pub fn new() -> Self {
        Self { refresh: Mutex::new(None), access: Mutex::new(None) }
    }

    pub fn set_refresh(&self, r: Option<String>) {
        *self.refresh.lock().unwrap() = r;
        *self.access.lock().unwrap() = None;
    }

    pub fn is_connected(&self) -> bool {
        self.refresh.lock().unwrap().is_some()
    }

    /// Drops the cached access token, so the next call gets a new one (after Google answered 401).
    pub fn forget_access(&self) {
        *self.access.lock().unwrap() = None;
    }

    pub fn access_token(&self) -> Result<String, String> {
        {
            let cached = self.access.lock().unwrap();
            if let Some((t, exp)) = cached.as_ref() {
                if Instant::now() < *exp {
                    return Ok(t.clone());
                }
            }
        }
        let refresh = self.refresh.lock().unwrap().clone().ok_or("Not signed in")?;
        let (id, secret) = creds()?;
        let t = post_form(
            TOKEN_URL,
            &[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &id), ("client_secret", &secret)],
        )?;
        let life = t.expires_in.unwrap_or(3600).saturating_sub(90);
        *self.access.lock().unwrap() = Some((t.access_token.clone(), Instant::now() + Duration::from_secs(life)));
        Ok(t.access_token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encoding_round_trips() {
        let s = "Movies & TV Shows (2020)/Amélie.mkv";
        assert_eq!(pct_decode(&pct_encode(s)), s);
    }

    #[test]
    fn percent_decoding_handles_plus_and_broken_escapes() {
        assert_eq!(pct_decode("a+b%2"), "a b%2");
        assert_eq!(pct_decode("%41%42"), "AB");
    }

    #[test]
    fn random_tokens_are_url_safe_and_distinct() {
        let (a, b) = (random_token(48), random_token(48));
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(a.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
    }

    #[test]
    fn reads_email_from_an_id_token() {
        let payload = B64.encode(br#"{"email":"someone@example.com"}"#);
        let jwt = format!("x.{}.y", payload);
        assert_eq!(claims(&jwt)["email"], "someone@example.com");
        assert!(claims("garbage").is_null());
    }

    #[test]
    fn html_pages_escape_text() {
        assert!(!page("<b>", "\"&").contains("<b>"));
    }
}

pub fn secret_get(key: &str) -> Option<String> {
    keyring::Entry::new("foyer", key).ok()?.get_password().ok()
}

pub fn secret_set(key: &str, val: &str) -> bool {
    keyring::Entry::new("foyer", key).and_then(|e| e.set_password(val)).is_ok()
}

pub fn secret_del(key: &str) {
    if let Ok(e) = keyring::Entry::new("foyer", key) {
        let _ = e.delete_credential();
    }
}
