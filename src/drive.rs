//! Minimal Google Drive v3 client: folder listing only.

use crate::auth::UA;
use serde::Deserialize;
use std::time::Duration;

const API: &str = "https://www.googleapis.com/drive/v3/files";
pub const FOLDER: &str = "application/vnd.google-apps.folder";
const SHORTCUT: &str = "application/vnd.google-apps.shortcut";
const FIELDS: &str = "nextPageToken,files(id,name,mimeType,size,modifiedTime,owners(displayName,me),shortcutDetails(targetId,targetMimeType))";
const VIDEO_EXT: &[&str] = &["mkv", "mp4", "avi", "m4v", "mov", "ts", "webm", "wmv", "flv", "mpg", "mpeg", "m2ts"];

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct Owner {
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    me: bool,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct Shortcut {
    #[serde(default)]
    target_id: String,
    #[serde(default)]
    target_mime_type: String,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct Raw {
    id: String,
    name: String,
    #[serde(default)]
    mime_type: String,
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    modified_time: String,
    #[serde(default)]
    owners: Vec<Owner>,
    #[serde(default)]
    shortcut_details: Option<Shortcut>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(default)]
    files: Vec<Raw>,
    #[serde(default)]
    next_page_token: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: i64,
    pub modified: String,
    /// Display name of the owner when someone else shared this with you.
    pub shared_by: String,
    /// Only used on the home screen: which group the entry belongs to.
    pub section: String,
}

impl Item {
    pub fn is_dir(&self) -> bool {
        self.mime == FOLDER
    }

    pub fn is_video(&self) -> bool {
        !self.is_dir()
            && (self.mime.starts_with("video/")
                || self.name.rsplit('.').next().map(|e| VIDEO_EXT.contains(&e.to_lowercase().as_str())).unwrap_or(false))
    }
}

impl From<Raw> for Item {
    fn from(r: Raw) -> Self {
        let shared_by = r.owners.iter().find(|o| !o.me).map(|o| o.display_name.clone()).unwrap_or_default();
        let (id, mime) = match (r.mime_type.as_str(), r.shortcut_details) {
            (SHORTCUT, Some(s)) if !s.target_id.is_empty() => (s.target_id, s.target_mime_type),
            _ => (r.id, r.mime_type),
        };
        Item { id, name: r.name, mime, size: r.size.and_then(|s| s.parse().ok()).unwrap_or(-1), modified: r.modified_time, shared_by, section: String::new() }
    }
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

fn get_json<T: serde::de::DeserializeOwned>(req: ureq::Request) -> Result<T, String> {
    match req.call() {
        Ok(r) => r.into_json::<T>().map_err(|e| format!("Unexpected answer from Google Drive: {}", e)),
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            Err(format!("Google Drive said {}: {}", code, body.chars().take(200).collect::<String>()))
        }
        Err(e) => Err(e.to_string()),
    }
}

fn list(token: &str, q: &str) -> Result<Vec<Item>, String> {
    let mut out = Vec::new();
    let mut page: Option<String> = None;
    loop {
        let mut req = ureq::get(API)
            .set("User-Agent", UA)
            .set("Authorization", &format!("Bearer {}", token))
            .timeout(Duration::from_secs(40))
            .query("q", q)
            .query("fields", FIELDS)
            .query("pageSize", "1000")
            .query("orderBy", "folder,name")
            .query("supportsAllDrives", "true")
            .query("includeItemsFromAllDrives", "true");
        if let Some(p) = &page {
            req = req.query("pageToken", p);
        }
        let p: Page = get_json(req)?;
        out.extend(p.files.into_iter().map(Item::from));
        match p.next_page_token {
            Some(t) if !t.is_empty() => page = Some(t),
            _ => break,
        }
    }
    Ok(out)
}

pub fn children(token: &str, folder_id: &str) -> Result<Vec<Item>, String> {
    list(token, &format!("'{}' in parents and trashed = false", esc(folder_id)))
}

/// Folders in My Drive whose names look like a film or TV library.
pub fn suggestions(token: &str) -> Result<Vec<Item>, String> {
    let q = format!(
        "mimeType = '{}' and 'me' in owners and trashed = false and (name contains 'movie' or name contains 'film' or name contains 'tv' or name contains 'series' or name contains 'show' or name contains 'anime')",
        FOLDER
    );
    list(token, &q)
}

pub fn shared_folders(token: &str) -> Result<Vec<Item>, String> {
    list(token, &format!("sharedWithMe = true and mimeType = '{}' and trashed = false", FOLDER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_listing_and_resolves_shortcuts() {
        let j = r#"{"files":[
            {"id":"1","name":"A.mkv","mimeType":"video/x-matroska","size":"123","owners":[{"displayName":"Sam","me":false}]},
            {"id":"2","name":"Link","mimeType":"application/vnd.google-apps.shortcut","shortcutDetails":{"targetId":"9","targetMimeType":"application/vnd.google-apps.folder"}},
            {"id":"3","name":"notes.txt","mimeType":"text/plain"}
        ]}"#;
        let p: Page = serde_json::from_str(j).unwrap();
        let items: Vec<Item> = p.files.into_iter().map(Item::from).collect();
        assert!(items[0].is_video());
        assert_eq!(items[0].size, 123);
        assert_eq!(items[0].shared_by, "Sam");
        assert!(items[1].is_dir());
        assert_eq!(items[1].id, "9");
        assert!(!items[2].is_video());
        assert_eq!(items[2].size, -1);
    }

    #[test]
    fn video_is_detected_by_extension_when_the_type_is_generic() {
        let it = Item { name: "Film.MKV".into(), mime: "application/octet-stream".into(), ..Default::default() };
        assert!(it.is_video());
    }

    #[test]
    fn query_values_are_escaped() {
        assert_eq!(esc("it's"), "it\\'s");
    }
}

/// The home screen: chosen libraries, suggestions (when none chosen), folders shared with you, and My Drive.
pub fn home(token: &str, libraries: &[(String, String)]) -> Result<Vec<Item>, String> {
    let mut out = Vec::new();
    for (id, name) in libraries {
        out.push(Item { id: id.clone(), name: name.clone(), mime: FOLDER.into(), size: -1, section: "Your library".into(), ..Default::default() });
    }
    if libraries.is_empty() {
        for mut it in suggestions(token).unwrap_or_default() {
            it.section = "Suggested".into();
            out.push(it);
        }
    }
    for mut it in shared_folders(token)? {
        it.section = if it.shared_by.is_empty() { "Shared with you".into() } else { format!("Shared by {}", it.shared_by) };
        out.push(it);
    }
    out.push(Item { id: "root".into(), name: "Browse my whole Drive".into(), mime: FOLDER.into(), size: -1, section: "My Drive".into(), ..Default::default() });
    Ok(out)
}
