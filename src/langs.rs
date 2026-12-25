//! Remembers the audio and subtitle language picked for each show (or film folder), so the next episode starts with
//! the same choice. Stored in the config under the show's folder id.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ShowLang {
    /// Audio language code as mpv reports it (e.g. "jpn"), empty when not chosen.
    #[serde(default)]
    pub audio: String,
    /// Subtitle language code, "no" for subtitles off, empty when not chosen.
    #[serde(default)]
    pub sub: String,
}

/// The folder a choice belongs to: the nearest folder above the video that is not a season or extras folder, so
/// "Show / Season 2" shares the choice made in "Show / Season 1".
pub fn show_key(path: &[(String, String)]) -> Option<String> {
    path.iter().rev().find(|(_, name)| !crate::meta::is_generic(name)).or(path.last()).map(|(id, _)| id.clone())
}

fn clean(code: &str) -> String {
    code.trim().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(16).collect()
}

/// mpv per-file options for `loadfile` that apply the choice, e.g. "alang=jpn,slang=eng". Empty when nothing is set.
pub fn load_options(l: &ShowLang) -> String {
    let mut v = vec![];
    let a = clean(&l.audio);
    if !a.is_empty() {
        v.push(format!("alang={}", a));
    }
    let s = clean(&l.sub);
    if s == "no" {
        v.push("sid=no".to_string());
    } else if !s.is_empty() {
        v.push(format!("slang={}", s));
    }
    v.join(",")
}

/// Updates a stored choice with what was just picked: `audio` / `sub` are None when that kind was not touched; an
/// empty language (an untagged track) leaves the old choice alone.
pub fn merge(old: &ShowLang, audio: Option<&str>, sub: Option<&str>) -> ShowLang {
    let pick = |old: &str, new: Option<&str>| match new.map(clean) {
        Some(n) if !n.is_empty() => n,
        _ => old.to_string(),
    };
    ShowLang { audio: pick(&old.audio, audio), sub: pick(&old.sub, sub) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(names: &[&str]) -> Vec<(String, String)> {
        names.iter().enumerate().map(|(i, n)| (format!("id{}", i), n.to_string())).collect()
    }

    #[test]
    fn key_skips_season_folders() {
        assert_eq!(show_key(&p(&["TV", "Dark", "Season 2"])).as_deref(), Some("id1"));
        assert_eq!(show_key(&p(&["TV", "Dark", "S02"])).as_deref(), Some("id1"));
        assert_eq!(show_key(&p(&["Films", "Dune (2021)"])).as_deref(), Some("id1"));
        assert_eq!(show_key(&p(&["Season 1"])).as_deref(), Some("id0"));
        assert_eq!(show_key(&[]), None);
    }

    #[test]
    fn options() {
        assert_eq!(load_options(&ShowLang::default()), "");
        assert_eq!(load_options(&ShowLang { audio: "jpn".into(), sub: "eng".into() }), "alang=jpn,slang=eng");
        assert_eq!(load_options(&ShowLang { audio: "".into(), sub: "no".into() }), "sid=no");
        assert_eq!(load_options(&ShowLang { audio: "en,g=x".into(), sub: "".into() }), "alang=engx");
    }

    #[test]
    fn merging() {
        let old = ShowLang { audio: "jpn".into(), sub: "eng".into() };
        assert_eq!(merge(&old, None, Some("no")), ShowLang { audio: "jpn".into(), sub: "no".into() });
        assert_eq!(merge(&old, Some(""), None), old);
        assert_eq!(merge(&old, Some("hin"), Some("hin")), ShowLang { audio: "hin".into(), sub: "hin".into() });
    }
}
