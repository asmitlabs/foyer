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
