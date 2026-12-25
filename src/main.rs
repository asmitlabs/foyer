#![windows_subsystem = "windows"]

mod auth;
mod downloads;
mod drive;
mod hdr;
mod langs;
mod mediainfo;
mod meta;
mod mpvlib;
mod player;
mod progress;
mod proxy;
mod selftest;
mod subs;

use eframe::egui;
use egui::{Color32, RichText};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

const INK: Color32 = Color32::from_rgb(0x15, 0x17, 0x1d);
const PANEL: Color32 = Color32::from_rgb(0x1c, 0x1f, 0x27);
const RAISED: Color32 = Color32::from_rgb(0x26, 0x2a, 0x34);
const PAPER: Color32 = Color32::from_rgb(0xf4, 0xf1, 0xea);
const AMBER: Color32 = Color32::from_rgb(0xf2, 0xa9, 0x3b);
const MUTED: Color32 = Color32::from_rgb(0xa9, 0xac, 0xb5);
const DIM: Color32 = Color32::from_rgb(0x6b, 0x6f, 0x7a);
const WARN: Color32 = Color32::from_rgb(0xe8, 0x7a, 0x6a);

const CARD_W: f32 = 150.0;
const POSTER_H: f32 = 225.0;
const CARD_H: f32 = 275.0;

#[derive(Serialize, Deserialize, Clone)]
struct Config {
    #[serde(default)]
    libraries: Vec<(String, String)>,
    #[serde(default)]
    player: String,
    #[serde(default)]
    custom_player: String,
    #[serde(default)]
    email: String,
    #[serde(default = "yes")]
    posters: bool,
    #[serde(default = "full_volume")]
    volume: u32,
    /// Subtitle size in percent (100 = normal).
    #[serde(default = "full_volume")]
    sub_scale: u32,
    /// "auto", "always" or "off": when to use the HDR (mpv window) player. See docs/HDR.md.
    #[serde(default = "auto_hdr")]
    hdr_mode: String,
    /// Audio and subtitle language picked per show, keyed by the show's folder id.
    #[serde(default)]
    show_langs: HashMap<String, langs::ShowLang>,
    /// Where downloads are saved; empty means Videos\Foyer.
    #[serde(default)]
    download_dir: String,
    /// What happens to a download once it has been watched: "keep", "ask" or "delete".
    #[serde(default = "ask")]
    after_watch: String,
    /// OpenSubtitles account name and API host after signing in (the session token is in Credential Manager).
    #[serde(default)]
    os_user: String,
    #[serde(default)]
    os_base: String,
}

fn ask() -> String {
    "ask".to_string()
}

fn auto_hdr() -> String {
    "auto".to_string()
}

fn yes() -> bool {
    true
}

fn full_volume() -> u32 {
    100
}

/// Name of the player that runs inside the Foyer window. It is also the default when no player was chosen yet.
const BUILTIN: &str = "Foyer player (built in)";

impl Default for Config {
    fn default() -> Self {
        Self { libraries: vec![], player: String::new(), custom_player: String::new(), email: String::new(), posters: true, volume: 100, sub_scale: 100, hdr_mode: auto_hdr(), show_langs: HashMap::new(), download_dir: String::new(), after_watch: ask(), os_user: String::new(), os_base: String::new() }
    }
}

fn config_path() -> std::path::PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&base).join("foyer").join("config.json")
}

fn load_config() -> Config {
    std::fs::read_to_string(config_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_config(c: &Config) {
    let p = config_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(t) = serde_json::to_string_pretty(c) {
        let _ = std::fs::write(p, t);
    }
}

fn find_mpv() -> String {
    if let Ok(l) = std::env::var("LOCALAPPDATA") {
        let p = std::path::Path::new(&l).join("Programs").join("mpv").join("mpv.exe");
        if p.exists() {
            return p.to_string_lossy().into_owned();
        }
    }
    "mpv.exe".to_string()
}

/// Players Foyer can hand a stream to: mpv first, then whatever is installed in the usual folders.
fn detect_players() -> Vec<(String, String)> {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());
    let pf86 = std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| "C:\\Program Files (x86)".into());
    let candidates: Vec<(&str, String)> = vec![
        ("MPC-HC", format!("{}\\MPC-HC\\mpc-hc64.exe", pf)),
        ("MPC-HC", format!("{}\\K-Lite Codec Pack\\MPC-HC64\\mpc-hc64.exe", pf86)),
        ("MPC-HC", format!("{}\\MPC-HC\\mpc-hc.exe", pf86)),
        ("VLC", format!("{}\\VideoLAN\\VLC\\vlc.exe", pf)),
        ("VLC", format!("{}\\VideoLAN\\VLC\\vlc.exe", pf86)),
        ("PotPlayer", format!("{}\\DAUM\\PotPlayer\\PotPlayerMini64.exe", pf)),
    ];
    let mut out: Vec<(String, String)> = vec![("mpv".to_string(), find_mpv())];
    for (name, path) in candidates {
        if std::path::Path::new(&path).exists() && !out.iter().any(|(n, _)| n == name) {
            out.push((name.to_string(), path));
        }
    }
    out
}

fn human(sz: i64) -> String {
    if sz < 0 {
        return String::new();
    }
    let f = sz as f64;
    if f >= 1073741824.0 {
        format!("{:.2} GB", f / 1073741824.0)
    } else if f >= 1048576.0 {
        format!("{:.1} MB", f / 1048576.0)
    } else if f >= 1024.0 {
        format!("{:.0} KB", f / 1024.0)
    } else {
        format!("{} B", sz)
    }
}

fn short_date(s: &str) -> String {
    s.chars().take(16).collect::<String>().replace('T', " ")
}

enum Stage {
    Starting,
    SignedOut,
    Ready,
}

enum Msg {
    Boot(bool),
    SignedIn(Result<String, String>),
    List(String, Result<Vec<drive::Item>, String>),
    /// A folder's listing fetched to download its videos: (folder id, folder name, result).
    FolderToDownload(String, String, Result<Vec<drive::Item>, String>),
    /// OpenSubtitles sign-in finished: (user name, API host) or why not.
    OsSignedIn(Result<(String, String), String>),
}

/// Videos waiting for the user's OK before they are queued for download, with their Drive folder.
struct DlAsk {
    items: Vec<(drive::Item, Vec<(String, String)>)>,
    title: String,
}

/// Download actions from the right-click menu.
enum DlReq {
    One(drive::Item),
    Folder(String, String),
    Delete(String),
}

enum Nav {
    Up,
    Trunc(usize),
    Into(String, String),
    Refresh,
    SignOut,
    AddLibrary(String, String),
    RemoveLibrary(String),
}

type PlayWith = Option<(drive::Item, (String, String))>;

struct App {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    stage: Stage,
    google: Arc<auth::GoogleAuth>,
    cfg: Config,
    busy: bool,
    err: String,
    path: Vec<(String, String)>,
    cache: HashMap<String, Vec<drive::Item>>,
    loading: HashSet<String>,
    errors: HashMap<String, String>,
    filter: String,
    selected: Option<String>,
    note: String,
    logo: egui::TextureHandle,
    proxy: Option<proxy::Proxy>,
    egui_ctx: egui::Context,
    player: Option<player::Player>,
    player_item: Option<drive::Item>,
    /// The videos of the folder being played from, in episode order, and which one is playing.
    playlist: Vec<drive::Item>,
    playlist_pos: usize,
    /// Folder the playing video was started from.
    player_path: Vec<(String, String)>,
    progress: progress::Store,
    progress_saved: std::time::Instant,
    closing: Option<player::Player>,
    /// The HDR window player (mpv's own window) while one is open.
    hdr: Option<hdr::HdrPlayer>,
    /// Open this video in the HDR window as soon as the built-in player has finished closing (item, seconds).
    pending_hdr: Option<(drive::Item, f64)>,
    /// Open this video in the built-in player again (HDR player failed), at this many seconds.
    pending_sdr: Option<(drive::Item, f64)>,
    /// Foyer's window handle (HWND): the HDR player draws inside it.
    hwnd: Option<isize>,
    /// Whether the HDR player put Foyer's window in full screen.
    hdr_fullscreen: bool,
    hdr_focused: bool,
    downloads: downloads::Downloads,
    show_downloads: bool,
    dl_ask: Option<DlAsk>,
    /// Downloads watched to the end, waiting for the player to close before "after watching" applies.
    watched_dl: Vec<String>,
    /// Downloads to offer deleting ("Ask me").
    ask_delete: Vec<String>,
    signing_out: bool,
    dl_dir_edit: String,
    finder: subs::Finder,
    /// What the HDR player's search panel was last sent, so it is only sent when it changes.
    find_sent: String,
    os_dialog: bool,
    os_user_edit: String,
    os_pass_edit: String,
    os_busy: bool,
    os_msg: String,
    // posters
    has_tmdb: bool,
    req_tx: Sender<meta::Req>,
    out_rx: Receiver<meta::Out>,
    gen: Arc<AtomicU64>,
    asked: HashSet<String>,
    done: HashSet<String>,
    metas: HashMap<String, meta::Meta>,
    tex: HashMap<String, egui::TextureHandle>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        let rgba = include_bytes!("../assets/icon128.rgba");
        let img = egui::ColorImage::from_rgba_unmultiplied([128, 128], rgba);
        let logo = cc.egui_ctx.load_texture("foyer-logo", img, egui::TextureOptions::LINEAR);
        let (tx, rx) = channel();
        let google = Arc::new(auth::GoogleAuth::new());
        {
            let (tx, g, ctx) = (tx.clone(), google.clone(), cc.egui_ctx.clone());
            std::thread::spawn(move || {
                let ok = match auth::secret_get("google") {
                    Some(rt) => {
                        g.set_refresh(Some(rt));
                        match g.access_token() {
                            Ok(_) => true,
                            Err(e) => {
                                if e.contains("invalid_grant") {
                                    auth::secret_del("google");
                                    g.set_refresh(None);
                                    false
                                } else {
                                    // Offline or Google unreachable: stay signed in, so downloads still play.
                                    true
                                }
                            }
                        }
                    }
                    None => false,
                };
                let _ = tx.send(Msg::Boot(ok));
                ctx.request_repaint();
            });
        }
        // Unpack and load the player library in the background so the first Play is quick.
        std::thread::spawn(|| {
            let _ = mpvlib::api();
        });
        let (req_tx, req_rx) = channel();
        let (out_tx, out_rx) = channel();
        let gen = Arc::new(AtomicU64::new(0));
        let has_tmdb = meta::api_key().is_some();
        let hwnd = {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            cc.window_handle().ok().and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
                _ => None,
            })
        };
        meta::spawn_worker(req_rx, out_tx, gen.clone(), cc.egui_ctx.clone());
        let downloads = downloads::Downloads::start(google.clone(), cc.egui_ctx.clone());
        Self {
            tx,
            rx,
            stage: Stage::Starting,
            google,
            cfg: load_config(),
            busy: false,
            err: String::new(),
            path: vec![],
            cache: HashMap::new(),
            loading: HashSet::new(),
            errors: HashMap::new(),
            filter: String::new(),
            selected: None,
            note: String::new(),
            logo,
            proxy: None,
            egui_ctx: cc.egui_ctx.clone(),
            player: None,
            player_item: None,
            playlist: vec![],
            playlist_pos: 0,
            player_path: vec![],
            progress: progress::Store::load(),
            progress_saved: std::time::Instant::now(),
            closing: None,
            hdr: None,
            pending_hdr: None,
            pending_sdr: None,
            hwnd,
            hdr_fullscreen: false,
            hdr_focused: true,
            downloads,
            show_downloads: false,
            dl_ask: None,
            watched_dl: vec![],
            ask_delete: vec![],
            signing_out: false,
            dl_dir_edit: String::new(),
            finder: subs::Finder::default(),
            find_sent: String::new(),
            os_dialog: false,
            os_user_edit: String::new(),
            os_pass_edit: String::new(),
            os_busy: false,
            os_msg: String::new(),
            has_tmdb,
            req_tx,
            out_rx,
            gen,
            asked: HashSet::new(),
            done: HashSet::new(),
            metas: HashMap::new(),
            tex: HashMap::new(),
        }
    }

    fn cur_key(&self) -> String {
        self.path.last().map(|p| p.0.clone()).unwrap_or_else(|| "home".to_string())
    }

    fn left_folder(&mut self) {
        self.gen.fetch_add(1, Ordering::SeqCst);
        self.selected = None;
    }

    fn ensure(&mut self, ctx: &egui::Context, key: &str) {
        if self.cache.contains_key(key) || self.loading.contains(key) || self.errors.contains_key(key) {
            return;
        }
        self.loading.insert(key.to_string());
        let (tx, ctx, g, k) = (self.tx.clone(), ctx.clone(), self.google.clone(), key.to_string());
        let libs = self.cfg.libraries.clone();
        std::thread::spawn(move || {
            let res = g.access_token().and_then(|t| if k == "home" { drive::home(&t, &libs) } else { drive::children(&t, &k) });
            let _ = tx.send(Msg::List(k, res));
            ctx.request_repaint();
        });
    }

    fn start_sign_in(&mut self, ctx: &egui::Context) {
        self.busy = true;
        self.err.clear();
        let (tx, ctx, g, hint) = (self.tx.clone(), ctx.clone(), self.google.clone(), self.cfg.email.clone());
        std::thread::spawn(move || {
            let r = auth::sign_in(&hint).map(|(refresh, email)| {
                auth::secret_set("google", &refresh);
                g.set_refresh(Some(refresh));
                email
            });
            let _ = tx.send(Msg::SignedIn(r));
            ctx.request_repaint();
        });
    }

    fn sign_out(&mut self) {
        self.downloads.set_account("");
        self.show_downloads = false;
        auth::secret_del("google");
        self.google.set_refresh(None);
        self.cache.clear();
        self.errors.clear();
        self.loading.clear();
        self.path.clear();
        self.note.clear();
        self.left_folder();
        self.stage = Stage::SignedOut;
    }

    fn pump(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Boot(ok) => {
                    self.stage = if ok { Stage::Ready } else { Stage::SignedOut };
                    if ok {
                        self.downloads.set_account(&self.cfg.email);
                    }
                }
                Msg::OsSignedIn(r) => {
                    self.os_busy = false;
                    self.os_pass_edit.clear();
                    match r {
                        Ok((user, base)) => {
                            self.cfg.os_user = user;
                            self.cfg.os_base = base;
                            save_config(&self.cfg);
                            self.os_msg.clear();
                            self.os_dialog = false;
                        }
                        Err(e) => self.os_msg = e,
                    }
                }
                Msg::FolderToDownload(id, name, r) => match r {
                    Ok(v) => {
                        let mut path = self.path.clone();
                        path.push((id, name.clone()));
                        self.ask_download(v.into_iter().filter(|i| i.is_video()).collect(), path, &name);
                    }
                    Err(e) => self.note = e,
                },
                Msg::SignedIn(r) => {
                    self.busy = false;
                    match r {
                        Ok(email) => {
                            if !email.is_empty() {
                                self.cfg.email = email;
                                save_config(&self.cfg);
                            }
                            self.downloads.set_account(&self.cfg.email);
                            self.stage = Stage::Ready;
                        }
                        Err(e) => self.err = e,
                    }
                }
                Msg::List(k, r) => {
                    self.loading.remove(&k);
                    match r {
                        Ok(v) => {
                            self.cache.insert(k, v);
                        }
                        Err(e) => {
                            self.errors.insert(k, e);
                        }
                    }
                }
            }
        }
        while let Ok(o) = self.out_rx.try_recv() {
            match o {
                meta::Out::Skipped(k) => {
                    self.asked.remove(&k);
                }
                meta::Out::Done { key, meta, image } => {
                    self.asked.remove(&key);
                    self.done.insert(key.clone());
                    if let Some(m) = meta {
                        self.metas.insert(key.clone(), m);
                    }
                    if let Some(img) = image {
                        let t = ctx.load_texture(format!("poster-{}", key), img, egui::TextureOptions::LINEAR);
                        self.tex.insert(key, t);
                    }
                }
            }
        }
    }

    fn players(&self) -> Vec<(String, String)> {
        let mut p = vec![(BUILTIN.to_string(), String::new())];
        p.extend(detect_players());
        let c = self.cfg.custom_player.trim();
        if !c.is_empty() {
            p.push(("Custom".to_string(), c.to_string()));
        }
        p
    }

    /// Where a video plays from: the downloaded file when there is one, otherwise the streaming link.
    fn media_url(&self, item: &drive::Item) -> String {
        if let Some(f) = self.downloads.local_file(&item.id) {
            return f;
        }
        self.proxy.as_ref().map(|p| p.url(&item.id, &item.name)).unwrap_or_default()
    }

    fn play(&mut self, item: &drive::Item, which: Option<(String, String)>) {
        if self.player.is_some() || self.closing.is_some() || self.hdr.is_some() {
            self.note = "Please wait a moment, the player is closing.".into();
            return;
        }
        let list = self.players();
        let (pname, exe) = match which {
            Some(w) => w,
            None => list.iter().find(|p| p.0 == self.cfg.player).or(list.first()).cloned().unwrap_or((BUILTIN.into(), String::new())),
        };
        if self.proxy.is_none() {
            match proxy::start(self.google.clone()) {
                Ok(p) => self.proxy = Some(p),
                Err(e) => {
                    self.note = e;
                    return;
                }
            }
        }
        let url = self.media_url(item);
        if pname == BUILTIN {
            let mode = hdr::HdrMode::parse(&self.cfg.hdr_mode);
            let resume = self.progress.resume_point(&item.id);
            self.player_path = self.path.clone();
            if hdr::starts_in_hdr_window(mode) {
                self.build_playlist(item);
                if self.start_hdr(item, resume) {
                    return;
                }
            }
            // Auto mode: the built-in player looks at the video once it is open and hands HDR videos over.
            let probe = mode == hdr::HdrMode::Auto && hdr::display_hdr_enabled();
            match self.start_sdr(item, resume, probe, &url) {
                Ok(()) => {
                    self.build_playlist(item);
                    self.note.clear();
                    return;
                }
                Err(e) => {
                    self.note = format!("The built-in player is not available ({}). Using an external player instead.", e);
                    self.open_external(item, None);
                    return;
                }
            }
        }
        self.launch(&pname, &exe, &url, &item.name);
    }

    /// mpv per-file options for a video of the folder being played: the show's remembered languages, and subtitle
    /// files that sit next to the video on Drive.
    fn file_options(&self, item: &drive::Item) -> String {
        let l = langs::show_key(&self.player_path).and_then(|k| self.cfg.show_langs.get(&k).cloned()).unwrap_or_default();
        let mut opts = vec![langs::load_options(&l)];
        let folder = self.player_path.last().and_then(|p| self.cache.get(&p.0));
        let mut files: Vec<String> = vec![];
        if let (Some(folder), Some(px)) = (folder, self.proxy.as_ref()) {
            files.extend(subs::sidecars(item, folder).iter().map(|s| px.url(&s.id, &s.name)));
        }
        // Subtitles found online earlier for this video.
        files.extend(subs::cached(&item.id));
        opts.push(subs::load_option(&files));
        opts.retain(|o| !o.is_empty());
        opts.join(",")
    }

    /// Starts a subtitle search for `item` (OpenSubtitles first, SubDL as the fallback).
    fn find_subs(&mut self, item: &drive::Item) {
        let remembered = langs::show_key(&self.player_path).and_then(|k| self.cfg.show_langs.get(&k).map(|l| l.sub.clone())).unwrap_or_default();
        let t = subs::Target {
            id: item.id.clone(),
            name: item.name.clone(),
            size: item.size,
            local: self.downloads.local_file(&item.id),
            folder: self.player_path.last().map(|p| p.1.clone()).unwrap_or_default(),
            remembered,
        };
        self.finder.search(t, self.google.clone(), self.cfg.os_user.clone(), self.cfg.os_base.clone());
    }

    fn pick_sub(&mut self, n: usize) {
        self.finder.pick(n, self.google.clone(), self.cfg.os_user.clone(), self.cfg.os_base.clone());
    }

    /// The HDR player's current video.
    fn hdr_item(&self) -> Option<drive::Item> {
        let h = self.hdr.as_ref()?;
        self.playlist.get(h.index()).cloned().or_else(|| self.player_item.clone())
    }

    /// Remembers a language picked by hand for the show that is playing.
    fn remember_lang(&mut self, audio: Option<&str>, sub: Option<&str>) {
        let Some(k) = langs::show_key(&self.player_path) else { return };
        let old = self.cfg.show_langs.get(&k).cloned().unwrap_or_default();
        let new = langs::merge(&old, audio, sub);
        if new != old {
            self.cfg.show_langs.insert(k, new);
            save_config(&self.cfg);
        }
    }

    fn start_sdr(&mut self, item: &drive::Item, resume: f64, probe: bool, url: &str) -> Result<(), String> {
        let opts = self.file_options(item);
        let mut p = player::Player::new(&self.egui_ctx, url, &item.name, self.cfg.volume as f64, self.cfg.sub_scale as f64 / 100.0, resume, &opts)?;
        p.probe_hdr = probe;
        self.player = Some(p);
        self.player_item = Some(item.clone());
        Ok(())
    }

    /// Opens `item` (and its folder as a playlist) in the HDR player. False means it could not start; the note says why.
    fn start_hdr(&mut self, item: &drive::Item, start: f64) -> bool {
        if self.proxy.is_none() {
            return false;
        }
        let pos = match self.playlist.iter().position(|i| i.id == item.id) {
            Some(p) => p,
            None => {
                self.playlist = vec![item.clone()];
                0
            }
        };
        self.playlist_pos = pos;
        let list = self.playlist.clone();
        let urls: Vec<(String, String)> = list.iter().map(|i| (self.media_url(i), self.file_options(i))).collect();
        match hdr::HdrPlayer::new(&self.egui_ctx, self.hwnd, &urls, pos, self.cfg.volume as f64, self.cfg.sub_scale as f64 / 100.0, start) {
            Ok(h) => {
                if subs::can_find() {
                    h.set("user-data/foyer/can-find", "yes");
                }
                self.find_sent.clear();
                self.hdr = Some(h);
                self.player_item = Some(item.clone());
                self.note.clear();
                true
            }
            Err(e) => {
                self.note = format!("The HDR player is not available ({}). Using the SDR player.", e);
                false
            }
        }
    }

    /// Runs once per frame while the HDR player is open (or a hand-over between players is waiting). mpv draws the
    /// video and the controls in its own child window over Foyer's, so Foyer only shows a backdrop under it.
    fn hdr_tick(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let msg = self.hdr.as_mut().and_then(|h| h.poll());
        self.record_hdr_progress(false);
        match msg {
            Some(hdr::HdrMsg::Closed) => {
                self.record_hdr_progress(true);
                if let Some(h) = self.hdr.take() {
                    self.cfg.volume = h.volume().round().clamp(0.0, 130.0) as u32;
                    self.cfg.sub_scale = (h.sub_scale() * 100.0).round().clamp(30.0, 400.0) as u32;
                    save_config(&self.cfg);
                }
                self.player_item = None;
                self.set_hdr_fullscreen(ctx, false);
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            Some(hdr::HdrMsg::Failed(e)) => {
                let pos = self.hdr.as_ref().map(|h| h.position()).unwrap_or(0.0);
                self.hdr = None;
                self.set_hdr_fullscreen(ctx, false);
                self.note = format!("The HDR player could not show video ({}). Using the SDR player.", e);
                if let Some(it) = self.player_item.take() {
                    self.pending_sdr = Some((it, pos));
                }
            }
            Some(hdr::HdrMsg::ToggleFullscreen) => {
                let on = !self.hdr_fullscreen;
                self.set_hdr_fullscreen(ctx, on);
            }
            Some(hdr::HdrMsg::Escape) => self.set_hdr_fullscreen(ctx, false),
            Some(hdr::HdrMsg::Picked(a, s)) => self.remember_lang(Some(&a), Some(&s)),
            Some(hdr::HdrMsg::Find) => {
                if let Some(it) = self.hdr_item() {
                    self.find_subs(&it);
                }
            }
            Some(hdr::HdrMsg::FindPick(n)) => self.pick_sub(n),
            Some(hdr::HdrMsg::FindClose) => self.finder.close(),
            None => {}
        }
        // The subtitle search panel, drawn by the HDR player's script.
        let cur = self.hdr_item().map(|i| i.id).unwrap_or_default();
        let v = self.finder.view();
        let text = if v.open && v.video_id == cur {
            let mut lines = vec![if v.busy { "busy".to_string() } else { String::new() }, v.note.replace('\n', " ")];
            lines.extend(v.results.iter().take(12).map(|r| r.label()));
            lines.join("\n")
        } else {
            String::new()
        };
        if let Some(l) = self.finder.take_loaded() {
            if l.video_id == cur {
                if let Some(h) = self.hdr.as_ref() {
                    h.command(&["sub-add", &l.path, "select", &l.title, &l.lang]);
                }
                let lang = l.lang.clone();
                self.remember_lang(None, Some(&lang));
            }
        }
        let Some(h) = self.hdr.as_ref() else { return };
        if text != self.find_sent {
            h.set("user-data/foyer/find", &text);
            self.find_sent = text;
        }
        // Clicking Foyer's title bar or switching back to it gives Foyer the keyboard; hand it back to mpv.
        let focused = ctx.input(|i| i.focused);
        if focused && !self.hdr_focused {
            h.focus();
        }
        self.hdr_focused = focused;
        let shown = h.shown();
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(Color32::BLACK)).show(ui, |ui| {
            if !shown {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Opening...").size(20.0).color(PAPER)));
            }
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(if shown { 250 } else { 50 }));
    }

    fn set_hdr_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        if self.hdr_fullscreen == on {
            return;
        }
        self.hdr_fullscreen = on;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        if let Some(h) = self.hdr.as_ref() {
            h.set("user-data/foyer/fullscreen", if on { "yes" } else { "no" });
        }
    }

    /// Saves progress for the HDR player's current video (every few seconds, or now with `force`), and marks the
    /// ones it played to the end as watched.
    fn record_hdr_progress(&mut self, force: bool) {
        let Some(h) = self.hdr.as_ref() else { return };
        let mut watched = vec![];
        for (i, really) in h.take_finished() {
            if let Some(it) = self.playlist.get(i) {
                self.progress.mark_watched(&it.id, &it.name, &it.mime, it.size, &self.player_path);
                if really {
                    watched.push(it.id.clone());
                }
            }
        }
        if force && h.really_watched_now() {
            if let Some((i, _, _)) = h.progress() {
                if let Some(it) = self.playlist.get(i) {
                    watched.push(it.id.clone());
                }
            }
        }
        for id in watched {
            self.watched_download(&id);
        }
        let Some(h) = self.hdr.as_ref() else { return };
        if force || self.progress_saved.elapsed() >= std::time::Duration::from_secs(5) {
            if let Some((i, pos, dur)) = h.progress() {
                let it = if self.playlist.is_empty() { self.player_item.clone() } else { self.playlist.get(i).cloned() };
                if let Some(it) = it {
                    if pos >= 5.0 {
                        self.progress.record(&it.id, &it.name, &it.mime, it.size, &self.player_path, pos, dur, false);
                    }
                }
            }
            self.progress.save_if_dirty();
            self.progress_saved = std::time::Instant::now();
        }
    }

    /// Hands over between the SDR player and the HDR player once the old one has finished closing.
    fn run_pending(&mut self) {
        if self.player.is_some() || self.closing.is_some() || self.hdr.is_some() {
            return;
        }
        if let Some((item, pos)) = self.pending_hdr.take() {
            if !self.start_hdr(&item, pos) {
                self.pending_sdr = Some((item, pos));
            }
        }
        if let Some((item, pos)) = self.pending_sdr.take() {
            let url = self.media_url(&item);
            let note = self.note.clone();
            match self.start_sdr(&item, pos, false, &url) {
                Ok(()) => {
                    self.update_step_flags();
                    self.note = note;
                }
                Err(e) => self.note = e,
            }
        }
    }

    /// Collects the videos next to `item` (same folder) so the player can go to the previous / next episode.
    fn build_playlist(&mut self, item: &drive::Item) {
        let key = self.cur_key();
        self.build_playlist_from(&key, item);
    }

    fn build_playlist_from(&mut self, key: &str, item: &drive::Item) {
        let mut list: Vec<drive::Item> = self.cache.get(key).cloned().unwrap_or_default().into_iter().filter(|i| i.is_video()).collect();
        list.sort_by(|a, b| natural_cmp(&a.name, &b.name));
        self.playlist_pos = list.iter().position(|i| i.id == item.id).unwrap_or(0);
        self.playlist = list;
        self.update_step_flags();
    }

    fn update_step_flags(&mut self) {
        let (prev, next) = (self.playlist_pos > 0, self.playlist_pos + 1 < self.playlist.len());
        if let Some(p) = self.player.as_mut() {
            p.has_prev = prev;
            p.has_next = next;
        }
    }

    /// Saves where the playing video is, so it can be resumed and marked as watched.
    fn record_progress(&mut self) {
        let (Some(p), Some(item)) = (self.player.as_ref(), self.player_item.as_ref()) else { return };
        if let Some((pos, dur, finished)) = p.progress() {
            if finished || pos >= 5.0 {
                self.progress.record(&item.id, &item.name, &item.mime, item.size, &self.player_path, pos, dur, finished);
            }
        }
        self.progress.save_if_dirty();
        self.progress_saved = std::time::Instant::now();
    }

    /// Plays the previous (-1) or next (+1) video of the folder inside the running player.
    fn step_player(&mut self, delta: i32) {
        let to = self.playlist_pos as i64 + delta as i64;
        if to < 0 || to as usize >= self.playlist.len() {
            return;
        }
        self.record_progress();
        self.note_watched_download();
        let item = self.playlist[to as usize].clone();
        let start = self.progress.resume_point(&item.id);
        let url = self.media_url(&item);
        let opts = self.file_options(&item);
        let ok = match self.player.as_mut() {
            Some(p) => p.switch_to(&url, &item.name, start, &opts),
            None => return,
        };
        match ok {
            Ok(()) => {
                self.playlist_pos = to as usize;
                self.player_item = Some(item);
                self.update_step_flags();
            }
            Err(e) => self.note = e,
        }
    }

    /// Opens an item in the first external player (mpv unless another one is chosen as the default).
    fn open_external(&mut self, item: &drive::Item, prefix: Option<String>) {
        let list: Vec<(String, String)> = self.players().into_iter().filter(|p| p.0 != BUILTIN).collect();
        let (pname, exe) = list.iter().find(|p| p.0 == self.cfg.player).or(list.first()).cloned().unwrap_or(("mpv".into(), find_mpv()));
        if self.proxy.is_none() {
            match proxy::start(self.google.clone()) {
                Ok(p) => self.proxy = Some(p),
                Err(e) => {
                    self.note = e;
                    return;
                }
            }
        }
        let url = self.media_url(item);
        let before = prefix.or_else(|| if self.note.is_empty() { None } else { Some(self.note.clone()) });
        self.launch(&pname, &exe, &url, &item.name);
        if let Some(b) = before {
            self.note = format!("{} {}", b, self.note);
        }
    }

    fn launch(&mut self, pname: &str, exe: &str, url: &str, title: &str) {
        let mut cmd = Command::new(exe);
        if pname == "mpv" {
            cmd.arg(format!("--force-media-title={}", title));
        }
        match cmd.arg(url).spawn() {
            Ok(_) => self.note = format!("Opening in {}: {}", pname, title),
            Err(e) => {
                self.note = if pname == "mpv" {
                    format!("Could not start mpv ({}). Install it with: winget install mpv", e)
                } else {
                    format!("Could not start {} ({})", pname, e)
                }
            }
        }
    }

    /// Remembers that the SDR player's video was a download watched to the end, for "after watching".
    fn note_watched_download(&mut self) {
        let watched = self.player.as_ref().map(|p| p.really_watched()).unwrap_or(false);
        if let (true, Some(it)) = (watched, self.player_item.as_ref()) {
            self.watched_download(&it.id.clone());
        }
    }

    fn watched_download(&mut self, id: &str) {
        if self.downloads.local_file(id).is_some() && !self.watched_dl.iter().any(|w| w == id) {
            self.watched_dl.push(id.to_string());
        }
    }

    /// Applies "after watching" once no player has the files open: deletes them, or asks.
    fn after_watching(&mut self) {
        if self.player.is_some() || self.closing.is_some() || self.hdr.is_some() || self.watched_dl.is_empty() {
            return;
        }
        let ids: Vec<String> = self.watched_dl.drain(..).collect();
        match self.cfg.after_watch.as_str() {
            "delete" => {
                let names: Vec<String> = ids.iter().filter_map(|id| self.downloads.get(id)).map(|d| d.name).collect();
                for id in &ids {
                    self.downloads.remove(id);
                }
                if !names.is_empty() {
                    self.note = format!("Deleted the download of {} after watching.", names.join(", "));
                }
            }
            "ask" => {
                for id in ids {
                    if !self.ask_delete.contains(&id) {
                        self.ask_delete.push(id);
                    }
                }
            }
            _ => {}
        }
    }

    /// Download folder from the settings, or Videos\Foyer.
    fn download_dir(&self) -> std::path::PathBuf {
        let d = self.cfg.download_dir.trim();
        if d.is_empty() {
            downloads::default_dir()
        } else {
            std::path::PathBuf::from(d)
        }
    }

    /// Shows the "download these?" dialog with the size and free space, or says why they cannot be downloaded.
    fn ask_download(&mut self, items: Vec<drive::Item>, path: Vec<(String, String)>, title: &str) {
        let items: Vec<(drive::Item, Vec<(String, String)>)> = items.into_iter().filter(|i| self.downloads.get(&i.id).is_none()).map(|i| (i, path.clone())).collect();
        if items.is_empty() {
            self.note = "Those videos are already in your downloads.".into();
            return;
        }
        self.dl_ask = Some(DlAsk { items, title: title.to_string() });
    }

    /// Leaves the built-in player; with `external` set, also opens the same video in an external player.
    fn end_player(&mut self, ctx: &egui::Context, external: Option<String>) {
        self.record_progress();
        self.note_watched_download();
        if let Some(mut p) = self.player.take() {
            self.cfg.volume = p.volume().round().clamp(0.0, 130.0) as u32;
            self.cfg.sub_scale = (p.sub_scale() * 100.0).round().clamp(30.0, 400.0) as u32;
            save_config(&self.cfg);
            p.begin_close(ctx);
            self.closing = Some(p);
        }
        let item = self.player_item.take();
        if let (Some(msg), Some(it)) = (external, item) {
            self.open_external(&it, if msg.is_empty() { None } else { Some(format!("{}.", msg.trim_end_matches('.'))) });
        } else {
            self.note.clear();
        }
    }

    fn view_starting(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.4);
                ui.spinner();
            });
        });
    }

    fn view_sign_in(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.16).max(20.0));
                ui.add(egui::Image::new(egui::load::SizedTexture::new(self.logo.id(), egui::vec2(104.0, 104.0))));
                ui.add_space(8.0);
                ui.label(RichText::new("Foyer").size(42.0).strong());
                ui.label(RichText::new("by Asmit Labs").size(15.0).color(MUTED));
                ui.add_space(22.0);
                ui.label("Your Google Drive movies and TV shows, played in full quality");
                ui.label("in mpv or the player you prefer.");
                ui.add_space(22.0);
                if self.busy {
                    ui.spinner();
                    ui.label(RichText::new("Finish signing in in your browser...").color(MUTED));
                } else {
                    let b = egui::Button::new(RichText::new("Sign in with Google").color(INK).strong().size(16.0))
                        .fill(AMBER)
                        .min_size(egui::vec2(240.0, 40.0));
                    if ui.add(b).clicked() {
                        self.start_sign_in(ctx);
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new("Foyer only reads your Drive. It never changes or uploads anything.").size(12.0).color(DIM));
                }
                if !self.err.is_empty() {
                    ui.add_space(10.0);
                    ui.colored_label(WARN, &self.err);
                }
            });
        });
    }

    fn view_library(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let key = self.cur_key();
        self.ensure(ctx, &key);
        let at_home_now = self.path.is_empty() && self.filter.is_empty();
        let mut nav: Option<Nav> = None;
        let mut play: Option<drive::Item> = None;
        let mut play_with: PlayWith = None;
        let mut resume: Option<(String, progress::Entry)> = None;
        let mut mark: Option<(drive::Item, bool)> = None;
        let cont = if at_home_now { self.progress.continue_list() } else { vec![] };
        let players = self.players();
        let libs = self.cfg.libraries.clone();
        let mut dl_req: Option<DlReq> = None;
        let dl_list = self.downloads.list();
        let dl_ids: HashSet<String> = dl_list.iter().map(|d| d.id.clone()).collect();
        let dl_active = self.downloads.active_count();
        let at_home = self.path.is_empty();

        // The items to show, after the filter box.
        let f = self.filter.to_lowercase();
        let rows: Vec<drive::Item> = self
            .cache
            .get(&key)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|i| f.is_empty() || i.name.to_lowercase().contains(&f))
            .collect();
        let videos: Vec<&drive::Item> = rows.iter().filter(|i| i.is_video()).collect();
        let episode_folder = !videos.is_empty() && videos.iter().filter(|i| meta::guess(&i.name, true).episode).count() * 2 >= videos.len();
        let in_show = self.path.last().map(|p| meta::is_show_folder(&p.1)).unwrap_or(false);
        let generic = rows.iter().filter(|i| i.is_dir() && meta::is_generic(&i.name)).count();
        let grid = self.cfg.posters && self.has_tmdb && !at_home && !episode_folder && !in_show && generic * 2 < rows.len().max(1);

        if grid {
            let gen = self.gen.load(Ordering::SeqCst);
            for it in rows.iter().filter(|i| i.is_dir() || i.is_video()) {
                let g = meta::guess(&it.name, !it.is_dir());
                if g.episode || meta::is_generic(&it.name) {
                    continue;
                }
                let k = meta::key_of(&g);
                if !self.asked.contains(&k) && !self.done.contains(&k) {
                    self.asked.insert(k.clone());
                    let _ = self.req_tx.send(meta::Req { gen, key: k, guess: g });
                }
            }
        }

        // Details of the selected item, when posters are on.
        let detail: Option<(drive::Item, Option<meta::Meta>, Option<egui::TextureId>)> = if grid {
            self.selected.as_ref().and_then(|sel| rows.iter().find(|i| &i.id == sel)).map(|it| {
                let k = meta::key_of(&meta::guess(&it.name, !it.is_dir()));
                (it.clone(), self.metas.get(&k).cloned(), self.tex.get(&k).map(|t| t.id()))
            })
        } else {
            None
        };

        egui::Panel::top("nav").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(egui::Image::new(egui::load::SizedTexture::new(self.logo.id(), egui::vec2(24.0, 24.0))));
                ui.label(RichText::new("Foyer").strong().size(18.0));
                ui.label(RichText::new("by Asmit Labs").color(MUTED).size(12.0));
                ui.separator();
                if ui.add_enabled(!self.path.is_empty(), egui::Button::new("Back")).clicked() {
                    nav = Some(Nav::Up);
                }
                if ui.button("Refresh").clicked() {
                    nav = Some(Nav::Refresh);
                }
                let dl_label = if dl_active > 0 { format!("Downloads ({})", dl_active) } else { "Downloads".to_string() };
                if ui.button(dl_label).clicked() {
                    self.show_downloads = true;
                }
                if self.loading.contains(&key) {
                    ui.spinner();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Sign out").clicked() {
                        nav = Some(Nav::SignOut);
                    }
                    if !self.cfg.email.is_empty() {
                        ui.label(RichText::new(self.cfg.email.clone()).color(MUTED));
                    }
                    ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter...").desired_width(150.0));
                    if self.has_tmdb && ui.selectable_label(self.cfg.posters, "Posters").clicked() {
                        self.cfg.posters = !self.cfg.posters;
                        save_config(&self.cfg);
                    }
                });
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                if ui.link("Home").clicked() {
                    nav = Some(Nav::Trunc(0));
                }
                for i in 0..self.path.len() {
                    ui.label(RichText::new(">").color(DIM));
                    let full = self.path[i].1.clone();
                    let short = if full.chars().count() > 46 { format!("{}...", full.chars().take(44).collect::<String>()) } else { full.clone() };
                    if ui.link(short).on_hover_text(full).clicked() {
                        nav = Some(Nav::Trunc(i + 1));
                    }
                }
            });
            ui.add_space(4.0);
        });

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Default player:").color(MUTED));
                let current = if players.iter().any(|p| p.0 == self.cfg.player) { self.cfg.player.clone() } else { BUILTIN.to_string() };
                let mut chosen = current.clone();
                egui::ComboBox::from_id_salt("player").selected_text(current.clone()).show_ui(ui, |ui| {
                    for (n, _) in &players {
                        ui.selectable_value(&mut chosen, n.clone(), n.clone());
                    }
                });
                if chosen != current {
                    self.cfg.player = chosen;
                    save_config(&self.cfg);
                }
                ui.label(RichText::new("Other player (.exe):").color(MUTED));
                let before = self.cfg.custom_player.clone();
                ui.add(egui::TextEdit::singleline(&mut self.cfg.custom_player).hint_text("optional path").desired_width(240.0));
                if before != self.cfg.custom_player {
                    save_config(&self.cfg);
                }
                ui.label(RichText::new("HDR:").color(MUTED));
                let cur = hdr::HdrMode::parse(&self.cfg.hdr_mode);
                let mut sel = cur;
                egui::ComboBox::from_id_salt("hdr-mode").selected_text(cur.label()).show_ui(ui, |ui| {
                    for m in [hdr::HdrMode::Auto, hdr::HdrMode::Always, hdr::HdrMode::Off] {
                        ui.selectable_value(&mut sel, m, m.label());
                    }
                });
                if sel != cur {
                    self.cfg.hdr_mode = sel.key().to_string();
                    save_config(&self.cfg);
                }
                if !subs::opensubtitles_key().is_empty() && ui.button("Subtitle account").on_hover_text("Sign in to OpenSubtitles for more subtitle downloads a day").clicked() {
                    self.os_dialog = true;
                    self.os_msg.clear();
                }
                ui.label(RichText::new(self.note.clone()).color(MUTED));
            });
            if self.has_tmdb && self.cfg.posters {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("This product uses the TMDB API but is not endorsed or certified by TMDB.").size(11.0).color(DIM));
                    if ui.link(RichText::new("themoviedb.org").size(11.0)).clicked() {
                        let _ = webbrowser::open("https://www.themoviedb.org");
                    }
                });
            }
            ui.add_space(3.0);
        });

        if let Some((it, m, tex)) = &detail {
            egui::Panel::right("detail").default_size(290.0).show(ui, |ui| {
                ui.add_space(8.0);
                if let Some(t) = tex {
                    ui.add(egui::Image::new(egui::load::SizedTexture::new(*t, egui::vec2(220.0, 330.0))));
                }
                let title = m.as_ref().map(|m| m.title.clone()).unwrap_or_else(|| it.name.clone());
                ui.add_space(6.0);
                ui.label(RichText::new(title).size(20.0).strong());
                if let Some(m) = m {
                    let kind = if m.kind == "tv" { "Series" } else { "Film" };
                    let mut line = vec![kind.to_string()];
                    if !m.year.is_empty() {
                        line.push(m.year.clone());
                    }
                    if m.rating > 0.0 {
                        line.push(format!("{:.1} / 10", m.rating));
                    }
                    ui.label(RichText::new(line.join("  -  ")).color(AMBER));
                    ui.add_space(6.0);
                    if !m.overview.is_empty() {
                        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                            ui.label(RichText::new(m.overview.clone()).color(MUTED));
                        });
                    }
                }
                ui.add_space(10.0);
                if it.is_video() {
                    let b = egui::Button::new(RichText::new("Play").color(INK).strong()).fill(AMBER).min_size(egui::vec2(120.0, 32.0));
                    if ui.add(b).clicked() {
                        play = Some(it.clone());
                    }
                } else if it.is_dir() && ui.button("Open").clicked() {
                    nav = Some(Nav::Into(it.id.clone(), it.name.clone()));
                }
            });
        }

        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(e) = self.errors.get(&key) {
                ui.colored_label(WARN, e);
            }
            if grid {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(14.0, 14.0);
                        for it in rows.iter().filter(|i| i.is_dir() || i.is_video()) {
                            let g = meta::guess(&it.name, !it.is_dir());
                            let k = meta::key_of(&g);
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(CARD_W, CARD_H), egui::Sense::click());
                            let sel = self.selected.as_deref() == Some(it.id.as_str());
                            let title = match self.metas.get(&k) {
                                Some(m) if !m.year.is_empty() => format!("{} ({})", m.title, m.year),
                                Some(m) => m.title.clone(),
                                None => if g.title.is_empty() { it.name.clone() } else { g.title.clone() },
                            };
                            draw_card(ui, rect, &resp, it, &title, self.tex.get(&k), sel, self.progress.state(&it.id) == progress::State::Watched);
                            if resp.clicked() {
                                self.selected = Some(it.id.clone());
                            }
                            if resp.double_clicked() {
                                if it.is_dir() {
                                    nav = Some(Nav::Into(it.id.clone(), it.name.clone()));
                                } else {
                                    play = Some(it.clone());
                                }
                            }
                            let st = self.progress.state(&it.id);
                            resp.context_menu(|ui| item_menu(ui, it, &players, &libs, &mut nav, &mut play_with, st, &mut mark, dl_ids.contains(&it.id), &mut dl_req));
                        }
                    });
                    if rows.is_empty() && !self.loading.contains(&key) && !self.errors.contains_key(&key) {
                        ui.label("(empty)");
                    }
                });
            } else {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    if !cont.is_empty() {
                        ui.label(RichText::new("Continue watching").strong().size(16.0));
                        ui.add_space(4.0);
                        for (id, e) in &cont {
                            ui.horizontal(|ui| {
                                if ui.add(egui::Button::new(RichText::new("Resume").color(INK).strong()).fill(AMBER)).clicked() {
                                    resume = Some((id.clone(), e.clone()));
                                }
                                ui.label(&e.name);
                                ui.label(RichText::new(format!("{} / {}", player::fmt_time(e.pos), player::fmt_time(e.dur))).color(AMBER));
                                if let Some(folder) = e.path.last() {
                                    ui.label(RichText::new(format!("in {}", folder.1)).color(DIM));
                                }
                                if ui.small_button("x").on_hover_text("Remove from this list").clicked() {
                                    mark = Some((drive::Item { id: id.clone(), name: e.name.clone(), mime: e.mime.clone(), size: e.size, ..Default::default() }, false));
                                }
                            });
                        }
                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(6.0);
                    }
                    egui::Grid::new("files").striped(true).num_columns(3).min_col_width(90.0).show(ui, |ui| {
                        ui.label(RichText::new("Name").color(MUTED));
                        ui.label(RichText::new("Size").color(MUTED));
                        ui.label(RichText::new(if at_home { "From" } else { "Modified" }).color(MUTED));
                        ui.end_row();
                        for it in &rows {
                            let sel = self.selected.as_deref() == Some(it.id.as_str());
                            let r = ui
                                .horizontal(|ui| {
                                    file_icon(ui, if it.is_dir() { 0 } else if it.is_video() { 1 } else { 2 });
                                    let r = ui.selectable_label(sel, it.name.clone());
                                    if it.is_video() {
                                        match self.progress.state(&it.id) {
                                            progress::State::Watched => {
                                                ui.label(RichText::new("Watched").size(11.0).color(DIM));
                                            }
                                            progress::State::Partial(pos, dur) => {
                                                ui.label(RichText::new(format!("{} / {}", player::fmt_time(pos), player::fmt_time(dur))).size(11.0).color(AMBER));
                                            }
                                            progress::State::New => {}
                                        }
                                        if let Some(d) = dl_list.iter().find(|d| d.id == it.id) {
                                            let t = if d.status == downloads::Status::Done && !d.missing() { "Downloaded".to_string() } else { d.status_text() };
                                            ui.label(RichText::new(t).size(11.0).color(MUTED));
                                        }
                                    }
                                    r
                                })
                                .inner;
                            if r.clicked() {
                                self.selected = Some(it.id.clone());
                            }
                            if r.double_clicked() {
                                if it.is_dir() {
                                    nav = Some(Nav::Into(it.id.clone(), it.name.clone()));
                                } else if it.is_video() {
                                    play = Some(it.clone());
                                }
                            }
                            let st = self.progress.state(&it.id);
                            r.context_menu(|ui| item_menu(ui, it, &players, &libs, &mut nav, &mut play_with, st, &mut mark, dl_ids.contains(&it.id), &mut dl_req));
                            ui.label(if it.is_dir() { String::new() } else { human(it.size) });
                            if at_home {
                                ui.label(RichText::new(it.section.clone()).color(MUTED));
                            } else {
                                ui.label(short_date(&it.modified));
                            }
                            ui.end_row();
                        }
                    });
                    if rows.is_empty() && !self.loading.contains(&key) && !self.errors.contains_key(&key) {
                        if at_home {
                            ui.label("Nothing here yet. Right-click a folder and choose \"Use as a library\", or ask a friend to share a folder with your Google account.");
                        } else {
                            ui.label("(empty)");
                        }
                    }
                });
            }
        });

        if let Some((it, watched)) = mark {
            if watched {
                self.progress.mark_watched(&it.id, &it.name, &it.mime, it.size, &self.path);
            } else {
                self.progress.mark_unwatched(&it.id);
            }
            self.progress.save_if_dirty();
        }
        match dl_req {
            Some(DlReq::One(it)) => {
                let p = self.path.clone();
                let t = it.name.clone();
                self.ask_download(vec![it], p, &t);
            }
            Some(DlReq::Folder(id, name)) => match self.cache.get(&id) {
                Some(v) => {
                    let mut path = self.path.clone();
                    path.push((id.clone(), name.clone()));
                    let v: Vec<drive::Item> = v.iter().filter(|i| i.is_video()).cloned().collect();
                    self.ask_download(v, path, &name);
                }
                None => {
                    self.note = format!("Looking at the videos in {}...", name);
                    let (tx, ctx2, g) = (self.tx.clone(), ctx.clone(), self.google.clone());
                    std::thread::spawn(move || {
                        let r = g.access_token().and_then(|t| drive::children(&t, &id));
                        let _ = tx.send(Msg::FolderToDownload(id, name, r));
                        ctx2.request_repaint();
                    });
                }
            },
            Some(DlReq::Delete(id)) => self.downloads.remove(&id),
            None => {}
        }
        if let Some((id, e)) = resume {
            self.path = e.path.clone();
            self.left_folder();
            self.filter.clear();
            let k = self.cur_key();
            self.ensure(ctx, &k);
            let it = drive::Item { id, name: e.name, mime: e.mime, size: e.size, ..Default::default() };
            self.play(&it, None);
        }
        if let Some(it) = play {
            self.play(&it, None);
        }
        if let Some((it, p)) = play_with {
            self.play(&it, Some(p));
        }
        match nav {
            Some(Nav::Up) => {
                self.path.pop();
                self.left_folder();
            }
            Some(Nav::Trunc(n)) => {
                self.path.truncate(n);
                self.left_folder();
            }
            Some(Nav::Into(id, name)) => {
                self.path.push((id, name));
                self.left_folder();
                self.filter.clear();
            }
            Some(Nav::Refresh) => {
                self.cache.remove(&key);
                self.errors.remove(&key);
            }
            Some(Nav::SignOut) => {
                if self.downloads.list().is_empty() {
                    self.sign_out();
                } else {
                    self.signing_out = true;
                }
            }
            Some(Nav::AddLibrary(id, name)) => {
                self.cfg.libraries.push((id, name));
                save_config(&self.cfg);
                self.cache.remove("home");
            }
            Some(Nav::RemoveLibrary(id)) => {
                self.cfg.libraries.retain(|l| l.0 != id);
                save_config(&self.cfg);
                self.cache.remove("home");
            }
            None => {}
        }
    }
    fn view_downloads(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let list = self.downloads.list();
        let dir = self.download_dir();
        if self.dl_dir_edit.is_empty() {
            self.dl_dir_edit = dir.to_string_lossy().into_owned();
        }
        let mut act: Option<(&'static str, String)> = None;
        let mut play: Option<downloads::Dl> = None;
        egui::Panel::top("dl-nav").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(egui::Image::new(egui::load::SizedTexture::new(self.logo.id(), egui::vec2(24.0, 24.0))));
                ui.label(RichText::new("Downloads").strong().size(18.0));
                ui.separator();
                if ui.button("Back to the library").clicked() {
                    self.show_downloads = false;
                }
            });
            ui.add_space(4.0);
        });
        egui::Panel::bottom("dl-status").show(ui, |ui| {
            ui.add_space(3.0);
            ui.label(RichText::new(self.note.clone()).color(MUTED));
            ui.add_space(3.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let used = self.downloads.used_bytes();
            let space = match downloads::disk_space(&dir) {
                Some((free, _)) => format!("{} free on that drive.", downloads::human(free)),
                None => String::new(),
            };
            ui.label(RichText::new(format!("Foyer's downloads use {}. {}", downloads::human(used), space)).color(PAPER));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Save new downloads to:").color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut self.dl_dir_edit).desired_width(360.0));
                if ui.button("Use this folder").clicked() {
                    let p = std::path::PathBuf::from(self.dl_dir_edit.trim());
                    match std::fs::create_dir_all(&p) {
                        Ok(()) => {
                            self.cfg.download_dir = if p == downloads::default_dir() { String::new() } else { p.to_string_lossy().into_owned() };
                            save_config(&self.cfg);
                            self.note = "New downloads go to that folder. Downloads already saved stay where they are.".into();
                        }
                        Err(e) => self.note = format!("Could not use that folder ({}).", e),
                    }
                }
                if ui.button("Open folder").clicked() {
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = Command::new("explorer").arg(&dir).spawn();
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("After watching a download:").color(MUTED));
                let label = |k: &str| match k {
                    "keep" => "Keep it",
                    "delete" => "Delete it",
                    _ => "Ask me",
                };
                let cur = self.cfg.after_watch.clone();
                let mut sel = cur.clone();
                egui::ComboBox::from_id_salt("after-watch").selected_text(label(&cur)).show_ui(ui, |ui| {
                    for k in ["keep", "ask", "delete"] {
                        ui.selectable_value(&mut sel, k.to_string(), label(k));
                    }
                });
                if sel != cur {
                    self.cfg.after_watch = sel;
                    save_config(&self.cfg);
                }
                let watched: Vec<&downloads::Dl> = list.iter().filter(|d| d.status == downloads::Status::Done && self.progress.state(&d.id) == progress::State::Watched).collect();
                if !watched.is_empty() {
                    let size: u64 = watched.iter().map(|d| d.size.max(0) as u64).sum();
                    if ui.button(format!("Delete watched ({}, {})", watched.len(), downloads::human(size))).clicked() {
                        act = Some(("delete-watched", String::new()));
                    }
                }
            });
            ui.add_space(8.0);
            ui.separator();
            if list.is_empty() {
                ui.add_space(8.0);
                ui.label("Nothing downloaded yet. Right-click a video and choose Download, or a folder and choose Download videos in this folder.");
                return;
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("downloads").striped(true).num_columns(4).min_col_width(80.0).show(ui, |ui| {
                    for d in &list {
                        let watched = self.progress.state(&d.id) == progress::State::Watched;
                        ui.label(if watched { format!("{}  (watched)", d.name) } else { d.name.clone() });
                        ui.label(human(d.size));
                        ui.horizontal(|ui| {
                            if matches!(d.status, downloads::Status::Active | downloads::Status::Paused) && d.size > 0 {
                                ui.add(egui::ProgressBar::new((d.done as f64 / d.size as f64).clamp(0.0, 1.0) as f32).desired_width(120.0));
                            }
                            let c = if matches!(d.status, downloads::Status::Failed | downloads::Status::Full) || d.missing() { WARN } else { MUTED };
                            ui.label(RichText::new(d.status_text()).color(c));
                        });
                        ui.horizontal(|ui| {
                            use downloads::Status as S;
                            match d.status {
                                S::Done if d.missing() => {
                                    if ui.button("Download again").clicked() {
                                        act = Some(("resume", d.id.clone()));
                                    }
                                }
                                S::Done => {
                                    if ui.add(egui::Button::new(RichText::new("Play").color(INK).strong()).fill(AMBER)).clicked() {
                                        play = Some(d.clone());
                                    }
                                }
                                S::Queued | S::Active | S::Waiting => {
                                    if ui.button("Pause").clicked() {
                                        act = Some(("pause", d.id.clone()));
                                    }
                                }
                                S::Paused | S::Full => {
                                    if ui.button("Resume").clicked() {
                                        act = Some(("resume", d.id.clone()));
                                    }
                                }
                                S::Failed => {
                                    if ui.button("Retry").clicked() {
                                        act = Some(("resume", d.id.clone()));
                                    }
                                }
                                S::Removing => {}
                            }
                            if d.status != downloads::Status::Removing && ui.button("Delete").clicked() {
                                act = Some(("delete", d.id.clone()));
                            }
                        });
                        ui.end_row();
                    }
                });
            });
        });
        match act {
            Some(("pause", id)) => self.downloads.pause(&id),
            Some(("resume", id)) => self.downloads.resume(&id),
            Some(("delete", id)) => self.downloads.remove(&id),
            Some(("delete-watched", _)) => {
                for d in list.iter().filter(|d| d.status == downloads::Status::Done && self.progress.state(&d.id) == progress::State::Watched) {
                    self.downloads.remove(&d.id);
                }
            }
            _ => {}
        }
        if let Some(d) = play {
            self.path = d.path.clone();
            self.left_folder();
            let k = self.cur_key();
            self.ensure(ctx, &k);
            let it = drive::Item { id: d.id, name: d.name, mime: d.mime, size: d.size, ..Default::default() };
            self.play(&it, None);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }

    /// The small windows that ask before something happens to downloads.
    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(ask) = self.dl_ask.as_ref() {
            let size: u64 = ask.items.iter().map(|(i, _)| i.size.max(0) as u64).sum();
            let unknown = ask.items.iter().any(|(i, _)| i.size < 0);
            let dir = self.download_dir();
            let fit = downloads::disk_space(&dir).map(|(free, total)| (free, downloads::fits(size, self.downloads.queued_bytes(), free, total)));
            let mut answer: Option<bool> = None;
            egui::Modal::new(egui::Id::unique("foyer-dl-ask")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(RichText::new(format!("Download {}?", ask.title)).strong().size(16.0));
                ui.add_space(6.0);
                let what = if ask.items.len() == 1 { downloads::human(size) } else { format!("{} videos, {} in all", ask.items.len(), downloads::human(size)) };
                ui.label(if unknown { format!("{} (Drive does not say how big some of them are)", what) } else { what });
                let ok = match &fit {
                    Some((free, Ok(()))) => {
                        ui.label(RichText::new(format!("{} free on that drive.", downloads::human(*free))).color(MUTED));
                        true
                    }
                    Some((_, Err((need, avail)))) => {
                        ui.colored_label(WARN, format!("Not enough space: this needs {} with the downloads already waiting, and {} is free (Foyer leaves some room for Windows).", downloads::human(*need), downloads::human(*avail)));
                        false
                    }
                    None => true,
                };
                ui.label(RichText::new(format!("Saved to {}", dir.display())).size(12.0).color(DIM));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(ok, egui::Button::new(RichText::new("Download").color(INK).strong()).fill(AMBER)).clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        answer = Some(false);
                    }
                });
            });
            if let Some(yes) = answer {
                let ask = self.dl_ask.take();
                if let (true, Some(a)) = (yes, ask) {
                    match self.downloads.add(&a.items, &dir) {
                        Ok(n) => self.note = format!("Downloading {} video{}. Progress is under Downloads.", n, if n == 1 { "" } else { "s" }),
                        Err(e) => self.note = e,
                    }
                }
            }
        } else if let Some(id) = self.ask_delete.first().cloned() {
            match self.downloads.get(&id) {
                None => {
                    self.ask_delete.remove(0);
                }
                Some(d) => {
                    let mut answer: Option<bool> = None;
                    egui::Modal::new(egui::Id::unique("foyer-ask-delete")).show(ctx, |ui| {
                        ui.set_max_width(420.0);
                        ui.label(RichText::new(format!("You finished {}", d.name)).strong().size(16.0));
                        ui.add_space(6.0);
                        ui.label(format!("Delete the download to free {}?", downloads::human(d.size.max(0) as u64)));
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new(RichText::new("Delete").color(INK).strong()).fill(AMBER)).clicked() {
                                answer = Some(true);
                            }
                            if ui.button("Keep").clicked() {
                                answer = Some(false);
                            }
                        });
                    });
                    if let Some(del) = answer {
                        self.ask_delete.remove(0);
                        if del {
                            self.downloads.remove(&id);
                        }
                    }
                }
            }
        } else if self.os_dialog {
            let signed_in = auth::secret_get("opensubtitles").is_some() && !self.cfg.os_user.is_empty();
            let mut close = false;
            let mut sign_in = false;
            egui::Modal::new(egui::Id::unique("foyer-os-account")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(RichText::new("OpenSubtitles account").strong().size(16.0));
                ui.add_space(6.0);
                if signed_in {
                    ui.label(format!("Signed in as {}.", self.cfg.os_user));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Sign out").clicked() {
                            subs::os_sign_out();
                            self.cfg.os_user.clear();
                            self.cfg.os_base.clear();
                            save_config(&self.cfg);
                        }
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                } else {
                    ui.label("Find subtitles works without an account, with a few downloads a day. Signing in to your own OpenSubtitles account gives you more. Foyer keeps only the sign-in session, not your password.");
                    ui.add_space(6.0);
                    ui.add(egui::TextEdit::singleline(&mut self.os_user_edit).hint_text("Username").desired_width(260.0));
                    ui.add(egui::TextEdit::singleline(&mut self.os_pass_edit).password(true).hint_text("Password").desired_width(260.0));
                    if !self.os_msg.is_empty() {
                        ui.colored_label(WARN, &self.os_msg);
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let ready = !self.os_busy && !self.os_user_edit.trim().is_empty() && !self.os_pass_edit.is_empty();
                        if ui.add_enabled(ready, egui::Button::new(RichText::new("Sign in").color(INK).strong()).fill(AMBER)).clicked() {
                            sign_in = true;
                        }
                        if self.os_busy {
                            ui.spinner();
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                }
            });
            if sign_in {
                self.os_busy = true;
                self.os_msg.clear();
                let (tx, ctx2, user, pass) = (self.tx.clone(), ctx.clone(), self.os_user_edit.trim().to_string(), self.os_pass_edit.clone());
                std::thread::spawn(move || {
                    let r = subs::os_sign_in(&user, &pass).map(|base| (user, base));
                    let _ = tx.send(Msg::OsSignedIn(r));
                    ctx2.request_repaint();
                });
            }
            if close {
                self.os_dialog = false;
                self.os_pass_edit.clear();
            }
        } else if self.signing_out {
            let mut answer: Option<Option<bool>> = None;
            egui::Modal::new(egui::Id::unique("foyer-sign-out")).show(ctx, |ui| {
                ui.set_max_width(440.0);
                ui.label(RichText::new("Delete the downloads saved with this account?").strong().size(16.0));
                ui.add_space(6.0);
                ui.label("Kept downloads stay on this PC and show again when you sign in with this account. Other accounts don't see them.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Delete them and sign out").clicked() {
                        answer = Some(Some(true));
                    }
                    if ui.button("Keep them and sign out").clicked() {
                        answer = Some(Some(false));
                    }
                    if ui.button("Cancel").clicked() {
                        answer = Some(None);
                    }
                });
            });
            if let Some(a) = answer {
                self.signing_out = false;
                if let Some(del) = a {
                    if del {
                        self.downloads.remove_all();
                    }
                    self.sign_out();
                }
            }
        }
    }

}

#[allow(clippy::too_many_arguments)]
fn item_menu(ui: &mut egui::Ui, it: &drive::Item, players: &[(String, String)], libs: &[(String, String)], nav: &mut Option<Nav>, play_with: &mut PlayWith, state: progress::State, mark: &mut Option<(drive::Item, bool)>, downloaded: bool, dl: &mut Option<DlReq>) {
    if it.is_dir() {
        if ui.button("Open").clicked() {
            *nav = Some(Nav::Into(it.id.clone(), it.name.clone()));
            ui.close();
        }
        if it.id != "root" && ui.button("Download videos in this folder").clicked() {
            *dl = Some(DlReq::Folder(it.id.clone(), it.name.clone()));
            ui.close();
        }
        if it.id != "root" {
            if libs.iter().any(|l| l.0 == it.id) {
                if ui.button("Remove from my libraries").clicked() {
                    *nav = Some(Nav::RemoveLibrary(it.id.clone()));
                    ui.close();
                }
            } else if ui.button("Use as a library").clicked() {
                *nav = Some(Nav::AddLibrary(it.id.clone(), it.name.clone()));
                ui.close();
            }
        }
    } else if it.is_video() {
        for p in players {
            if ui.button(format!("Play in {}", p.0)).clicked() {
                *play_with = Some((it.clone(), p.clone()));
                ui.close();
            }
        }
        ui.separator();
        if downloaded {
            if ui.button("Delete download").clicked() {
                *dl = Some(DlReq::Delete(it.id.clone()));
                ui.close();
            }
        } else if ui.button("Download").clicked() {
            *dl = Some(DlReq::One(it.clone()));
            ui.close();
        }
        if state == progress::State::Watched {
            if ui.button("Mark as not watched").clicked() {
                *mark = Some((it.clone(), false));
                ui.close();
            }
        } else if ui.button("Mark as watched").clicked() {
            *mark = Some((it.clone(), true));
            ui.close();
        }
    }
}

fn draw_card(ui: &egui::Ui, rect: egui::Rect, resp: &egui::Response, it: &drive::Item, title: &str, tex: Option<&egui::TextureHandle>, selected: bool, watched: bool) {
    let p = ui.painter();
    p.rect_filled(rect, 8.0, if selected { Color32::from_rgb(0x2d, 0x31, 0x3d) } else { RAISED });
    let poster = egui::Rect::from_min_size(rect.min, egui::vec2(CARD_W, POSTER_H));
    match tex {
        Some(t) => {
            p.image(t.id(), poster, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            let c = poster.center();
            if it.is_dir() {
                p.rect_filled(egui::Rect::from_center_size(c + egui::vec2(0.0, 6.0), egui::vec2(62.0, 44.0)), 6.0, AMBER);
                p.rect_filled(egui::Rect::from_min_size(c + egui::vec2(-31.0, -24.0), egui::vec2(26.0, 12.0)), 3.0, AMBER);
            } else {
                p.circle_stroke(c, 28.0, egui::Stroke::new(2.0, AMBER));
                let pts = vec![c + egui::vec2(-8.0, -13.0), c + egui::vec2(-8.0, 13.0), c + egui::vec2(15.0, 0.0)];
                p.add(egui::Shape::convex_polygon(pts, AMBER, egui::Stroke::NONE));
            }
        }
    }
    if watched {
        let badge = egui::Rect::from_min_size(poster.right_top() + egui::vec2(-74.0, 6.0), egui::vec2(68.0, 20.0));
        p.rect_filled(badge, 10.0, Color32::from_black_alpha(190));
        p.text(badge.center(), egui::Align2::CENTER_CENTER, "Watched", egui::FontId::proportional(12.0), AMBER);
    }
    if selected || resp.hovered() {
        p.rect_stroke(rect, 8.0, egui::Stroke::new(if selected { 2.0 } else { 1.0 }, AMBER), egui::StrokeKind::Inside);
    }
    let mut job = egui::text::LayoutJob::simple(title.to_string(), egui::FontId::proportional(13.0), PAPER, CARD_W - 16.0);
    job.wrap.max_rows = 2;
    let galley = p.layout_job(job);
    p.galley(rect.min + egui::vec2(8.0, POSTER_H + 6.0), galley, PAPER);
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.pump(&ctx);
        if let Some(c) = self.closing.as_mut() {
            if c.close_tick(ui) {
                self.closing = None;
            }
        }
        if self.player.is_some() {
            if self.progress_saved.elapsed() >= std::time::Duration::from_secs(5) {
                self.record_progress();
            }
            if self.playlist.len() <= 1 {
                if let Some(it) = self.player_item.clone() {
                    // Started from "Continue watching": the folder listing arrives a moment later.
                    let k = self.player_path.last().map(|p| p.0.clone()).unwrap_or_default();
                    if self.cache.contains_key(&k) {
                        self.build_playlist_from(&k, &it);
                    }
                }
            }
        }
        if let Some((kind, lang)) = self.player.as_mut().and_then(|p| p.take_lang_pick()) {
            match kind {
                player::Kind::Audio => self.remember_lang(Some(&lang), None),
                player::Kind::Sub => self.remember_lang(None, Some(&lang)),
            }
        }
        if let Some(l) = self.finder.take_loaded() {
            if self.player_item.as_ref().map(|i| i.id == l.video_id).unwrap_or(false) {
                if let Some(p) = self.player.as_mut() {
                    p.add_sub(&l.path, &l.title, &l.lang);
                }
                let lang = l.lang.clone();
                self.remember_lang(None, Some(&lang));
            }
        }
        let find_view = self.finder.view();
        let cur_id = self.player_item.as_ref().map(|i| i.id.clone()).unwrap_or_default();
        if let Some(p) = self.player.as_mut() {
            p.can_find = subs::can_find();
            p.find = if find_view.video_id == cur_id { Some(find_view) } else { None };
            match p.show(ui) {
                player::Action::None => {}
                player::Action::Close => self.end_player(&ctx, None),
                player::Action::External(m) => self.end_player(&ctx, Some(m)),
                player::Action::Step(d) => {
                    self.finder.close();
                    self.step_player(d)
                }
                player::Action::FindSubs => {
                    if let Some(it) = self.player_item.clone() {
                        self.find_subs(&it);
                    }
                }
                player::Action::PickSub(n) => self.pick_sub(n),
                player::Action::CloseFind => self.finder.close(),
                player::Action::SwitchHdr(pos) => {
                    if let Some(it) = self.player_item.clone() {
                        self.end_player(&ctx, None);
                        self.pending_hdr = Some((it, pos));
                    }
                }
            }
            return;
        }
        self.run_pending();
        self.after_watching();
        if self.hdr.is_some() {
            self.hdr_tick(ui, &ctx);
            return;
        }
        match self.stage {
            Stage::Starting => self.view_starting(ui),
            Stage::SignedOut => self.view_sign_in(ui, &ctx),
            Stage::Ready if self.show_downloads => self.view_downloads(ui, &ctx),
            Stage::Ready => self.view_library(ui, &ctx),
        }
        self.dialogs(&ctx);
    }
}

/// Orders names the way people do: "Episode 2" before "Episode 10".
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn chunks(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = vec![];
        for c in s.to_lowercase().chars() {
            let d = c.is_ascii_digit();
            match out.last_mut() {
                Some((kind, text)) if *kind == d => text.push(c),
                _ => out.push((d, c.to_string())),
            }
        }
        out
    }
    let (x, y) = (chunks(a), chunks(b));
    for (p, q) in x.iter().zip(y.iter()) {
        let o = if p.0 && q.0 {
            let (pn, qn) = (p.1.trim_start_matches('0'), q.1.trim_start_matches('0'));
            pn.len().cmp(&qn.len()).then_with(|| pn.cmp(qn))
        } else {
            p.1.cmp(&q.1)
        };
        if o != std::cmp::Ordering::Equal {
            return o;
        }
    }
    x.len().cmp(&y.len())
}

fn apply_theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("space-grotesk".to_owned(), egui::FontData::from_static(include_bytes!("../assets/SpaceGrotesk-Variable.ttf")).into());
    fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "space-grotesk".to_owned());
    ctx.set_fonts(fonts);

    let mut v = egui::Visuals::dark();
    v.panel_fill = INK;
    v.window_fill = PANEL;
    v.extreme_bg_color = PANEL;
    v.faint_bg_color = Color32::from_rgb(0x19, 0x1c, 0x23);
    v.hyperlink_color = AMBER;
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(0xf2, 0xa9, 0x3b, 70);
    v.selection.stroke = egui::Stroke::new(1.0, AMBER);
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, PAPER);
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, Color32::from_rgb(0x2a, 0x2e, 0x39));
    v.widgets.inactive.bg_fill = RAISED;
    v.widgets.inactive.weak_bg_fill = RAISED;
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, PAPER);
    v.widgets.hovered.bg_fill = Color32::from_rgb(0x32, 0x37, 0x44);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x32, 0x37, 0x44);
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1.5, PAPER);
    v.widgets.active.bg_fill = Color32::from_rgb(0x3d, 0x43, 0x52);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0x3d, 0x43, 0x52);
    v.widgets.active.fg_stroke = egui::Stroke::new(1.5, AMBER);
    ctx.set_visuals(v);
}

/// Small painted icon for a list row: 0 = folder, 1 = video, 2 = other file.
fn file_icon(ui: &mut egui::Ui, kind: u8) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 14.0), egui::Sense::hover());
    let p = ui.painter();
    match kind {
        0 => {
            p.rect_filled(egui::Rect::from_min_size(rect.min + egui::vec2(0.0, 1.0), egui::vec2(8.0, 4.0)), 1.0, AMBER);
            p.rect_filled(egui::Rect::from_min_max(rect.min + egui::vec2(0.0, 3.0), rect.max), 2.0, AMBER);
        }
        1 => {
            p.rect_filled(rect, 3.0, RAISED);
            p.rect_stroke(rect, 3.0, egui::Stroke::new(1.0, AMBER), egui::StrokeKind::Inside);
            let m = rect.center();
            let pts = vec![m + egui::vec2(-2.5, -3.5), m + egui::vec2(-2.5, 3.5), m + egui::vec2(4.0, 0.0)];
            p.add(egui::Shape::convex_polygon(pts, AMBER, egui::Stroke::NONE));
        }
        _ => {
            p.rect_filled(egui::Rect::from_min_max(rect.min + egui::vec2(3.0, 0.0), rect.max - egui::vec2(3.0, 0.0)), 1.5, DIM);
        }
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("--selftest") {
        selftest::run(args.get(2).map(|s| s.as_str()).unwrap_or("foyer-selftest.txt"));
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--mpv-check") {
        let out = args.get(2).map(|s| s.as_str()).unwrap_or("foyer-mpv-check.txt");
        let (report, ok) = mpvlib::self_check();
        let _ = std::fs::write(out, format!("{}result: {}\n", report, if ok { "PASS" } else { "FAIL" }));
        std::process::exit(if ok { 0 } else { 1 });
    }
    let icon = egui::IconData { rgba: include_bytes!("../assets/icon128.rgba").to_vec(), width: 128, height: 128 };
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 700.0])
            .with_min_inner_size([760.0, 500.0])
            .with_title("Foyer - Asmit Labs")
            .with_icon(Arc::new(icon)),
        ..Default::default()
    };
    eframe::run_native("Foyer", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

#[cfg(test)]
mod tests {
    use super::natural_cmp;

    #[test]
    fn episodes_sort_in_order() {
        let mut v = vec!["Show S01E10.mkv", "Show S01E2.mkv", "show s01e01.mkv", "Show S01E02b.mkv"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["show s01e01.mkv", "Show S01E2.mkv", "Show S01E02b.mkv", "Show S01E10.mkv"]);
    }
}
