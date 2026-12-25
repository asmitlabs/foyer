//! Subtitles from outside the video: files next to it in the same Drive folder ("sidecar" subtitles).

use crate::drive::Item;

pub const SUB_EXT: &[&str] = &["srt", "ass", "ssa", "vtt"];

fn split_ext(name: &str) -> (String, String) {
    match name.rfind('.') {
        Some(i) if i > 0 => (name[..i].to_lowercase(), name[i + 1..].to_lowercase()),
        _ => (name.to_lowercase(), String::new()),
    }
}

pub fn is_sub(name: &str) -> bool {
    SUB_EXT.contains(&split_ext(name).1.as_str())
}

/// Subtitle files in `folder` that belong to `video`: same name ("Film.srt"), or the same name with more after a dot
/// ("Film.en.srt", "Film.en.forced.srt"). When the folder holds only one video, every subtitle file in it belongs to it
/// (films often come with "English.srt").
pub fn sidecars<'a>(video: &Item, folder: &'a [Item]) -> Vec<&'a Item> {
    let (stem, _) = split_ext(&video.name);
    let one_video = folder.iter().filter(|i| i.is_video()).count() <= 1;
    let mut v: Vec<&Item> = folder
        .iter()
        .filter(|i| !i.is_dir() && is_sub(&i.name))
        .filter(|i| {
            let (s, _) = split_ext(&i.name);
            one_video || s == stem || s.starts_with(&format!("{}.", stem))
        })
        .collect();
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v
}

/// The mpv per-file option that adds these subtitle files (empty when there are none). The value is length-quoted so
/// commas and other characters in links cannot break the option list.
pub fn load_option(urls: &[String]) -> String {
    if urls.is_empty() {
        return String::new();
    }
    let sep = if cfg!(windows) { ";" } else { ":" };
    let v = urls.join(sep);
    format!("sub-files=%{}%{}", v.len(), v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> Item {
        Item { id: name.to_string(), name: name.to_string(), mime: String::new(), size: 1, ..Default::default() }
    }

    #[test]
    fn matches_names() {
        let folder: Vec<Item> = ["Show S01E01.mkv", "Show S01E01.srt", "Show S01E01.en.srt", "show s01e01.EN.forced.ass", "Show S01E02.mkv", "Show S01E02.srt", "Show S01E010.srt", "notes.txt"]
            .iter()
            .map(|n| item(n))
            .collect();
        let got: Vec<&str> = sidecars(&folder[0], &folder).iter().map(|i| i.name.as_str()).collect();
        assert_eq!(got, vec!["show s01e01.EN.forced.ass", "Show S01E01.en.srt", "Show S01E01.srt"]);
        let got: Vec<&str> = sidecars(&folder[4], &folder).iter().map(|i| i.name.as_str()).collect();
        assert_eq!(got, vec!["Show S01E02.srt"]);
    }

    #[test]
    fn single_film_takes_every_subtitle() {
        let folder: Vec<Item> = ["Dune.2021.mkv", "English.srt", "Hindi.srt", "cover.jpg"].iter().map(|n| item(n)).collect();
        assert_eq!(sidecars(&folder[0], &folder).len(), 2);
    }

    #[test]
    fn option_is_length_quoted() {
        assert_eq!(load_option(&[]), "");
        let o = load_option(&["http://x/a,b".to_string()]);
        assert_eq!(o, "sub-files=%12%http://x/a,b");
        assert!(is_sub("a.VTT"));
        assert!(!is_sub("srt"));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Finding subtitles online: OpenSubtitles first, SubDL as the fallback

use crate::auth::GoogleAuth;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HASH_CHUNK: u64 = 65536;
/// Largest subtitle file Foyer accepts (also caps zip entries).
const MAX_SUB: usize = 4 << 20;

fn key(name: &str, built: Option<&'static str>) -> String {
    std::env::var(name).ok().or_else(|| built.map(String::from)).filter(|k| !k.trim().is_empty()).unwrap_or_default()
}

pub fn opensubtitles_key() -> String {
    key("FOYER_OPENSUBTITLES_KEY", option_env!("FOYER_OPENSUBTITLES_KEY"))
}

pub fn subdl_key() -> String {
    key("FOYER_SUBDL_KEY", option_env!("FOYER_SUBDL_KEY"))
}

/// Whether "Find subtitles" can be offered at all (a provider's key was built in).
pub fn can_find() -> bool {
    !opensubtitles_key().is_empty() || !subdl_key().is_empty()
}

fn user_agent() -> String {
    format!("Foyer v{}", env!("CARGO_PKG_VERSION"))
}

/// OpenSubtitles' "moviehash": the file size plus the 64-bit little-endian sums of the first and last 64 KB, as 16
/// lowercase hex digits.
pub fn moviehash(size: u64, head: &[u8], tail: &[u8]) -> String {
    let mut h = size;
    for block in [head, tail] {
        for w in block.chunks_exact(8) {
            h = h.wrapping_add(u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]));
        }
    }
    format!("{:016x}", h)
}

/// (season, episode) from a name like "Show S01E02" or "Show 1x02".
pub fn episode_number(name: &str) -> Option<(u32, u32)> {
    let l = name.to_lowercase();
    let b = l.as_bytes();
    let num = |i: usize| -> (u32, usize) {
        let mut j = i;
        while j < b.len() && b[j].is_ascii_digit() && j - i < 4 {
            j += 1;
        }
        (l[i..j].parse().unwrap_or(0), j)
    };
    for i in 0..b.len() {
        let boundary = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if !boundary {
            continue;
        }
        if b[i] == b's' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
            let (s, j) = num(i + 1);
            if j < b.len() && b[j] == b'e' && j + 1 < b.len() && b[j + 1].is_ascii_digit() {
                let (e, _) = num(j + 1);
                return Some((s, e));
            }
        }
        if b[i].is_ascii_digit() {
            let (s, j) = num(i);
            if j - i <= 2 && j < b.len() && b[j] == b'x' && j + 1 < b.len() && b[j + 1].is_ascii_digit() {
                let (e, k) = num(j + 1);
                if k - (j + 1) >= 2 {
                    return Some((s, e));
                }
            }
        }
    }
    None
}

/// "eng" -> "en": the two-letter codes subtitle sites search by.
pub fn two_letter(code: &str) -> String {
    let c = code.trim().to_lowercase();
    let map = [
        ("eng", "en"), ("hin", "hi"), ("spa", "es"), ("fre", "fr"), ("fra", "fr"), ("ger", "de"), ("deu", "de"), ("ita", "it"), ("por", "pt"), ("rus", "ru"),
        ("jpn", "ja"), ("kor", "ko"), ("chi", "zh"), ("zho", "zh"), ("ara", "ar"), ("tam", "ta"), ("tel", "te"), ("mal", "ml"), ("kan", "kn"), ("ben", "bn"),
        ("mar", "mr"), ("tur", "tr"), ("dut", "nl"), ("nld", "nl"), ("pol", "pl"), ("swe", "sv"),
    ];
    if c.len() == 3 {
        if let Some((_, two)) = map.iter().find(|(three, _)| *three == c) {
            return two.to_string();
        }
    }
    c.split(['-', '_']).next().unwrap_or("").to_string()
}

/// Up to three languages to search in: the show's remembered one first, then Windows' language, then English.
pub fn search_languages(remembered: &str, system: &str) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for c in [remembered, system, "en"] {
        let t = two_letter(c);
        if t.len() == 2 && t.bytes().all(|b| b.is_ascii_alphabetic()) && !v.contains(&t) {
            v.push(t);
        }
    }
    v.truncate(3);
    v
}

/// Windows' display language, like "en" (empty when unknown).
pub fn system_language() -> String {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultLocaleName(buf: *mut u16, len: i32) -> i32;
        }
        let mut buf = [0u16; 85];
        let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        if n > 1 {
            return two_letter(&String::from_utf16_lossy(&buf[..(n - 1) as usize]));
        }
        String::new()
    }
    #[cfg(not(windows))]
    {
        two_letter(&std::env::var("LANG").unwrap_or_default())
    }
}

/// Subtitle files inside a zip (stored or deflated entries), by name. Anything too big or broken is skipped.
pub fn unzip_subs(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    use std::io::Read;
    let u16_at = |i: usize| zip.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let u32_at = |i: usize| zip.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let Some(eocd) = (0..zip.len().saturating_sub(21)).rev().find(|&i| u32_at(i) == Some(0x0605_4b50)) else { return vec![] };
    let (Some(count), Some(mut p)) = (u16_at(eocd + 10), u32_at(eocd + 16)) else { return vec![] };
    let mut out = vec![];
    for _ in 0..count.min(500) {
        if u32_at(p) != Some(0x0201_4b50) {
            break;
        }
        let (Some(method), Some(csize), Some(usize_), Some(nlen), Some(elen), Some(clen), Some(local)) =
            (u16_at(p + 10), u32_at(p + 20), u32_at(p + 24), u16_at(p + 28), u16_at(p + 30), u16_at(p + 32), u32_at(p + 42))
        else {
            break;
        };
        let name = zip.get(p + 46..p + 46 + nlen).map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
        p += 46 + nlen + elen + clen;
        if !is_sub(&name) || name.starts_with("__MACOSX") || usize_ > MAX_SUB || u32_at(local) != Some(0x0403_4b50) {
            continue;
        }
        let (Some(ln), Some(le)) = (u16_at(local + 26), u16_at(local + 28)) else { continue };
        let start = local + 30 + ln + le;
        let Some(data) = zip.get(start..start + csize) else { continue };
        let bytes = match method {
            0 => data.to_vec(),
            8 => {
                let mut v = vec![];
                if flate2::read::DeflateDecoder::new(data).take(MAX_SUB as u64 + 1).read_to_end(&mut v).is_err() || v.len() > MAX_SUB {
                    continue;
                }
                v
            }
            _ => continue,
        };
        out.push((name, bytes));
    }
    out
}

/// From a zip's subtitle files, this episode's when the names say, otherwise the first.
pub fn pick_entry(names: &[String], ep: Option<(u32, u32)>) -> Option<usize> {
    if let Some(e) = ep {
        if let Some(i) = names.iter().position(|n| episode_number(n.rsplit('/').next().unwrap_or(n)) == Some(e)) {
            return Some(i);
        }
    }
    if names.is_empty() {
        None
    } else {
        Some(0)
    }
}

/// What to search for.
#[derive(Clone, Debug, Default)]
pub struct Query {
    pub title: String,
    pub year: Option<u32>,
    pub episode: Option<(u32, u32)>,
    pub hash: Option<String>,
    pub languages: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub provider: &'static str,
    /// OpenSubtitles file id, or SubDL's download path.
    pub id: String,
    pub lang: String,
    pub release: String,
    /// OpenSubtitles matched the file's hash: made for this exact file, so in sync.
    pub exact: bool,
    pub hi: bool,
}

impl Found {
    pub fn label(&self) -> String {
        let lang = crate::player::lang_name(&self.lang);
        let mut extra = vec![self.provider.to_string()];
        if self.exact {
            extra.push("matches this file".into());
        }
        if self.hi {
            extra.push("SDH".into());
        }
        let rel: String = self.release.chars().take(60).collect();
        format!("{} - {} ({})", if lang.is_empty() { "?".into() } else { lang }, rel, extra.join(", "))
    }
}

pub enum FindErr {
    /// The provider's daily download limit is used up.
    Limit(String),
    Other(String),
}

fn http_err(provider: &str, e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(c, _) => format!("{} returned {}", provider, c),
        _ => format!("Could not reach {}", provider),
    }
}

fn read_small(r: ureq::Response) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut v = vec![];
    r.into_reader().take(MAX_SUB as u64 * 4 + 1).read_to_end(&mut v).map_err(|e| e.to_string())?;
    if v.len() > MAX_SUB * 4 {
        return Err("the subtitle download is too big".into());
    }
    Ok(v)
}

/// The user's OpenSubtitles sign-in: only the session token is kept (in Windows Credential Manager), never the password.
pub struct OsAccount {
    pub base: String,
}

fn os_base(acct: &Option<OsAccount>) -> String {
    match acct {
        Some(a) if a.base.ends_with("opensubtitles.com") && a.base.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') => format!("https://{}/api/v1", a.base),
        _ => "https://api.opensubtitles.com/api/v1".into(),
    }
}

fn os_req(method: &str, url: &str) -> ureq::Request {
    let mut r = ureq::request(method, url).timeout(Duration::from_secs(25)).set("Api-Key", &opensubtitles_key()).set("User-Agent", &user_agent()).set("Accept", "application/json");
    if let Some(t) = crate::auth::secret_get("opensubtitles") {
        r = r.set("Authorization", &format!("Bearer {}", t));
    }
    r
}

/// Signs in to the user's own OpenSubtitles account. Returns the API host to use from now on.
pub fn os_sign_in(user: &str, password: &str) -> Result<String, String> {
    let body = serde_json::json!({ "username": user, "password": password });
    let r = ureq::post("https://api.opensubtitles.com/api/v1/login")
        .timeout(Duration::from_secs(25))
        .set("Api-Key", &opensubtitles_key())
        .set("User-Agent", &user_agent())
        .set("Accept", "application/json")
        .send_json(body);
    match r {
        Ok(resp) => {
            let j: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
            let token = j["token"].as_str().unwrap_or_default();
            if token.is_empty() {
                return Err("OpenSubtitles sign-in failed".into());
            }
            crate::auth::secret_set("opensubtitles", token);
            let base = j["base_url"].as_str().unwrap_or_default();
            let host = base.split("://").last().unwrap_or("").split('/').next().unwrap_or("").to_string();
            Ok(if host.ends_with("opensubtitles.com") { host } else { String::new() })
        }
        Err(ureq::Error::Status(401, _)) => Err("Wrong OpenSubtitles username or password".into()),
        Err(e) => Err(http_err("OpenSubtitles", e)),
    }
}

pub fn os_sign_out() {
    crate::auth::secret_del("opensubtitles");
}

fn os_search(q: &Query, acct: &Option<OsAccount>) -> Result<Vec<Found>, String> {
    let run = |params: Vec<(String, String)>| -> Result<Vec<Found>, String> {
        let mut params = params;
        if !q.languages.is_empty() {
            let mut l = q.languages.clone();
            l.sort();
            params.push(("languages".into(), l.join(",")));
        }
        // OpenSubtitles wants the parameters sorted and lower case (it caches by URL and redirects otherwise).
        params.sort();
        let mut r = os_req("GET", &format!("{}/subtitles", os_base(acct)));
        for (k, v) in &params {
            r = r.query(k, &v.to_lowercase());
        }
        let j: serde_json::Value = r.call().map_err(|e| http_err("OpenSubtitles", e))?.into_json().map_err(|e| e.to_string())?;
        let mut v: Vec<(Found, i64)> = j["data"]
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or_default()
            .iter()
            .filter_map(|d| {
                let a = &d["attributes"];
                let f = &a["files"][0];
                let id = f["file_id"].as_i64()?;
                let release = a["release"].as_str().filter(|s| !s.is_empty()).or(f["file_name"].as_str()).unwrap_or("").to_string();
                Some((
                    Found { provider: "OpenSubtitles", id: id.to_string(), lang: a["language"].as_str().unwrap_or("").to_string(), release, exact: a["moviehash_match"].as_bool().unwrap_or(false), hi: a["hearing_impaired"].as_bool().unwrap_or(false) },
                    a["download_count"].as_i64().unwrap_or(0),
                ))
            })
            .collect();
        v.sort_by(|a, b| b.0.exact.cmp(&a.0.exact).then(b.1.cmp(&a.1)));
        Ok(v.into_iter().map(|x| x.0).take(30).collect())
    };
    if let Some(h) = &q.hash {
        let r = run(vec![("moviehash".into(), h.clone())])?;
        if !r.is_empty() {
            return Ok(r);
        }
    }
    let mut p = vec![("query".to_string(), q.title.clone())];
    match q.episode {
        Some((s, e)) => {
            p.push(("season_number".into(), s.to_string()));
            p.push(("episode_number".into(), e.to_string()));
        }
        None => {
            if let Some(y) = q.year {
                p.push(("year".into(), y.to_string()));
            }
        }
    }
    run(p)
}

fn os_download(f: &Found, acct: &Option<OsAccount>) -> Result<(String, Vec<u8>), FindErr> {
    let file_id: i64 = f.id.parse().map_err(|_| FindErr::Other("bad subtitle id".into()))?;
    let resp = os_req("POST", &format!("{}/download", os_base(acct))).send_json(serde_json::json!({ "file_id": file_id }));
    let j: serde_json::Value = match resp {
        Ok(r) => r.into_json().map_err(|e| FindErr::Other(e.to_string()))?,
        Err(ureq::Error::Status(code, r)) => {
            let j: serde_json::Value = r.into_json().unwrap_or_default();
            if code == 406 || code == 429 {
                let reset = j["reset_time"].as_str().unwrap_or_default();
                return Err(FindErr::Limit(if reset.is_empty() { "OpenSubtitles' daily download limit is used up".into() } else { format!("OpenSubtitles' daily download limit is used up (resets in {})", reset) }));
            }
            if code == 401 && crate::auth::secret_get("opensubtitles").is_some() {
                os_sign_out();
                return Err(FindErr::Other("Your OpenSubtitles sign-in expired. Sign in again under Subtitle account.".into()));
            }
            return Err(FindErr::Other(format!("OpenSubtitles returned {}", code)));
        }
        Err(e) => return Err(FindErr::Other(http_err("OpenSubtitles", e))),
    };
    if j["remaining"].as_i64().map(|r| r < 0).unwrap_or(false) {
        return Err(FindErr::Limit("OpenSubtitles' daily download limit is used up".into()));
    }
    let link = j["link"].as_str().unwrap_or_default();
    if !link.starts_with("https://") {
        return Err(FindErr::Other("OpenSubtitles sent no download link".into()));
    }
    let name = j["file_name"].as_str().filter(|n| !n.is_empty()).unwrap_or("subtitle.srt").to_string();
    let bytes = ureq::get(link).timeout(Duration::from_secs(30)).set("User-Agent", &user_agent()).call().map_err(|e| FindErr::Other(http_err("OpenSubtitles", e))).and_then(|r| read_small(r).map_err(FindErr::Other))?;
    Ok((name, bytes))
}

fn subdl_search(q: &Query) -> Result<Vec<Found>, FindErr> {
    let mut r = ureq::get("https://api.subdl.com/api/v1/subtitles")
        .timeout(Duration::from_secs(25))
        .set("User-Agent", &user_agent())
        .query("api_key", &subdl_key())
        .query("film_name", &q.title)
        .query("type", if q.episode.is_some() { "tv" } else { "movie" })
        .query("subs_per_page", "30")
        .query("client", "custom_integration");
    match q.episode {
        Some((s, e)) => r = r.query("season_number", &s.to_string()).query("episode_number", &e.to_string()),
        None => {
            if let Some(y) = q.year {
                r = r.query("year", &y.to_string());
            }
        }
    }
    if !q.languages.is_empty() {
        r = r.query("languages", &q.languages.iter().map(|l| l.to_uppercase()).collect::<Vec<_>>().join(","));
    }
    let j: serde_json::Value = match r.call() {
        Ok(x) => x.into_json().map_err(|e| FindErr::Other(e.to_string()))?,
        Err(ureq::Error::Status(429, _)) => return Err(FindErr::Limit("SubDL's daily limit is used up".into())),
        Err(e) => return Err(FindErr::Other(http_err("SubDL", e))),
    };
    if !j["status"].as_bool().unwrap_or(false) {
        return Ok(vec![]);
    }
    Ok(j["subtitles"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|s| {
            let url = s["url"].as_str()?;
            // Only SubDL's own download paths, never a link to somewhere else.
            if !url.starts_with("/subtitle/") || url.contains("..") {
                return None;
            }
            let lang = s["language"].as_str().filter(|l| !l.is_empty()).or(s["lang"].as_str()).unwrap_or("").to_string();
            let release = s["release_name"].as_str().filter(|l| !l.is_empty()).or(s["name"].as_str()).unwrap_or("").to_string();
            Some(Found { provider: "SubDL", id: url.to_string(), lang, release, exact: false, hi: s["hi"].as_bool().unwrap_or(false) })
        })
        .collect())
}

fn subdl_download(f: &Found, q: &Query) -> Result<(String, Vec<u8>), FindErr> {
    let zip = match ureq::get(&format!("https://dl.subdl.com{}", f.id)).timeout(Duration::from_secs(30)).set("User-Agent", &user_agent()).call() {
        Ok(r) => read_small(r).map_err(FindErr::Other)?,
        Err(ureq::Error::Status(429, _)) => return Err(FindErr::Limit("SubDL's daily download limit is used up".into())),
        Err(e) => return Err(FindErr::Other(http_err("SubDL", e))),
    };
    let entries = unzip_subs(&zip);
    let names: Vec<String> = entries.iter().map(|e| e.0.clone()).collect();
    let i = pick_entry(&names, q.episode).ok_or_else(|| FindErr::Other("The SubDL zip had no subtitle file in it".into()))?;
    let (name, bytes) = entries.into_iter().nth(i).unwrap_or_default();
    Ok((name.rsplit('/').next().unwrap_or("subtitle.srt").to_string(), bytes))
}

/// Results from the first provider that has any (skipping `skip`), and a note on any that failed on the way.
pub fn search(q: &Query, skip: &[&str], acct: &Option<OsAccount>) -> (Vec<Found>, String) {
    let mut notes: Vec<String> = vec![];
    if !opensubtitles_key().is_empty() && !skip.contains(&"OpenSubtitles") {
        match os_search(q, acct) {
            Ok(r) if !r.is_empty() => return (r, notes.join(" ")),
            Ok(_) => notes.push("OpenSubtitles found nothing.".into()),
            Err(e) => notes.push(format!("{}.", e)),
        }
    }
    if !subdl_key().is_empty() && !skip.contains(&"SubDL") {
        match subdl_search(q) {
            Ok(r) if !r.is_empty() => return (r, notes.join(" ")),
            Ok(_) => notes.push("SubDL found nothing.".into()),
            Err(FindErr::Limit(m)) | Err(FindErr::Other(m)) => notes.push(format!("{}.", m)),
        }
    }
    (vec![], notes.join(" "))
}

pub fn download(f: &Found, q: &Query, acct: &Option<OsAccount>) -> Result<(String, Vec<u8>), FindErr> {
    match f.provider {
        "OpenSubtitles" => os_download(f, acct),
        _ => subdl_download(f, q),
    }
}

/// The OpenSubtitles hash of a Drive file, from two 64 KB range requests (never the whole video).
pub fn hash_drive(google: &GoogleAuth, id: &str, size: i64) -> Option<String> {
    use std::io::Read;
    let size = u64::try_from(size).ok()?;
    if size < HASH_CHUNK * 2 {
        return None;
    }
    let token = google.access_token().ok()?;
    let url = format!("https://www.googleapis.com/drive/v3/files/{}?alt=media&supportsAllDrives=true", id);
    let get = |from: u64| -> Option<Vec<u8>> {
        let r = ureq::get(&url)
            .timeout(Duration::from_secs(30))
            .set("Authorization", &format!("Bearer {}", token))
            .set("User-Agent", crate::auth::UA)
            .set("Range", &format!("bytes={}-{}", from, from + HASH_CHUNK - 1))
            .call()
            .ok()?;
        if r.status() != 206 {
            return None;
        }
        let mut v = vec![];
        r.into_reader().take(HASH_CHUNK).read_to_end(&mut v).ok()?;
        if v.len() as u64 == HASH_CHUNK {
            Some(v)
        } else {
            None
        }
    };
    Some(moviehash(size, &get(0)?, &get(size - HASH_CHUNK)?))
}

/// The OpenSubtitles hash of a file on this PC.
pub fn hash_file(path: &str) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    if size < HASH_CHUNK * 2 {
        return None;
    }
    let (mut head, mut tail) = (vec![0u8; HASH_CHUNK as usize], vec![0u8; HASH_CHUNK as usize]);
    f.read_exact(&mut head).ok()?;
    f.seek(SeekFrom::Start(size - HASH_CHUNK)).ok()?;
    f.read_exact(&mut tail).ok()?;
    Some(moviehash(size, &head, &tail))
}

/// Where picked subtitles are kept: %APPDATA%\foyer\subs\<video id>\. They load with the video from then on.
pub fn cache_dir(video_id: &str) -> std::path::PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    let id: String = video_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    std::path::Path::new(&base).join("foyer").join("subs").join(id)
}

/// Subtitle files saved earlier for this video.
pub fn cached(video_id: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(cache_dir(video_id))
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_file() && is_sub(&p.to_string_lossy())).map(|p| p.to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// The video being searched for.
#[derive(Clone, Debug, Default)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub size: i64,
    /// The downloaded file, when there is one (hashed locally).
    pub local: Option<String>,
    /// Folder name to fall back on for the title ("S01E02.mkv" in a "Dark" folder).
    pub folder: String,
    /// The show's remembered subtitle language.
    pub remembered: String,
}

/// A subtitle downloaded and saved, ready for mpv's sub-add.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub video_id: String,
    pub path: String,
    pub title: String,
    pub lang: String,
}

/// What the Find subtitles panel shows.
#[derive(Clone, Debug, Default)]
pub struct FindState {
    pub open: bool,
    pub busy: bool,
    pub results: Vec<Found>,
    pub note: String,
    pub video_id: String,
}

#[derive(Default)]
struct Inner {
    view: FindState,
    query: Option<Query>,
    target: Target,
    loaded: Option<Loaded>,
    gen: u64,
}

/// Runs searches and downloads on background threads; the players read its state every frame.
#[derive(Clone, Default)]
pub struct Finder {
    inner: Arc<Mutex<Inner>>,
}

fn account(_user: &str, base: &str) -> Option<OsAccount> {
    if crate::auth::secret_get("opensubtitles").is_some() {
        Some(OsAccount { base: base.to_string() })
    } else {
        None
    }
}

impl Finder {
    pub fn view(&self) -> FindState {
        self.inner.lock().map(|i| i.view.clone()).unwrap_or_default()
    }

    pub fn close(&self) {
        if let Ok(mut i) = self.inner.lock() {
            i.view.open = false;
            i.gen += 1;
        }
    }

    pub fn take_loaded(&self) -> Option<Loaded> {
        self.inner.lock().ok().and_then(|mut i| i.loaded.take())
    }

    /// Opens the panel and searches for `t` (OpenSubtitles first, SubDL as the fallback).
    pub fn search(&self, t: Target, google: Arc<GoogleAuth>, os_user: String, os_base: String) {
        self.search_with(t, google, os_user, os_base, vec![], String::new());
    }

    fn search_with(&self, t: Target, google: Arc<GoogleAuth>, os_user: String, os_base: String, skip: Vec<&'static str>, note: String) {
        let gen = {
            let Ok(mut i) = self.inner.lock() else { return };
            i.gen += 1;
            let reuse = if skip.is_empty() || i.target.id != t.id { None } else { i.query.clone() };
            i.view = FindState { open: true, busy: true, results: vec![], note: note.clone(), video_id: t.id.clone() };
            i.target = t.clone();
            i.query = reuse;
            i.gen
        };
        let me = self.clone();
        std::thread::spawn(move || {
            let q = match me.inner.lock().ok().and_then(|i| i.query.clone()) {
                Some(q) => q,
                None => {
                    let g = crate::meta::guess(&t.name, true);
                    let fallback = crate::meta::guess(&t.folder, false);
                    let title = if !g.title.is_empty() && episode_number(&g.title).is_none() { g.title } else if !fallback.title.is_empty() { fallback.title } else { t.name.clone() };
                    let hash = match &t.local {
                        Some(f) => hash_file(f),
                        None => hash_drive(&google, &t.id, t.size),
                    };
                    let rem = if t.remembered == "no" { "" } else { t.remembered.as_str() };
                    Query { title, year: g.year.or(fallback.year), episode: episode_number(&t.name), hash, languages: search_languages(rem, &system_language()) }
                }
            };
            let (results, why) = search(&q, &skip, &account(&os_user, &os_base));
            if let Ok(mut i) = me.inner.lock() {
                if i.gen != gen {
                    return;
                }
                i.query = Some(q);
                i.view.busy = false;
                i.view.note = [note.as_str(), why.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ");
                if results.is_empty() && i.view.note.is_empty() {
                    i.view.note = "Nothing found.".into();
                }
                i.view.results = results;
            }
        });
    }

    /// Downloads result `n`, saves it next to the other subtitles of the video and hands it over as `loaded`.
    pub fn pick(&self, n: usize, google: Arc<GoogleAuth>, os_user: String, os_base: String) {
        let (found, q, t, gen) = {
            let Ok(mut i) = self.inner.lock() else { return };
            let (Some(f), Some(q)) = (i.view.results.get(n).cloned(), i.query.clone()) else { return };
            i.view.busy = true;
            (f, q, i.target.clone(), i.gen)
        };
        let me = self.clone();
        std::thread::spawn(move || {
            let r = download(&found, &q, &account(&os_user, &os_base));
            let mut fallback = None;
            if let Ok(mut i) = me.inner.lock() {
                if i.gen != gen {
                    return;
                }
                match r {
                    Ok((name, bytes)) => {
                        let ext = std::path::Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).filter(|e| SUB_EXT.contains(&e.as_str())).unwrap_or_else(|| "srt".into());
                        let lang = two_letter(&found.lang);
                        let tag: String = found.id.chars().filter(|c| c.is_ascii_alphanumeric()).take(24).collect();
                        let dir = cache_dir(&t.id);
                        let path = dir.join(format!("{}.{}.{}.{}", if lang.is_empty() { "und" } else { &lang }, found.provider.to_lowercase(), tag, ext));
                        match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, &bytes)) {
                            Ok(()) => {
                                let name = crate::player::lang_name(&lang);
                                i.loaded = Some(Loaded { video_id: t.id.clone(), path: path.to_string_lossy().into_owned(), title: format!("{} ({})", if name.is_empty() { "Subtitles".into() } else { name }, found.provider), lang });
                                i.view.open = false;
                                i.view.busy = false;
                            }
                            Err(e) => {
                                i.view.busy = false;
                                i.view.note = format!("Could not save the subtitle ({}).", e);
                            }
                        }
                    }
                    Err(FindErr::Limit(m)) if found.provider == "OpenSubtitles" && !subdl_key().is_empty() => fallback = Some(format!("{}. Showing SubDL instead.", m)),
                    Err(FindErr::Limit(m)) | Err(FindErr::Other(m)) => {
                        i.view.busy = false;
                        i.view.note = m;
                    }
                }
            }
            if let Some(note) = fallback {
                me.search_with(t, google, os_user, os_base, vec!["OpenSubtitles"], note);
            }
        });
    }
}

#[cfg(test)]
mod online_tests {
    use super::*;

    #[test]
    fn hash_matches_the_reference_algorithm() {
        let head = vec![1u8; 65536];
        let tail = vec![2u8; 65536];
        // 8192 words of 0x0101010101010101 and 8192 of 0x0202020202020202, plus the size, wrapping.
        let want = (131072u64).wrapping_add(0x0101010101010101u64.wrapping_mul(8192)).wrapping_add(0x0202020202020202u64.wrapping_mul(8192));
        assert_eq!(moviehash(131072, &head, &tail), format!("{:016x}", want));
        assert_eq!(moviehash(0, &[], &[]), "0000000000000000");
    }

    #[test]
    fn episodes() {
        assert_eq!(episode_number("Show S01E02 1080p.mkv"), Some((1, 2)));
        assert_eq!(episode_number("show.s10e110.mkv"), Some((10, 110)));
        assert_eq!(episode_number("Show 2x05.mkv"), Some((2, 5)));
        assert_eq!(episode_number("1920x1080 sample.mkv"), None);
        assert_eq!(episode_number("Dune 2021.mkv"), None);
        assert_eq!(episode_number("Mass2s01e01"), None);
    }

    #[test]
    fn languages() {
        assert_eq!(search_languages("jpn", "en-US"), vec!["ja", "en"]);
        assert_eq!(search_languages("", "hi-IN"), vec!["hi", "en"]);
        assert_eq!(search_languages("x", ""), vec!["en"]);
        assert_eq!(two_letter("eng"), "en");
        assert_eq!(two_letter("pt_BR"), "pt");
    }

    #[test]
    fn zips() {
        let z = include_bytes!("testdata/subs.zip");
        let e = unzip_subs(z);
        let names: Vec<String> = e.iter().map(|x| x.0.clone()).collect();
        assert_eq!(names, vec!["Show.S01E01.srt", "Show.S01E02.srt"]);
        assert!(String::from_utf8_lossy(&e[0].1).contains("Hello"));
        assert_eq!(e[1].1, b"two");
        assert_eq!(pick_entry(&names, Some((1, 2))), Some(1));
        assert_eq!(pick_entry(&names, Some((3, 9))), Some(0));
        assert_eq!(pick_entry(&[], None), None);
        assert!(unzip_subs(b"not a zip").is_empty());
        assert!(unzip_subs(&z[..100]).is_empty());
    }
}
