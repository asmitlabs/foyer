//! Developer check: `foyer.exe --selftest out.txt` with FOYER_TEST_REFRESH_TOKEN set.
//! Lists Drive, finds a video, and reads it through the local proxy. Writes a report; never prints the token.

use crate::{auth::GoogleAuth, drive, proxy};
use std::io::Read;
use std::sync::Arc;

pub fn run(out: &str) {
    let mut log: Vec<String> = Vec::new();
    let ok = check(&mut log);
    log.push(if ok { "RESULT: PASS".into() } else { "RESULT: FAIL".into() });
    let _ = std::fs::write(out, log.join("\n"));
}

fn check(log: &mut Vec<String>) -> bool {
    let rt = match std::env::var("FOYER_TEST_REFRESH_TOKEN") {
        Ok(v) if !v.is_empty() => v,
        _ => {
            log.push("FOYER_TEST_REFRESH_TOKEN not set".into());
            return false;
        }
    };
    let g = Arc::new(GoogleAuth::new());
    g.set_refresh(Some(rt));
    let token = match g.access_token() {
        Ok(t) => t,
        Err(e) => {
            log.push(format!("token refresh failed: {}", e));
            return false;
        }
    };
    log.push("token refresh: ok".into());
    let home = match drive::home(&token, &[]) {
        Ok(h) => h,
        Err(e) => {
            log.push(format!("home failed: {}", e));
            return false;
        }
    };
    log.push(format!("home entries: {}", home.len()));
    for h in home.iter().take(8) {
        log.push(format!("  [{}] {}", h.section, h.name));
    }
    // breadth-first search for a video, at most 14 folder listings
    let mut queue: Vec<String> = home.iter().filter(|i| i.section == "Suggested" || i.section == "Your library").map(|i| i.id.clone()).collect();
    let mut found: Option<drive::Item> = None;
    let mut calls = 0;
    while !queue.is_empty() && calls < 14 && found.is_none() {
        let id = queue.remove(0);
        calls += 1;
        match drive::children(&token, &id) {
            Ok(items) => {
                for it in items {
                    if it.is_video() && found.is_none() {
                        found = Some(it);
                    } else if it.is_dir() {
                        queue.push(it.id);
                    }
                }
            }
            Err(e) => log.push(format!("listing failed: {}", e)),
        }
    }
    let v = match found {
        Some(v) => v,
        None => {
            log.push("no video found in the first folders".into());
            return false;
        }
    };
    log.push(format!("video: {} ({} bytes)", v.name, v.size));
    let p = match proxy::start(g.clone()) {
        Ok(p) => p,
        Err(e) => {
            log.push(format!("proxy failed: {}", e));
            return false;
        }
    };
    let url = p.url(&v.id, &v.name);
    let mut pass = true;
    match ureq::get(&url).set("Range", "bytes=0-1023").call() {
        Ok(r) => {
            let status = r.status();
            let mut buf = Vec::new();
            let _ = r.into_reader().take(4096).read_to_end(&mut buf);
            log.push(format!("range read: status {} bytes {}", status, buf.len()));
            if status != 206 || buf.len() != 1024 {
                pass = false;
            }
        }
        Err(e) => {
            log.push(format!("range read failed: {}", e));
            pass = false;
        }
    }
    match ureq::head(&url).call() {
        Ok(r) => {
            let len = r.header("Content-Length").unwrap_or("?").to_string();
            log.push(format!("head: status {} length {}", r.status(), len));
            if v.size >= 0 && len != v.size.to_string() {
                pass = false;
            }
        }
        Err(e) => {
            log.push(format!("head failed: {}", e));
            pass = false;
        }
    }
    let bad = format!("http://127.0.0.1:{}/s/wrong/{}/x", url.split(':').nth(2).and_then(|s| s.split('/').next()).unwrap_or("0"), v.id);
    match ureq::get(&bad).call() {
        Err(ureq::Error::Status(c, _)) => log.push(format!("wrong secret is refused: {}", c)),
        _ => {
            log.push("wrong secret was NOT refused".into());
            pass = false;
        }
    }
    pass
}
