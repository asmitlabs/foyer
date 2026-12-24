//! Guesses a title from a file or folder name and looks up its poster and details on TMDB.
//! Lookups run on one background thread and are cached on disk, so each title is asked for once.

use crate::auth::UA;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

pub fn api_key() -> Option<String> {
    std::env::var("FOYER_TMDB_KEY")
        .ok()
        .or_else(|| option_env!("FOYER_TMDB_KEY").map(String::from))
        .filter(|k| !k.is_empty())
}

fn data_dir() -> std::path::PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&base).join("foyer")
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Guess {
    pub title: String,
    pub year: Option<u32>,
    pub episode: bool,
}

/// Tokens that mark the end of the title in a release-style name.
const STOP: &[&str] = &[
    "1080p", "720p", "2160p", "480p", "4k", "uhd", "web", "webrip", "web-dl", "webdl", "bluray", "blu-ray", "bdrip", "brrip",
    "hdrip", "dvdrip", "x264", "x265", "h264", "h265", "hevc", "avc", "aac", "ac3", "dts", "ddp5", "hdr", "hdr10", "10bit",
    "remux", "proper", "repack", "extended", "unrated", "dual", "multi", "nf", "amzn", "hmax", "dsnp", "yify", "yts", "rarbg",
    "fitgirl", "complete", "season", "seasons",
];

fn is_year(t: &str) -> Option<u32> {
    if t.len() == 4 && t.bytes().all(|b| b.is_ascii_digit()) {
        let y: u32 = t.parse().ok()?;
        if (1900..=2099).contains(&y) {
            return Some(y);
        }
    }
    None
}

/// 0 = not a season marker, 1 = "S01", 2 = "S01E02".
fn season_kind(t: &str) -> u8 {
    let lower = t.to_ascii_lowercase();
    let b = lower.as_bytes();
    if b.len() < 2 || b[0] != b's' {
        return 0;
    }
    let mut i = 1;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == 1 {
        return 0;
    }
    if i == b.len() {
        return 1;
    }
    if b[i] != b'e' {
        return 0;
    }
    i += 1;
    let e0 = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i > e0 && i == b.len() {
        2
    } else {
        0
    }
}

pub fn guess(name: &str, is_file: bool) -> Guess {
    let mut s = name.to_string();
    if is_file {
        if let Some(i) = s.rfind('.') {
            if s.len() - i <= 6 {
                s.truncate(i);
            }
        }
    }
    let cleaned: String = s.chars().map(|c| if matches!(c, '.' | '_' | '(' | ')' | '[' | ']' | '{' | '}') { ' ' } else { c }).collect();
    let tokens: Vec<&str> = cleaned.split_whitespace().collect();
    let episode = tokens.iter().any(|t| season_kind(t) == 2);
    let mut stop = tokens.len();
    for (i, t) in tokens.iter().enumerate() {
        if i == 0 {
            continue;
        }
        let lt = t.to_ascii_lowercase();
        if is_year(t).is_some() || season_kind(t) > 0 || STOP.contains(&lt.as_str()) {
            stop = i;
            break;
        }
    }
    let title = tokens[..stop].join(" ").trim_matches(|c: char| c == '-' || c == ' ').to_string();
    let year = tokens[stop..].iter().find_map(|t| is_year(t));
    Guess { title, year, episode }
}

/// Folder names like "Season 3", "S02", "Specials" or "Featurettes" are parts of a show, not titles.
pub fn is_generic(name: &str) -> bool {
    let l = name.to_lowercase();
    let first = l.split(|c: char| !c.is_alphanumeric()).find(|t| !t.is_empty()).unwrap_or("");
    matches!(
        first,
        "season" | "seasons" | "series" | "specials" | "special" | "extras" | "extra" | "featurettes" | "bonus" | "sample" | "subs" | "subtitles" | "disc" | "cd"
    ) || season_kind(first) > 0
}

/// True for the folder of a TV show (its name carries a season marker). Inside it, posters make no sense.
pub fn is_show_folder(name: &str) -> bool {
    let cleaned: String = name.chars().map(|c| if matches!(c, '.' | '_' | '(' | ')' | '[' | ']' | '{' | '}') { ' ' } else { c }).collect();
    cleaned.split_whitespace().any(|t| {
        let l = t.to_ascii_lowercase();
        season_kind(t) > 0 || l == "season" || l == "seasons"
    })
}

pub fn key_of(g: &Guess) -> String {
    format!("{}|{}", g.title.to_lowercase(), g.year.map(|y| y.to_string()).unwrap_or_default())
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Meta {
    pub title: String,
    pub year: String,
    pub overview: String,
    pub rating: f32,
    /// TMDB poster path such as "/abc.jpg"; empty when there is no poster.
    pub poster: String,
    /// "movie" or "tv".
    pub kind: String,
}

#[derive(Deserialize, Default)]
struct Search {
    #[serde(default)]
    results: Vec<Res>,
}

#[derive(Deserialize, Default)]
struct Res {
    #[serde(default)]
    media_type: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    first_air_date: Option<String>,
    #[serde(default)]
    vote_average: Option<f32>,
}

fn year_of(r: &Res) -> String {
    r.release_date.as_deref().or(r.first_air_date.as_deref()).unwrap_or("").chars().take(4).collect()
}

fn pick(results: Vec<Res>, year: Option<u32>) -> Option<Meta> {
    let usable: Vec<Res> = results.into_iter().filter(|r| r.media_type == "movie" || r.media_type == "tv").collect();
    let best = match year {
        Some(y) => {
            let ys = y.to_string();
            usable.iter().position(|r| year_of(r) == ys).or(if usable.is_empty() { None } else { Some(0) })
        }
        None => if usable.is_empty() { None } else { Some(0) },
    }?;
    let r = usable.into_iter().nth(best)?;
    Some(Meta {
        title: r.title.clone().or(r.name.clone()).unwrap_or_default(),
        year: year_of(&r),
        overview: r.overview.clone().unwrap_or_default(),
        rating: r.vote_average.unwrap_or(0.0),
        poster: r.poster_path.clone().unwrap_or_default(),
        kind: r.media_type.clone(),
    })
}

fn lookup(key: &str, g: &Guess) -> Result<Option<Meta>, String> {
    if g.title.len() < 2 {
        return Ok(None);
    }
    let resp = ureq::get("https://api.themoviedb.org/3/search/multi")
        .set("User-Agent", UA)
        .timeout(Duration::from_secs(20))
        .query("api_key", key)
        .query("query", &g.title)
        .query("include_adult", "false")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(c, _) => format!("TMDB said {}", c),
            other => other.to_string(),
        })?;
    let s: Search = resp.into_json().map_err(|e| e.to_string())?;
    Ok(pick(s.results, g.year))
}

fn poster_image(path: &str) -> Result<egui::ColorImage, String> {
    if !path.starts_with('/') || !path.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-')) {
        return Err("unexpected poster path".into());
    }
    let name: String = path.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect();
    let dir = data_dir().join("posters");
    let file = dir.join(&name);
    let bytes = match std::fs::read(&file) {
        Ok(b) => b,
        Err(_) => {
            let r = ureq::get(&format!("https://image.tmdb.org/t/p/w342{}", path))
                .set("User-Agent", UA)
                .timeout(Duration::from_secs(30))
                .call()
                .map_err(|e| e.to_string())?;
            let mut v = Vec::new();
            r.into_reader().take(6_000_000).read_to_end(&mut v).map_err(|e| e.to_string())?;
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&file, &v);
            v
        }
    };
    let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?.to_rgba8();
    let (w, h) = img.dimensions();
    Ok(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw()))
}

fn load_cache() -> HashMap<String, Option<Meta>> {
    std::fs::read_to_string(data_dir().join("meta.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_cache(c: &HashMap<String, Option<Meta>>) {
    let d = data_dir();
    let _ = std::fs::create_dir_all(&d);
    if let Ok(t) = serde_json::to_string(c) {
        let _ = std::fs::write(d.join("meta.json"), t);
    }
}

pub struct Req {
    pub gen: u64,
    pub key: String,
    pub guess: Guess,
}

pub enum Out {
    Done { key: String, meta: Option<Meta>, image: Option<egui::ColorImage> },
    Skipped(String),
}

pub fn spawn_worker(rx: Receiver<Req>, tx: Sender<Out>, gen: Arc<AtomicU64>, ctx: egui::Context) {
    std::thread::spawn(move || {
        let key = match api_key() {
            Some(k) => k,
            None => return,
        };
        let mut cache = load_cache();
        for req in rx {
            // Requests for a folder you have already left are dropped.
            if req.gen != gen.load(Ordering::SeqCst) {
                let _ = tx.send(Out::Skipped(req.key));
                ctx.request_repaint();
                continue;
            }
            let meta = match cache.get(&req.key) {
                Some(m) => m.clone(),
                None => match lookup(&key, &req.guess) {
                    Ok(m) => {
                        cache.insert(req.key.clone(), m.clone());
                        save_cache(&cache);
                        m
                    }
                    Err(_) => None,
                },
            };
            let image = meta.as_ref().filter(|m| !m.poster.is_empty()).and_then(|m| poster_image(&m.poster).ok());
            let _ = tx.send(Out::Done { key: req.key, meta, image });
            ctx.request_repaint();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(name: &str, file: bool) -> Guess {
        guess(name, file)
    }

    #[test]
    fn release_style_file_names() {
        let x = g("Spider-Man.No.Way.Home.2021.1080p.BluRay.x264-YIFY.mkv", true);
        assert_eq!(x.title, "Spider-Man No Way Home");
        assert_eq!(x.year, Some(2021));
        assert!(!x.episode);
    }

    #[test]
    fn plain_folder_with_year() {
        let x = g("The Matrix (1999)", false);
        assert_eq!(x.title, "The Matrix");
        assert_eq!(x.year, Some(1999));
    }

    #[test]
    fn season_and_extras_folders_are_not_titles() {
        for n in ["Season 1", "Season 08", "S02", "Specials", "Featurettes", "Extras", "Series 3"] {
            assert!(is_generic(n), "{}", n);
        }
        assert!(!is_generic("Open Season 2 (2008)"));
        assert!(!is_generic("Brooklyn Nine-Nine (2013)"));
        assert!(is_show_folder("Brooklyn Nine-Nine (2013) Season 1-8 S01-S08 (1080p BluRay x265)"));
        assert!(is_show_folder("The Chosen S04"));
        assert!(!is_show_folder("Inception (2010)"));
    }

    #[test]
    fn tv_folders_and_episodes() {
        assert_eq!(g("Breaking.Bad.S01.1080p", false).title, "Breaking Bad");
        let e = g("Breaking.Bad.S01E02.720p.mkv", true);
        assert_eq!(e.title, "Breaking Bad");
        assert!(e.episode);
    }

    #[test]
    fn a_year_that_is_the_title_is_kept() {
        let x = g("2012 (2009)", false);
        assert_eq!(x.title, "2012");
        assert_eq!(x.year, Some(2009));
    }

    #[test]
    fn brackets_and_season_words_end_the_title() {
        assert_eq!(g("Kakegurui XX [Season 2] [BDRip] [1080p]", false).title, "Kakegurui XX");
    }

    #[test]
    fn prefers_the_result_with_the_matching_year() {
        let mk = |t: &str, d: &str| Res { media_type: "movie".into(), title: Some(t.into()), release_date: Some(d.into()), ..Default::default() };
        let m = pick(vec![mk("Old", "1990-01-01"), mk("New", "2021-05-05")], Some(2021)).unwrap();
        assert_eq!(m.title, "New");
        let m = pick(vec![mk("Old", "1990-01-01"), mk("New", "2021-05-05")], None).unwrap();
        assert_eq!(m.title, "Old");
        assert!(pick(vec![], None).is_none());
    }
}
