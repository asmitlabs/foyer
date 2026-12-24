//! Local streaming proxy. Players get a plain http://127.0.0.1 URL; the proxy adds the Google login
//! and forwards Range requests to Drive, so seeking and full quality work in any player.

use crate::auth::{pct_encode, random_token, GoogleAuth, UA};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub struct Proxy {
    port: u16,
    secret: String,
}

impl Proxy {
    pub fn url(&self, id: &str, name: &str) -> String {
        format!("http://127.0.0.1:{}/s/{}/{}/{}", self.port, self.secret, id, pct_encode(name))
    }
}

fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(120)).build())
}

pub fn start(google: Arc<GoogleAuth>) -> Result<Proxy, String> {
    let server = tiny_http::Server::http("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = server.server_addr().to_ip().map(|a| a.port()).ok_or("could not start the local player link")?;
    let secret = random_token(24);
    let secret2 = secret.clone();
    std::thread::spawn(move || {
        for req in server.incoming_requests() {
            let (g, s) = (google.clone(), secret2.clone());
            std::thread::spawn(move || handle(req, &g, &s, port));
        }
    });
    Ok(Proxy { port, secret })
}

fn reply(req: tiny_http::Request, code: u16, msg: &str) {
    let _ = req.respond(tiny_http::Response::from_string(msg.to_string()).with_status_code(code));
}

fn hdr(k: &str, v: &str) -> Option<tiny_http::Header> {
    tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).ok()
}

fn handle(req: tiny_http::Request, g: &GoogleAuth, secret: &str, port: u16) {
    // Only answer requests addressed to the loopback name, which blocks DNS-rebinding from web pages.
    let host_ok = req.headers().iter().any(|h| {
        h.field.equiv("Host") && {
            let v = h.value.as_str();
            v == format!("127.0.0.1:{}", port) || v == format!("localhost:{}", port)
        }
    });
    if !host_ok {
        return reply(req, 403, "forbidden");
    }
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("").to_string();
    let parts: Vec<&str> = path.split('/').collect();
    let id_ok = parts.len() >= 4 && !parts[3].is_empty() && parts[3].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !(id_ok && parts[1] == "s" && parts[2] == secret) {
        return reply(req, 404, "not found");
    }
    let id = parts[3].to_string();
    let is_head = *req.method() == tiny_http::Method::Head;
    let range = req.headers().iter().find(|h| h.field.equiv("Range")).map(|h| h.value.as_str().to_string());
    let token = match g.access_token() {
        Ok(t) => t,
        Err(e) => return reply(req, 401, &e),
    };
    let upstream = format!("https://www.googleapis.com/drive/v3/files/{}?alt=media&supportsAllDrives=true", id);
    let range_hdr = if is_head { Some("bytes=0-0".to_string()) } else { range };
    let mut r = agent().get(&upstream).set("Authorization", &format!("Bearer {}", token)).set("User-Agent", UA);
    if let Some(rg) = &range_hdr {
        r = r.set("Range", rg);
    }
    let resp = match r.call() {
        Ok(x) => x,
        Err(ureq::Error::Status(code, x)) => {
            let m = x.into_string().unwrap_or_default();
            let c = match code {
                401 | 403 | 404 | 416 => code,
                _ => 502,
            };
            return reply(req, c, &m.chars().take(300).collect::<String>());
        }
        Err(e) => return reply(req, 502, &e.to_string()),
    };
    let status = resp.status();
    let ctype = resp.header("Content-Type").unwrap_or("application/octet-stream").to_string();
    let crange = resp.header("Content-Range").map(String::from);
    let clen = resp.header("Content-Length").and_then(|v| v.parse::<usize>().ok());
    let mut headers: Vec<tiny_http::Header> = [hdr("Content-Type", &ctype), hdr("Accept-Ranges", "bytes")].into_iter().flatten().collect();
    if is_head {
        let total = crange.as_deref().and_then(|c| c.rsplit('/').next()).and_then(|t| t.parse::<usize>().ok()).or(clen);
        let r = tiny_http::Response::new(tiny_http::StatusCode(200), headers, std::io::empty(), total, None);
        let _ = req.respond(r);
        return;
    }
    if let Some(c) = crange.as_deref().and_then(|c| hdr("Content-Range", c)) {
        headers.push(c);
    }
    let body = resp.into_reader();
    let r = tiny_http::Response::new(tiny_http::StatusCode(status), headers, body, clen, None);
    let _ = req.respond(r);
}
