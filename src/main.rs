#![windows_subsystem = "windows"]

mod auth;
mod drive;
mod proxy;
mod selftest;

use eframe::egui;
use egui::{Color32, RichText};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::process::Command;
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

#[derive(Serialize, Deserialize, Default, Clone)]
struct Config {
    #[serde(default)]
    libraries: Vec<(String, String)>,
    #[serde(default)]
    player: String,
    #[serde(default)]
    custom_player: String,
    #[serde(default)]
    email: String,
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
                                }
                                false
                            }
                        }
                    }
                    None => false,
                };
                let _ = tx.send(Msg::Boot(ok));
                ctx.request_repaint();
            });
        }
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
        }
    }

    fn cur_key(&self) -> String {
        self.path.last().map(|p| p.0.clone()).unwrap_or_else(|| "home".to_string())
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
        auth::secret_del("google");
        self.google.set_refresh(None);
        self.cache.clear();
        self.errors.clear();
        self.loading.clear();
        self.path.clear();
        self.note.clear();
        self.stage = Stage::SignedOut;
    }

    fn pump(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Boot(ok) => self.stage = if ok { Stage::Ready } else { Stage::SignedOut },
                Msg::SignedIn(r) => {
                    self.busy = false;
                    match r {
                        Ok(email) => {
                            if !email.is_empty() {
                                self.cfg.email = email;
                                save_config(&self.cfg);
                            }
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
    }

    fn players(&self) -> Vec<(String, String)> {
        let mut p = detect_players();
        let c = self.cfg.custom_player.trim();
        if !c.is_empty() {
            p.push(("Custom".to_string(), c.to_string()));
        }
        p
    }

    fn play(&mut self, item: &drive::Item, which: Option<(String, String)>) {
        let list = self.players();
        let (pname, exe) = match which {
            Some(w) => w,
            None => list.iter().find(|p| p.0 == self.cfg.player).or(list.first()).cloned().unwrap_or(("mpv".into(), find_mpv())),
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
        let url = self.proxy.as_ref().map(|p| p.url(&item.id, &item.name)).unwrap_or_default();
        let mut cmd = Command::new(&exe);
        if pname == "mpv" {
            cmd.arg(format!("--force-media-title={}", item.name));
        }
        match cmd.arg(url).spawn() {
            Ok(_) => self.note = format!("Opening in {}: {}", pname, item.name),
            Err(e) => {
                self.note = if pname == "mpv" {
                    format!("Could not start mpv ({}). Install it with: winget install mpv", e)
                } else {
                    format!("Could not start {} ({})", pname, e)
                }
            }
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
        let mut nav: Option<Nav> = None;
        let players = self.players();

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
                ui.separator();
                if ui.link("Home").clicked() {
                    nav = Some(Nav::Trunc(0));
                }
                for i in 0..self.path.len() {
                    ui.label(RichText::new(">").color(DIM));
                    if ui.link(self.path[i].1.clone()).clicked() {
                        nav = Some(Nav::Trunc(i + 1));
                    }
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
                    ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter...").desired_width(160.0));
                });
            });
            ui.add_space(4.0);
        });

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Default player:").color(MUTED));
                let current = if players.iter().any(|p| p.0 == self.cfg.player) { self.cfg.player.clone() } else { "mpv".to_string() };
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
                ui.add(egui::TextEdit::singleline(&mut self.cfg.custom_player).hint_text("optional path").desired_width(260.0));
                if before != self.cfg.custom_player {
                    save_config(&self.cfg);
                }
                ui.label(RichText::new(self.note.clone()).color(MUTED));
            });
            ui.add_space(3.0);
        });

        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(e) = self.errors.get(&key) {
                ui.colored_label(WARN, e);
            }
            let f = self.filter.to_lowercase();
            let rows: Vec<drive::Item> = self
                .cache
                .get(&key)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|i| f.is_empty() || i.name.to_lowercase().contains(&f))
                .collect();
            let at_home = self.path.is_empty();
            let mut play: Option<drive::Item> = None;
            let mut play_with: Option<(drive::Item, (String, String))> = None;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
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
                                ui.selectable_label(sel, it.name.clone())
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
                        r.context_menu(|ui| {
                            if it.is_dir() {
                                if ui.button("Open").clicked() {
                                    nav = Some(Nav::Into(it.id.clone(), it.name.clone()));
                                    ui.close();
                                }
                                if it.id != "root" {
                                    let is_lib = self.cfg.libraries.iter().any(|l| l.0 == it.id);
                                    if is_lib {
                                        if ui.button("Remove from my libraries").clicked() {
                                            nav = Some(Nav::RemoveLibrary(it.id.clone()));
                                            ui.close();
                                        }
                                    } else if ui.button("Use as a library").clicked() {
                                        nav = Some(Nav::AddLibrary(it.id.clone(), it.name.clone()));
                                        ui.close();
                                    }
                                }
                            } else if it.is_video() {
                                for p in &players {
                                    if ui.button(format!("Play in {}", p.0)).clicked() {
                                        play_with = Some((it.clone(), p.clone()));
                                        ui.close();
                                    }
                                }
                            }
                        });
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
            if let Some(it) = play {
                self.play(&it, None);
            }
            if let Some((it, p)) = play_with {
                self.play(&it, Some(p));
            }
        });

        match nav {
            Some(Nav::Up) => {
                self.path.pop();
                self.selected = None;
            }
            Some(Nav::Trunc(n)) => {
                self.path.truncate(n);
                self.selected = None;
            }
            Some(Nav::Into(id, name)) => {
                self.path.push((id, name));
                self.selected = None;
                self.filter.clear();
            }
            Some(Nav::Refresh) => {
                self.cache.remove(&key);
                self.errors.remove(&key);
            }
            Some(Nav::SignOut) => self.sign_out(),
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
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.pump();
        match self.stage {
            Stage::Starting => self.view_starting(ui),
            Stage::SignedOut => self.view_sign_in(ui, &ctx),
            Stage::Ready => self.view_library(ui, &ctx),
        }
    }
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
    let icon = egui::IconData { rgba: include_bytes!("../assets/icon128.rgba").to_vec(), width: 128, height: 128 };
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 640.0])
            .with_min_inner_size([720.0, 480.0])
            .with_title("Foyer - Asmit Labs")
            .with_icon(Arc::new(icon)),
        ..Default::default()
    };
    eframe::run_native("Foyer", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
