//! Remembers how far you got in each video (continue watching) and which ones you finished.
//! Stored next to the config as `progress.json`; it only ever contains file ids, names and times.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Below this many seconds in, a video counts as not started.
const STARTED_AFTER: f64 = 20.0;
/// A video counts as watched when this fraction is played, or this many seconds are left.
const WATCHED_FRACTION: f64 = 0.92;
const WATCHED_TAIL: f64 = 90.0;
/// How many entries "Continue watching" shows.
pub const CONTINUE_MAX: usize = 8;

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Entry {
    pub name: String,
    pub mime: String,
    pub size: i64,
    pub pos: f64,
    pub dur: f64,
    /// Seconds since 1970 when it was last played.
    pub at: u64,
    /// Marked by hand or played to the end.
    #[serde(default)]
    pub watched: bool,
    /// The folder it lives in (id, name), so "Continue watching" can open it.
    #[serde(default)]
    pub path: Vec<(String, String)>,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum State {
    New,
    Partial(f64, f64),
    Watched,
}

pub fn state_of(e: &Entry) -> State {
    if e.watched || (e.dur > 0.0 && e.pos > 0.0 && (e.pos / e.dur >= WATCHED_FRACTION || e.dur - e.pos <= WATCHED_TAIL)) {
        State::Watched
    } else if e.pos >= STARTED_AFTER {
        State::Partial(e.pos, e.dur)
    } else {
        State::New
    }
}

#[derive(Default)]
pub struct Store {
    map: HashMap<String, Entry>,
    dirty: bool,
}

fn file_path() -> std::path::PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&base).join("foyer").join("progress.json")
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Store {
    pub fn load() -> Store {
        let map = std::fs::read_to_string(file_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Store { map, dirty: false }
    }

    pub fn save_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        let p = file_path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(t) = serde_json::to_string(&self.map) {
            if std::fs::write(p, t).is_ok() {
                self.dirty = false;
            }
        }
    }

    pub fn state(&self, id: &str) -> State {
        self.map.get(id).map(state_of).unwrap_or(State::New)
    }

    /// Where to start playing: the saved spot, a few seconds back, but only for videos that are partly watched.
    pub fn resume_point(&self, id: &str) -> f64 {
        match self.state(id) {
            State::Partial(pos, _) => (pos - 3.0).max(0.0),
            _ => 0.0,
        }
    }

    /// Stores the current position. `finished` is set once playback reached the end.
    pub fn record(&mut self, id: &str, name: &str, mime: &str, size: i64, path: &[(String, String)], pos: f64, dur: f64, finished: bool) {
        let e = self.map.entry(id.to_string()).or_default();
        e.name = name.to_string();
        e.mime = mime.to_string();
        e.size = size;
        e.path = path.to_vec();
        e.pos = if finished { dur } else { pos };
        e.dur = dur;
        e.at = now();
        if finished {
            e.watched = true;
        } else if e.watched && state_of(&Entry { watched: false, ..e.clone() }) != State::Watched {
            // played again from the start after being watched: it is in progress again
            e.watched = false;
        }
        self.dirty = true;
    }

    pub fn mark_watched(&mut self, id: &str, name: &str, mime: &str, size: i64, path: &[(String, String)]) {
        let e = self.map.entry(id.to_string()).or_default();
        e.name = name.to_string();
        e.mime = mime.to_string();
        e.size = size;
        e.path = path.to_vec();
        e.watched = true;
        e.at = now();
        self.dirty = true;
    }

    pub fn mark_unwatched(&mut self, id: &str) {
        if self.map.remove(id).is_some() {
            self.dirty = true;
        }
    }

    /// Unfinished videos, newest first, as (id, entry).
    pub fn continue_list(&self) -> Vec<(String, Entry)> {
        let mut v: Vec<(String, Entry)> =
            self.map.iter().filter(|(_, e)| matches!(state_of(e), State::Partial(..)) && !e.path.is_empty()).map(|(k, e)| (k.clone(), e.clone())).collect();
        v.sort_by(|a, b| b.1.at.cmp(&a.1.at));
        v.truncate(CONTINUE_MAX);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pos: f64, dur: f64) -> Entry {
        Entry { pos, dur, ..Default::default() }
    }

    #[test]
    fn states() {
        assert_eq!(state_of(&entry(5.0, 1400.0)), State::New);
        assert_eq!(state_of(&entry(600.0, 1400.0)), State::Partial(600.0, 1400.0));
        assert_eq!(state_of(&entry(1300.0, 1400.0)), State::Watched); // under 90 s left
        assert_eq!(state_of(&entry(6700.0, 7200.0)), State::Watched); // over 92 %
        assert_eq!(state_of(&entry(3000.0, 7200.0)), State::Partial(3000.0, 7200.0));
    }

    #[test]
    fn resume_and_continue() {
        let mut s = Store::default();
        let path = vec![("f1".to_string(), "Show".to_string())];
        s.record("a", "A.mkv", "video/x-matroska", 1, &path, 600.0, 1400.0, false);
        s.record("b", "B.mkv", "video/x-matroska", 1, &path, 30.0, 1400.0, false);
        s.record("c", "C.mkv", "video/x-matroska", 1, &path, 1400.0, 1400.0, true);
        assert_eq!(s.resume_point("a"), 597.0);
        assert_eq!(s.resume_point("c"), 0.0, "finished videos start over");
        assert_eq!(s.resume_point("zzz"), 0.0);
        assert_eq!(s.state("c"), State::Watched);
        let ids: Vec<String> = s.continue_list().into_iter().map(|e| e.0).collect();
        assert!(ids.contains(&"a".to_string()) && ids.contains(&"b".to_string()) && !ids.contains(&"c".to_string()));
    }

    #[test]
    fn marking_by_hand() {
        let mut s = Store::default();
        s.mark_watched("x", "X.mkv", "video/mp4", 1, &[]);
        assert_eq!(s.state("x"), State::Watched);
        s.mark_unwatched("x");
        assert_eq!(s.state("x"), State::New);
    }

    #[test]
    fn replaying_a_watched_video_makes_it_in_progress_again() {
        let mut s = Store::default();
        s.record("a", "A", "video/mp4", 1, &[], 1400.0, 1400.0, true);
        s.record("a", "A", "video/mp4", 1, &[], 300.0, 1400.0, false);
        assert_eq!(s.state("a"), State::Partial(300.0, 1400.0));
    }
}
