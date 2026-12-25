//! Offline downloads: saves Drive videos to a folder on this PC so they play with no internet.
//! One file downloads at a time; partial files resume with Range requests. See docs/downloads-windows.md.

use crate::auth::{GoogleAuth, UA};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Free space kept back: 1 GB, or 5% of the disk if that is smaller.
pub fn reserve(total: u64) -> u64 {
    (1u64 << 30).min(total / 20)
}

/// Whether `size` more bytes fit, given what is already queued. Err carries (needed, available) in bytes.
pub fn fits(size: u64, queued: u64, free: u64, total: u64) -> Result<(), (u64, u64)> {
    let avail = free.saturating_sub(reserve(total));
    let needed = size + queued;
    if needed <= avail {
        Ok(())
    } else {
        Err((needed, avail))
    }
}

/// A finished video counts as watched for "delete after watching" only when it reached the last 30 seconds (or the
/// end) and at least half of what was left when this session started was actually played, so skipping to the credits
/// never deletes a file.
pub fn really_watched(pos: f64, dur: f64, start: f64, played: f64, finished: bool) -> bool {
    if dur <= 0.0 {
        return false;
    }
    let near_end = finished || pos >= dur - 30.0;
    near_end && played >= (dur - start).max(0.0) * 0.5
}

/// Saved file name: the Drive id plus the original extension, so two "S01E01.mkv" from different folders never meet.
pub fn file_name(id: &str, name: &str) -> String {
    let clean_id: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    let ext: String = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect();
    if ext.is_empty() {
        clean_id
    } else {
        format!("{}.{}", clean_id, ext)
    }
}

/// What to do with a reply to a download request that started at byte `from`.
#[derive(Debug, PartialEq)]
pub enum Reply {
    /// Append the body to the partial file.
    Append,
    /// Start the file again from byte 0 (the server ignored the range, or the file changed on Drive).
    Restart,
}

/// `total` is the size in Content-Range (for 206), `expected` the size Drive listed (or None).
pub fn judge_reply(status: u16, from: u64, total: Option<u64>, expected: Option<u64>) -> Reply {
    match status {
        206 => match (total, expected) {
            (Some(t), Some(e)) if t != e => Reply::Restart,
            _ => Reply::Append,
        },
        _ if from > 0 => Reply::Restart,
        _ => Reply::Append,
    }
}

pub fn human(b: u64) -> String {
    let f = b as f64;
    if f >= 1073741824.0 {
        format!("{:.1} GB", f / 1073741824.0)
    } else if f >= 1048576.0 {
        format!("{:.0} MB", f / 1048576.0)
    } else {
        format!("{} KB", b / 1024)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Disk space

#[cfg(windows)]
pub fn disk_space(dir: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, free: *mut u64, total: *mut u64, total_free: *mut u64) -> i32;
    }
    let mut p = dir.to_path_buf();
    while !p.exists() {
        p = p.parent()?.to_path_buf();
    }
    let w: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let (mut free, mut total, mut tf) = (0u64, 0u64, 0u64);
    if unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, &mut tf) } != 0 {
        Some((free, total))
    } else {
        None
    }
}

#[cfg(not(windows))]
pub fn disk_space(_dir: &Path) -> Option<(u64, u64)> {
    None
}

fn disk_full(e: &std::io::Error) -> bool {
    // ERROR_HANDLE_DISK_FULL, ERROR_DISK_FULL, ENOSPC
    matches!(e.raw_os_error(), Some(39) | Some(112) | Some(28))
}

// ---------------------------------------------------------------------------------------------------------------
// State

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum Status {
    Queued,
    Active,
    Paused,
    /// No connection: retrying by itself.
    Waiting,
    /// The disk filled up; Resume continues once there is room.
    Full,
    Failed,
    Done,
    /// Being deleted while the worker still has the file open.
    Removing,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Dl {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub mime: String,
    /// Size Drive reports, -1 when unknown.
    pub size: i64,
    /// Folder the video lives in on Drive, for Continue watching and next episode.
    #[serde(default)]
    pub path: Vec<(String, String)>,
    /// Google account that saved it; only that account sees it.
    pub account: String,
    /// Full path of the finished file (the partial one has ".part" added).
    pub file: String,
    pub status: Status,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub done: u64,
}

impl Dl {
    pub fn part(&self) -> PathBuf {
        PathBuf::from(format!("{}.part", self.file))
    }

    pub fn missing(&self) -> bool {
        self.status == Status::Done && !Path::new(&self.file).exists()
    }

    /// Bytes still to fetch (for space checks of the queue).
    pub fn left(&self) -> u64 {
        if self.status == Status::Done || self.size < 0 {
            0
        } else {
            (self.size as u64).saturating_sub(self.done)
        }
    }

    pub fn status_text(&self) -> String {
        let pct = if self.size > 0 { format!("{}%", (self.done as f64 * 100.0 / self.size as f64).floor() as u64) } else { human(self.done) };
        match self.status {
            Status::Queued => "Waiting to start".into(),
            Status::Active => format!("Downloading {}", pct),
            Status::Paused => format!("Paused at {}", pct),
            Status::Waiting => "Waiting for network".into(),
            Status::Full => "Storage full".into(),
            Status::Failed => if self.note.is_empty() { "Failed".into() } else { format!("Failed: {}", self.note) },
            Status::Done if self.missing() => "Missing (the file was deleted)".into(),
            Status::Done => "Downloaded".into(),
            Status::Removing => "Deleting...".into(),
        }
    }
}

#[derive(Default)]
struct State {
    list: Vec<Dl>,
    account: String,
    dirty: bool,
}

fn state_file() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    Path::new(&base).join("foyer").join("downloads.json")
}

/// The default download folder: Videos\Foyer in the user's profile.
pub fn default_dir() -> PathBuf {
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    Path::new(&home).join("Videos").join("Foyer")
}

fn save(st: &mut State) {
    if !st.dirty {
        return;
    }
    let p = state_file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(t) = serde_json::to_string_pretty(&st.list) {
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, t).is_ok() && std::fs::rename(&tmp, &p).is_ok() {
            st.dirty = false;
        }
    }
}

#[derive(Clone)]
pub struct Downloads {
    st: Arc<Mutex<State>>,
}

impl Downloads {
    /// Loads the saved queue and starts the worker. Unfinished downloads continue by themselves.
    pub fn start(google: Arc<GoogleAuth>, ctx: eframe::egui::Context) -> Downloads {
        let mut list: Vec<Dl> = std::fs::read_to_string(state_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        list.retain(|d| d.status != Status::Removing || {
            let _ = std::fs::remove_file(d.part());
            false
        });
        for d in list.iter_mut() {
            if matches!(d.status, Status::Active | Status::Waiting) {
                d.status = Status::Queued;
            }
            if d.status != Status::Done {
                d.done = std::fs::metadata(d.part()).map(|m| m.len()).unwrap_or(0);
            }
        }
        let dl = Downloads { st: Arc::new(Mutex::new(State { list, account: String::new(), dirty: false })) };
        let d2 = dl.clone();
        std::thread::spawn(move || d2.worker(&google, &ctx));
        dl
    }

    /// Only this account's downloads are shown and downloaded.
    pub fn set_account(&self, email: &str) {
        if let Ok(mut s) = self.st.lock() {
            s.account = email.to_string();
        }
    }

    /// This account's downloads.
    pub fn list(&self) -> Vec<Dl> {
        self.st.lock().map(|s| s.list.iter().filter(|d| d.account == s.account).cloned().collect()).unwrap_or_default()
    }

    pub fn get(&self, id: &str) -> Option<Dl> {
        self.st.lock().ok().and_then(|s| s.list.iter().find(|d| d.id == id && d.account == s.account).cloned())
    }

    /// The saved file to play instead of streaming, when the download is finished and the file is still there.
    pub fn local_file(&self, id: &str) -> Option<String> {
        self.get(id).filter(|d| d.status == Status::Done && !d.missing()).map(|d| d.file)
    }

    /// Bytes still to download for this account's queue.
    pub fn queued_bytes(&self) -> u64 {
        self.list().iter().map(|d| d.left()).sum()
    }

    /// Bytes this account's downloads take on disk.
    pub fn used_bytes(&self) -> u64 {
        self.list().iter().map(|d| if d.status == Status::Done { std::fs::metadata(&d.file).map(|m| m.len()).unwrap_or(0) } else { d.done }).sum()
    }

    pub fn active_count(&self) -> usize {
        self.list().iter().filter(|d| matches!(d.status, Status::Queued | Status::Active | Status::Waiting)).count()
    }

    /// Adds videos to the queue (ones already there are left alone). Returns how many were added.
    pub fn add(&self, items: &[(crate::drive::Item, Vec<(String, String)>)], dir: &Path) -> Result<usize, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not make the folder {} ({})", dir.display(), e))?;
        let mut s = self.st.lock().map_err(|_| "busy".to_string())?;
        let acct = s.account.clone();
        let mut n = 0;
        for (it, path) in items {
            if s.list.iter().any(|d| d.id == it.id && d.account == acct) {
                continue;
            }
            let file = dir.join(file_name(&it.id, &it.name)).to_string_lossy().into_owned();
            s.list.push(Dl { id: it.id.clone(), name: it.name.clone(), mime: it.mime.clone(), size: it.size, path: path.clone(), account: acct.clone(), file, status: Status::Queued, note: String::new(), done: 0 });
            n += 1;
        }
        s.dirty = true;
        save(&mut s);
        Ok(n)
    }

    fn set_status(&self, id: &str, from: &[Status], to: Status) {
        if let Ok(mut s) = self.st.lock() {
            let acct = s.account.clone();
            if let Some(d) = s.list.iter_mut().find(|d| d.id == id && d.account == acct && from.contains(&d.status)) {
                d.status = to;
                d.note.clear();
                s.dirty = true;
            }
            save(&mut s);
        }
    }

    pub fn pause(&self, id: &str) {
        self.set_status(id, &[Status::Queued, Status::Active, Status::Waiting], Status::Paused);
    }

    /// Resume, retry or download again.
    pub fn resume(&self, id: &str) {
        if self.get(id).map(|d| d.missing()).unwrap_or(false) {
            if let Ok(mut s) = self.st.lock() {
                let acct = s.account.clone();
                if let Some(d) = s.list.iter_mut().find(|d| d.id == id && d.account == acct) {
                    d.status = Status::Queued;
                    d.done = 0;
                    s.dirty = true;
                }
                save(&mut s);
            }
            return;
        }
        self.set_status(id, &[Status::Paused, Status::Full, Status::Failed], Status::Queued);
    }

    /// Deletes the download (finished file or partial one) and removes it from the list.
    pub fn remove(&self, id: &str) {
        if let Ok(mut s) = self.st.lock() {
            let acct = s.account.clone();
            if let Some(i) = s.list.iter().position(|d| d.id == id && d.account == acct) {
                if matches!(s.list[i].status, Status::Active | Status::Waiting) {
                    // The worker has the file open; it deletes it when it lets go.
                    s.list[i].status = Status::Removing;
                } else {
                    let d = s.list.remove(i);
                    let _ = std::fs::remove_file(&d.file);
                    let _ = std::fs::remove_file(d.part());
                }
                s.dirty = true;
            }
            save(&mut s);
        }
    }

    /// Deletes every download of this account (used when signing out).
    pub fn remove_all(&self) {
        for d in self.list() {
            self.remove(&d.id);
        }
    }

    fn update(&self, id: &str, acct: &str, f: impl FnOnce(&mut Dl)) -> Option<Status> {
        let mut s = self.st.lock().ok()?;
        let d = s.list.iter_mut().find(|d| d.id == id && d.account == acct)?;
        f(d);
        let st = d.status;
        Some(st)
    }

    fn persist(&self) {
        if let Ok(mut s) = self.st.lock() {
            s.dirty = true;
            save(&mut s);
        }
    }

    fn worker(&self, google: &GoogleAuth, ctx: &eframe::egui::Context) {
        loop {
            let job = {
                let mut s = match self.st.lock() {
                    Ok(s) => s,
                    Err(_) => return,
                };
                let acct = s.account.clone();
                let next = if acct.is_empty() { None } else { s.list.iter_mut().find(|d| d.account == acct && d.status == Status::Queued) };
                next.map(|d| {
                    d.status = Status::Active;
                    d.clone()
                })
            };
            let Some(job) = job else {
                std::thread::sleep(Duration::from_millis(700));
                continue;
            };
            self.persist();
            let (status, note) = self.fetch(google, &job, ctx);
            let mut gone = false;
            let st = self.update(&job.id, &job.account, |d| {
                if d.status == Status::Removing {
                    gone = true;
                } else if matches!(d.status, Status::Active | Status::Waiting) {
                    d.status = status;
                    d.note = note;
                }
            });
            if gone || st.is_none() {
                let _ = std::fs::remove_file(job.part());
                let _ = std::fs::remove_file(&job.file);
                if let Ok(mut s) = self.st.lock() {
                    s.list.retain(|d| !(d.id == job.id && d.account == job.account && d.status == Status::Removing));
                }
            }
            self.persist();
            ctx.request_repaint();
        }
    }

    /// Downloads one file until it is done, paused, removed or fails. Returns the status (and note) to store.
    fn fetch(&self, google: &GoogleAuth, job: &Dl, ctx: &eframe::egui::Context) -> (Status, String) {
        let part = job.part();
        let expected = if job.size > 0 { Some(job.size as u64) } else { None };
        let dir = Path::new(&job.file).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut retried_401 = false;
        let mut backoff = 5u64;
        let url = format!("https://www.googleapis.com/drive/v3/files/{}?alt=media&supportsAllDrives=true", job.id);
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(60)).build();
        loop {
            let still = |me: &Self| me.update(&job.id, &job.account, |_| {}).map(|s| matches!(s, Status::Active | Status::Waiting)).unwrap_or(false);
            if !still(self) {
                return (Status::Paused, String::new());
            }
            let mut have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            if let Some(e) = expected {
                if have == e {
                    return finish(&part, job, expected);
                }
                if have > e {
                    let _ = std::fs::remove_file(&part);
                    have = 0;
                }
            }
            let token = match google.access_token() {
                Ok(t) => t,
                Err(e) if e.contains("Not signed in") => return (Status::Paused, String::new()),
                Err(_) => {
                    self.wait_net(job, &mut backoff, ctx);
                    continue;
                }
            };
            let mut req = agent.get(&url).set("Authorization", &format!("Bearer {}", token)).set("User-Agent", UA);
            if have > 0 {
                req = req.set("Range", &format!("bytes={}-", have));
            }
            let resp = match req.call() {
                Ok(r) => r,
                Err(ureq::Error::Status(401, _)) if !retried_401 => {
                    retried_401 = true;
                    google.forget_access();
                    continue;
                }
                Err(ureq::Error::Status(416, _)) if have > 0 => {
                    let _ = std::fs::remove_file(&part);
                    continue;
                }
                Err(ureq::Error::Status(code, r)) => return (Status::Failed, drive_message(code, r)),
                Err(_) => {
                    self.wait_net(job, &mut backoff, ctx);
                    continue;
                }
            };
            let total = resp.header("Content-Range").and_then(|c| c.rsplit('/').next()).and_then(|t| t.trim().parse::<u64>().ok());
            let mut file = match judge_reply(resp.status(), have, total, expected) {
                Reply::Restart => {
                    have = 0;
                    std::fs::File::create(&part)
                }
                Reply::Append => std::fs::OpenOptions::new().create(true).append(true).open(&part),
            };
            let f = match file.as_mut() {
                Ok(f) => f,
                Err(e) => return (Status::Failed, format!("could not write to {} ({})", dir.display(), e)),
            };
            let _ = self.update(&job.id, &job.account, |d| {
                if d.status == Status::Waiting {
                    d.status = Status::Active;
                }
                d.done = have;
            });
            backoff = 5;
            let mut reader = resp.into_reader();
            let mut buf = vec![0u8; 256 * 1024];
            let mut since_check = 0u64;
            let mut last_ui = Instant::now();
            let ended_ok = loop {
                let n = match reader.read(&mut buf) {
                    Ok(0) => break true,
                    Ok(n) => n,
                    Err(_) => break false,
                };
                if let Err(e) = f.write_all(&buf[..n]) {
                    if disk_full(&e) {
                        return (Status::Full, String::new());
                    }
                    return (Status::Failed, format!("could not write the file ({})", e));
                }
                have += n as u64;
                since_check += n as u64;
                if since_check >= 64 << 20 {
                    since_check = 0;
                    if let Some((free, _)) = disk_space(&dir) {
                        if free < 256 << 20 {
                            return (Status::Full, String::new());
                        }
                    }
                }
                if last_ui.elapsed() > Duration::from_millis(500) {
                    last_ui = Instant::now();
                    let st = self.update(&job.id, &job.account, |d| d.done = have);
                    if !matches!(st, Some(Status::Active)) {
                        return (Status::Paused, String::new());
                    }
                    ctx.request_repaint();
                }
            };
            let _ = f.flush();
            drop(file);
            let _ = self.update(&job.id, &job.account, |d| d.done = have);
            match expected {
                Some(e) if have >= e => return finish(&part, job, expected),
                None if ended_ok => return finish(&part, job, expected),
                _ => self.wait_net(job, &mut backoff, ctx),
            }
        }
    }

    /// Marks the download as waiting for the network and sleeps a while (less if it gets paused or removed).
    fn wait_net(&self, job: &Dl, backoff: &mut u64, ctx: &eframe::egui::Context) {
        let _ = self.update(&job.id, &job.account, |d| {
            if d.status == Status::Active {
                d.status = Status::Waiting;
            }
        });
        ctx.request_repaint();
        let until = Instant::now() + Duration::from_secs(*backoff);
        *backoff = (*backoff * 2).min(60);
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(500));
            if !matches!(self.update(&job.id, &job.account, |_| {}), Some(Status::Waiting)) {
                return;
            }
        }
    }
}

fn finish(part: &Path, job: &Dl, expected: Option<u64>) -> (Status, String) {
    let len = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    if let Some(e) = expected {
        if len != e {
            return (Status::Failed, "Download incomplete".into());
        }
    }
    let _ = std::fs::remove_file(&job.file);
    match std::fs::rename(part, &job.file) {
        Ok(()) => (Status::Done, String::new()),
        Err(e) => (Status::Failed, format!("could not finish the file ({})", e)),
    }
}

/// Drive's own explanation for a refusal (quota exceeded, no access, deleted).
fn drive_message(code: u16, r: ureq::Response) -> String {
    let body = r.into_string().unwrap_or_default();
    let msg = serde_json::from_str::<serde_json::Value>(&body).ok().and_then(|v| v["error"]["message"].as_str().map(String::from)).unwrap_or_default();
    match (code, msg.is_empty()) {
        (_, false) => msg.chars().take(160).collect(),
        (403, true) => "Google Drive refused the download".into(),
        (404, true) => "the file is no longer on Google Drive".into(),
        _ => format!("Google Drive said {}", code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    #[test]
    fn space_checks_keep_a_reserve() {
        assert_eq!(reserve(500 * GB), GB);
        assert_eq!(reserve(10 * GB), GB / 2);
        assert!(fits(2 * GB, 0, 4 * GB, 500 * GB).is_ok());
        assert_eq!(fits(2 * GB, 2 * GB, 4 * GB, 500 * GB), Err((4 * GB, 3 * GB)));
        assert!(fits(1, 0, 0, 0).is_err());
    }

    #[test]
    fn watched_needs_real_playing() {
        // played through from the start
        assert!(really_watched(2980.0, 3000.0, 0.0, 2900.0, false));
        // jumped to the credits
        assert!(!really_watched(2990.0, 3000.0, 0.0, 30.0, false));
        // resumed near the end and watched what was left
        assert!(really_watched(3000.0, 3000.0, 2400.0, 590.0, true));
        // stopped in the middle
        assert!(!really_watched(1500.0, 3000.0, 0.0, 1500.0, false));
        assert!(!really_watched(10.0, 0.0, 0.0, 10.0, true));
    }

    #[test]
    fn names() {
        assert_eq!(file_name("1AbC_-x", "Show S01E01.MKV"), "1AbC_-x.mkv");
        assert_eq!(file_name("a/b\\c", "noext"), "abc");
        assert_eq!(file_name("id", "x.m$p4"), "id.mp4");
    }

    #[test]
    fn replies() {
        assert_eq!(judge_reply(206, 100, Some(1000), Some(1000)), Reply::Append);
        assert_eq!(judge_reply(206, 100, Some(999), Some(1000)), Reply::Restart);
        assert_eq!(judge_reply(200, 100, None, Some(1000)), Reply::Restart);
        assert_eq!(judge_reply(200, 0, None, Some(1000)), Reply::Append);
        assert_eq!(judge_reply(206, 100, None, None), Reply::Append);
    }

    #[test]
    fn status_lines() {
        let mut d = Dl { id: "x".into(), name: "n".into(), mime: String::new(), size: 200, path: vec![], account: "a".into(), file: "/nonexistent/x.mkv".into(), status: Status::Active, note: String::new(), done: 50 };
        assert_eq!(d.status_text(), "Downloading 25%");
        assert_eq!(d.left(), 150);
        d.status = Status::Done;
        assert!(d.missing());
        assert_eq!(d.left(), 0);
    }
}
