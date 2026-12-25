//! HDR mode: a second playback path where libmpv draws with Direct3D 11 (vo=gpu-next) into a child window it makes
//! inside Foyer's own window, so it can switch the Windows display into HDR and hand it PQ / HLG video untouched.
//! egui cannot paint over that child window, so the controls are drawn by mpv itself with `assets/player.lua`, styled
//! like Foyer's built-in player. See docs/HDR.md.

use crate::mpvlib::{self, Api, Handle};
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------------------------------------------
// Pure decisions (unit tested)

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HdrMode {
    /// Use the HDR window only for HDR videos while Windows has HDR switched on (default).
    Auto,
    /// Always play in the HDR (mpv) window.
    Always,
    /// Never: always use the built-in player.
    Off,
}

impl HdrMode {
    pub fn parse(s: &str) -> HdrMode {
        match s.trim().to_lowercase().as_str() {
            "always" | "on" => HdrMode::Always,
            "off" | "never" | "sdr" => HdrMode::Off,
            _ => HdrMode::Auto,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            HdrMode::Auto => "auto",
            HdrMode::Always => "always",
            HdrMode::Off => "off",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            HdrMode::Auto => "Auto (HDR player for HDR videos)",
            HdrMode::Always => "Always use the HDR player",
            HdrMode::Off => "Never (SDR player only)",
        }
    }
}

/// True for HDR10 / HDR10+ / Dolby Vision base layers (PQ) and HLG, using the names mpv reports in
/// `video-params/gamma`.
pub fn is_hdr_gamma(gamma: &str) -> bool {
    matches!(gamma.trim().to_lowercase().as_str(), "pq" | "hlg" | "st2084" | "arib-std-b67")
}

/// Whether the video stream as a whole is HDR (wide gamut plus an HDR transfer curve).
pub fn is_hdr_video(primaries: &str, gamma: &str) -> bool {
    let p = primaries.trim().to_lowercase();
    is_hdr_gamma(gamma) && !matches!(p.as_str(), "bt.709" | "bt.601-525" | "bt.601-625" | "bt.470m")
}

/// In Auto mode: leave the built-in SDR player for the HDR window only when both the video and the display are HDR.
pub fn should_switch_to_hdr(mode: HdrMode, video_hdr: bool, display_hdr: bool) -> bool {
    mode == HdrMode::Auto && video_hdr && display_hdr
}

/// Whether a play request starts in the HDR window right away (no probing of the video first).
pub fn starts_in_hdr_window(mode: HdrMode) -> bool {
    mode == HdrMode::Always
}

/// Reads DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2: active color mode 2 means HDR is on.
pub fn color_info2_is_hdr(active_mode: u32) -> bool {
    active_mode == 2
}

/// Reads DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO (older Windows): "advanced color enabled" and not force-disabled.
pub fn color_info1_is_hdr(value: u32) -> bool {
    value & 0x2 != 0 && value & 0x8 == 0
}

pub struct Opt {
    pub name: &'static str,
    pub value: String,
    /// A build of libmpv that rejects a required option cannot do HDR mode at all.
    pub required: bool,
}

fn opt(name: &'static str, value: &str, required: bool) -> Opt {
    Opt { name, value: value.to_string(), required }
}

/// Options for the HDR player. `display_hdr` decides whether mpv is asked to switch the swap chain to an HDR color
/// space (`target-colorspace-hint`); on an SDR display mpv tone-maps to SDR itself. `embed` is set when mpv draws
/// inside Foyer's window (the normal case): Foyer's script then draws the controls instead of mpv's own OSC.
pub fn hdr_options(display_hdr: bool, embed: Option<&Embed>) -> Vec<Opt> {
    let mut v = vec![
        opt("vo", "gpu-next", true),
        opt("gpu-api", "d3d11", true),
        opt("gpu-context", "d3d11", true),
        opt("target-colorspace-hint", if display_hdr { "yes" } else { "no" }, true),
        opt("hdr-compute-peak", "auto", false),
        opt("tone-mapping", "auto", false),
        opt("hwdec", "d3d11va,d3d11va-copy", false),
        opt("osd-level", "1", false),
        opt("osd-bar", "no", false),
        opt("input-default-bindings", "yes", false),
        opt("input-vo-keyboard", "yes", false),
        opt("force-window", "immediate", false),
    ];
    match embed {
        Some(e) => {
            v.push(opt("wid", &e.wid.to_string(), true));
            v.push(opt("osc", "no", false));
            v.push(opt("load-scripts", "no", false));
            v.push(opt("scripts", &e.script, false));
            v.push(opt("cursor-autohide", "3000", false));
            // Stay on the last frame at the end of each episode: the controls count down to the next one.
            v.push(opt("keep-open", "always", false));
            if !e.fonts_dir.is_empty() {
                v.push(opt("osd-fonts-dir", &e.fonts_dir, false));
                v.push(opt("osd-font", "Space Grotesk", false));
            }
        }
        None => {
            v.push(opt("osc", "yes", false));
            v.push(opt("load-scripts", "yes", false));
            v.push(opt("title", "${?media-title:${media-title}}${!media-title:Foyer} - Foyer (HDR)", false));
            v.push(opt("autofit-larger", "90%x90%", false));
        }
    }
    v
}

/// Where mpv draws when it plays inside Foyer: the parent window and the files the controls need.
pub struct Embed {
    /// Foyer's window handle (HWND) as a number, for mpv's `wid`.
    pub wid: i64,
    /// Path of Foyer's controls script on disk.
    pub script: String,
    /// Folder holding Space Grotesk, so the controls use Foyer's font (empty: mpv's default font).
    pub fonts_dir: String,
}

const SCRIPT: &str = include_str!("../assets/player.lua");
const FONT: &[u8] = include_bytes!("../assets/SpaceGrotesk-Variable.ttf");

/// Writes the controls script and the font next to the config (only when they changed) and returns the embed setup.
pub fn embed_for(wid: i64) -> Result<Embed, String> {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    let dir = std::path::Path::new(&base).join("foyer").join("player");
    let fonts = dir.join("fonts");
    std::fs::create_dir_all(&fonts).map_err(|e| format!("could not prepare the player controls ({})", e))?;
    let script = dir.join("foyer-controls.lua");
    write_if_changed(&script, SCRIPT.as_bytes())?;
    let font = fonts.join("SpaceGrotesk-Variable.ttf");
    let fonts_dir = if write_if_changed(&font, FONT).is_ok() { fonts.to_string_lossy().into_owned() } else { String::new() };
    Ok(Embed { wid, script: script.to_string_lossy().into_owned(), fonts_dir })
}

fn write_if_changed(p: &std::path::Path, data: &[u8]) -> Result<(), String> {
    if std::fs::read(p).map(|d| d == data).unwrap_or(false) {
        return Ok(());
    }
    std::fs::write(p, data).map_err(|e| format!("could not write {} ({})", p.display(), e))
}

/// Applies the options to a not yet initialised mpv. Returns the names of rejected options and whether a required one
/// was among them.
pub fn apply_options(api: &Api, h: Handle, opts: &[Opt]) -> (Vec<&'static str>, bool) {
    let mut rejected = vec![];
    let mut fatal = false;
    for o in opts {
        if !api.option(h, o.name, &o.value) {
            if o.name == "hwdec" && api.option(h, "hwdec", "auto-safe") {
                continue;
            }
            rejected.push(o.name);
            fatal |= o.required;
        }
    }
    (rejected, fatal)
}

/// Keys that Foyer sets on top of mpv's defaults so the HDR player answers like the built-in one: subtitle size,
/// previous / next episode, volume on the arrows, and full screen and Info through Foyer (mpv cannot make a window it
/// does not own full screen).
const KEYBINDS: [(&str, &str); 13] = [
    ("[", "add sub-scale -0.1"),
    ("]", "add sub-scale 0.1"),
    ("PGUP", "playlist-prev"),
    ("PGDWN", "playlist-next"),
    ("p", "playlist-prev"),
    ("n", "playlist-next"),
    ("UP", "add volume 5"),
    ("DOWN", "add volume -5"),
    ("f", "script-message foyer-fullscreen"),
    ("MBTN_LEFT_DBL", "script-message foyer-fullscreen"),
    ("ESC", "script-message foyer-escape"),
    ("i", "script-message foyer-info"),
    ("Q", "quit"),
];

/// Builds the playlist commands: the current item first, later ones appended, earlier ones inserted before it.
/// Each item is (url, mpv per-file options). Returns the commands as owned strings so the order can be tested.
pub fn playlist_commands(items: &[(String, String)], pos: usize) -> Vec<Vec<String>> {
    use crate::player::loadfile_args;
    if items.is_empty() {
        return vec![];
    }
    let pos = pos.min(items.len() - 1);
    let mut out = vec![loadfile_args(&items[pos].0, "replace", -1, &items[pos].1)];
    for (u, o) in &items[pos + 1..] {
        out.push(loadfile_args(u, "append", -1, o));
    }
    for (i, (u, o)) in items[..pos].iter().enumerate() {
        let mut c = vec!["loadfile".to_string(), u.clone(), "insert-at".to_string(), i.to_string()];
        if !o.is_empty() {
            c.push(o.clone());
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Does Windows have HDR switched on?

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    #[repr(C)]
    struct Header {
        ty: u32,
        size: u32,
        adapter_low: u32,
        adapter_high: i32,
        id: u32,
    }

    #[repr(C)]
    struct ColorInfo1 {
        header: Header,
        value: u32,
        encoding: u32,
        bits: u32,
    }

    #[repr(C)]
    struct ColorInfo2 {
        header: Header,
        value: u32,
        encoding: u32,
        bits: u32,
        active_mode: u32,
    }

    // DISPLAYCONFIG_PATH_INFO is 72 bytes (18 u32), DISPLAYCONFIG_MODE_INFO is 64 bytes with 8-byte alignment.
    type PathInfo = [u32; 18];
    type ModeInfo = [u64; 8];

    #[link(name = "user32")]
    extern "system" {
        fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
        fn QueryDisplayConfig(flags: u32, paths: *mut u32, path_arr: *mut PathInfo, modes: *mut u32, mode_arr: *mut ModeInfo, topology: *mut c_void) -> i32;
        fn DisplayConfigGetDeviceInfo(header: *mut Header) -> i32;
    }

    const QDC_ONLY_ACTIVE_PATHS: u32 = 2;
    const GET_ADVANCED_COLOR_INFO: u32 = 9;
    const GET_ADVANCED_COLOR_INFO_2: u32 = 15;

    /// True when at least one active display currently has HDR switched on in Windows.
    pub fn any_display_hdr() -> bool {
        unsafe {
            let (mut np, mut nm) = (0u32, 0u32);
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != 0 || np == 0 {
                return false;
            }
            let mut paths: Vec<PathInfo> = vec![[0; 18]; np as usize];
            let mut modes: Vec<ModeInfo> = vec![[0; 8]; nm.max(1) as usize];
            if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), std::ptr::null_mut()) != 0 {
                return false;
            }
            for p in paths.iter().take(np as usize) {
                // targetInfo starts at byte 20: adapterId (LUID, 8 bytes) then the target id.
                let (low, high, id) = (p[5], p[6] as i32, p[7]);
                let mut c2 = ColorInfo2 {
                    header: Header { ty: GET_ADVANCED_COLOR_INFO_2, size: std::mem::size_of::<ColorInfo2>() as u32, adapter_low: low, adapter_high: high, id },
                    value: 0,
                    encoding: 0,
                    bits: 0,
                    active_mode: 0,
                };
                if DisplayConfigGetDeviceInfo(&mut c2.header) == 0 {
                    if super::color_info2_is_hdr(c2.active_mode) {
                        return true;
                    }
                    continue;
                }
                let mut c1 = ColorInfo1 {
                    header: Header { ty: GET_ADVANCED_COLOR_INFO, size: std::mem::size_of::<ColorInfo1>() as u32, adapter_low: low, adapter_high: high, id },
                    value: 0,
                    encoding: 0,
                    bits: 0,
                };
                if DisplayConfigGetDeviceInfo(&mut c1.header) == 0 && super::color_info1_is_hdr(c1.value) {
                    return true;
                }
            }
            false
        }
    }
}

/// Whether Windows reports HDR switched on for any active display.
pub fn display_hdr_enabled() -> bool {
    #[cfg(windows)]
    {
        win::any_display_hdr()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Keeping mpv's child window filling Foyer's window

#[cfg(windows)]
mod child {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Default, PartialEq, Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn FindWindowExW(parent: isize, after: isize, class: *const u16, title: *const u16) -> isize;
        fn GetClientRect(w: isize, r: *mut Rect) -> i32;
        fn GetWindowRect(w: isize, r: *mut Rect) -> i32;
        fn SetWindowPos(w: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
        fn SetFocus(w: isize) -> isize;
        fn GetWindowLongPtrW(w: isize, index: i32) -> isize;
        fn SetWindowLongPtrW(w: isize, index: i32, v: isize) -> isize;
    }
    #[allow(dead_code)]
    type Unused = *mut c_void;

    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const GWL_STYLE: i32 = -16;
    const WS_CLIPCHILDREN: isize = 0x0200_0000;

    /// mpv registers its window class as "mpv" and makes one child window inside `wid`.
    pub fn find(parent: isize) -> Option<isize> {
        let class: Vec<u16> = "mpv\0".encode_utf16().collect();
        let w = unsafe { FindWindowExW(parent, 0, class.as_ptr(), std::ptr::null()) };
        if w == 0 {
            None
        } else {
            Some(w)
        }
    }

    /// Sizes mpv's window to Foyer's client area. Returns false when it was already right.
    pub fn fit(parent: isize, w: isize) -> bool {
        unsafe {
            let (mut pr, mut cr) = (Rect::default(), Rect::default());
            if GetClientRect(parent, &mut pr) == 0 || GetWindowRect(w, &mut cr) == 0 {
                return false;
            }
            let (pw, ph) = (pr.right - pr.left, pr.bottom - pr.top);
            if cr.right - cr.left == pw && cr.bottom - cr.top == ph {
                return false;
            }
            SetWindowPos(w, 0, 0, 0, pw, ph, SWP_NOZORDER | SWP_NOACTIVATE);
            true
        }
    }

    pub fn focus(w: isize) {
        unsafe {
            SetFocus(w);
        }
    }

    /// Keeps Foyer's own OpenGL drawing out of the area mpv's window covers.
    pub fn clip_children(parent: isize) {
        unsafe {
            let st = GetWindowLongPtrW(parent, GWL_STYLE);
            if st & WS_CLIPCHILDREN == 0 {
                SetWindowLongPtrW(parent, GWL_STYLE, st | WS_CLIPCHILDREN);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The HDR player

pub enum HdrMsg {
    /// The player was closed (Back, Q, or the video could not continue).
    Closed,
    /// HDR output did not come up; the app falls back to the built-in player at `pos` seconds.
    Failed(String),
    /// Full screen asked for (F, double-click or the button): Foyer's window has to change, not mpv's.
    ToggleFullscreen,
    /// Esc: leaves full screen.
    Escape,
    /// The user picked an audio or subtitle track: the languages playing now (subtitles off is "no").
    Picked(String, String),
    /// Find subtitles online; pick result n; close the search.
    Find,
    FindPick(usize),
    FindClose,
}

#[derive(Default)]
struct Shared {
    pos: f64,
    dur: f64,
    /// Playlist index of the video playing now.
    index: i64,
    volume: Option<f64>,
    sub_scale: Option<f64>,
    /// Videos that played to the end since the last call to `take_finished`: (playlist index, really watched).
    finished: Vec<(i64, bool)>,
    /// Seconds actually played of the current video, and where it started (for delete after watching).
    played: f64,
    file_start: f64,
    /// Properties the app wants set and commands it wants run; the worker applies them (the mpv handle belongs to it).
    sets: Vec<(String, String)>,
    cmds: Vec<Vec<String>>,
}

pub struct HdrPlayer {
    rx: Receiver<HdrMsg>,
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
    /// Foyer's window when mpv draws inside it.
    parent: Option<isize>,
    child: Option<isize>,
    last_volume: f64,
    last_sub_scale: f64,
}

impl HdrPlayer {
    /// Starts playing `urls[pos]` (the rest of the folder is queued for next / previous episode), inside `parent`
    /// (Foyer's window) when given. `start_secs` resumes inside the first video.
    pub fn new(ctx: &egui::Context, parent: Option<isize>, urls: &[(String, String)], pos: usize, volume: f64, sub_scale: f64, start_secs: f64) -> Result<HdrPlayer, String> {
        if urls.is_empty() {
            return Err("nothing to play".into());
        }
        let embed = match parent {
            Some(p) => Some(embed_for(p as i64)?),
            None => None,
        };
        let api = mpvlib::api()?;
        let h = api.create()?;
        mpvlib::base_options(api, h);
        let display_hdr = display_hdr_enabled();
        let (rejected, fatal) = apply_options(api, h, &hdr_options(display_hdr, embed.as_ref()));
        if fatal {
            api.destroy(h);
            return Err(format!("this libmpv build lacks HDR video output options: {}", rejected.join(", ")));
        }
        #[cfg(windows)]
        if let Some(p) = parent {
            child::clip_children(p);
        }
        if let Err(e) = api.initialize(h) {
            api.destroy(h);
            return Err(e);
        }
        api.log_messages(h, "error");
        let volume = volume.clamp(0.0, 130.0);
        let sub_scale = sub_scale.clamp(0.3, 4.0);
        api.set(h, "volume", &format!("{}", volume));
        api.set(h, "sub-scale", &format!("{}", sub_scale));
        api.set(h, "user-data/foyer/fullscreen", "no");
        for (k, cmd) in KEYBINDS {
            let _ = api.command(h, &["keybind", k, cmd]);
        }
        for cmd in playlist_commands(urls, pos) {
            let refs: Vec<&str> = cmd.iter().map(|s| s.as_str()).collect();
            if let Err(e) = api.command(h, &refs) {
                // Only the first command is essential; queueing the neighbours is a convenience.
                if cmd[2] == "replace" {
                    api.destroy(h);
                    return Err(format!("mpv could not open the video: {}", e));
                }
            }
        }
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(Shared { pos: start_secs, index: pos as i64, ..Default::default() }));
        let (stop2, shared2, ctx2, hv) = (stop.clone(), shared.clone(), ctx.clone(), h as usize);
        std::thread::spawn(move || run(api, hv as Handle, tx, ctx2, stop2, shared2, start_secs, display_hdr));
        Ok(HdrPlayer { rx, stop, shared, parent, child: None, last_volume: volume, last_sub_scale: sub_scale })
    }

    /// Returns a message when something happened since the last call. Also keeps mpv's window filling Foyer's.
    pub fn poll(&mut self) -> Option<HdrMsg> {
        if let Ok(s) = self.shared.lock() {
            if let Some(v) = s.volume {
                self.last_volume = v;
            }
            if let Some(v) = s.sub_scale {
                self.last_sub_scale = v;
            }
        }
        #[cfg(windows)]
        if let Some(p) = self.parent {
            match self.child {
                None => {
                    if let Some(c) = child::find(p) {
                        self.child = Some(c);
                        child::fit(p, c);
                        child::focus(c);
                    }
                }
                Some(c) => {
                    child::fit(p, c);
                }
            }
        }
        self.rx.try_recv().ok()
    }

    /// Whether mpv's window is up inside Foyer's (until then Foyer shows its own "Opening..." screen).
    pub fn shown(&self) -> bool {
        self.child.is_some()
    }

    /// Gives mpv's window the keyboard again, after Foyer's window was activated.
    pub fn focus(&self) {
        #[cfg(windows)]
        if let Some(c) = self.child {
            child::focus(c);
        }
    }

    pub fn volume(&self) -> f64 {
        self.last_volume
    }

    pub fn sub_scale(&self) -> f64 {
        self.last_sub_scale
    }

    pub fn position(&self) -> f64 {
        self.shared.lock().map(|s| s.pos).unwrap_or(0.0)
    }

    /// (playlist index, position, duration) of the video playing now, once its length is known.
    pub fn progress(&self) -> Option<(usize, f64, f64)> {
        let s = self.shared.lock().ok()?;
        if s.dur > 0.0 && s.index >= 0 {
            Some((s.index as usize, s.pos, s.dur))
        } else {
            None
        }
    }

    /// Playlist index of the video playing now.
    pub fn index(&self) -> usize {
        self.shared.lock().map(|s| s.index.max(0) as usize).unwrap_or(0)
    }

    /// The videos that played to the end since the last call: (playlist index, really watched, not skipped through).
    pub fn take_finished(&self) -> Vec<(usize, bool)> {
        self.shared.lock().map(|mut s| s.finished.drain(..).filter(|i| i.0 >= 0).map(|(i, w)| (i as usize, w)).collect()).unwrap_or_default()
    }

    /// Whether the video playing now has been watched to (near) its end for real.
    pub fn really_watched_now(&self) -> bool {
        self.shared.lock().map(|s| crate::downloads::really_watched(s.pos, s.dur, s.file_start, s.played, false)).unwrap_or(false)
    }

    /// Sets an mpv property from the app's thread (applied by the worker shortly after).
    pub fn set(&self, name: &str, value: &str) {
        if let Ok(mut s) = self.shared.lock() {
            s.sets.push((name.to_string(), value.to_string()));
        }
    }

    /// Runs an mpv command from the app's thread (shortly after, on the worker).
    pub fn command(&self, args: &[&str]) {
        if let Ok(mut s) = self.shared.lock() {
            s.cmds.push(args.iter().map(|a| a.to_string()).collect());
        }
    }

    /// Asks mpv to stop; the worker thread destroys the player (and its window) when it has shut down.
    pub fn close(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for HdrPlayer {
    fn drop(&mut self) {
        self.close();
    }
}

/// The labels the controls show for the selected audio and subtitle tracks.
fn track_labels(api: &Api, h: Handle) -> (String, String) {
    let n = api.get_i64(h, "track-list/count").unwrap_or(0).clamp(0, 200);
    let (mut a, mut s) = (String::new(), String::new());
    for i in 0..n {
        let p = |k: &str| api.get_string(h, &format!("track-list/{}/{}", i, k)).unwrap_or_default();
        if let Some(t) = crate::player::parse_track(&p("type"), &p("id"), &p("lang"), &p("title"), &p("codec"), &p("selected")) {
            if t.selected {
                if t.kind == crate::player::Kind::Audio {
                    a = crate::player::track_label(&t);
                } else {
                    s = crate::player::track_label(&t);
                }
            }
        }
    }
    (a, s)
}

/// Worker: owns the mpv handle until it has shut down, then destroys it. Never touches egui state directly.
fn run(api: &'static Api, h: Handle, tx: Sender<HdrMsg>, ctx: egui::Context, stop: Arc<AtomicBool>, shared: Arc<Mutex<Shared>>, start_secs: f64, display_hdr: bool) {
    let mut need_seek = start_secs > 1.0;
    let mut loaded_at: Option<Instant> = None;
    let mut ever_loaded = false;
    let mut vo_checked = false;
    let mut quit_sent = false;
    let mut reported = false;
    let mut last_log = String::new();
    let mut last_poll = Instant::now() - Duration::from_secs(1);
    let mut labels = (String::from("-"), String::from("-"));
    let mut playing: i64 = -1;
    let mut eof_marked: i64 = -1;
    let mut info = crate::mediainfo::Info::default();
    let mut info_at = Instant::now();
    let wake = |c: &egui::Context| c.request_repaint();
    loop {
        let ev = api.wait_event(h, 0.1);
        if !ev.is_null() {
            let (id, data) = unsafe { ((*ev).event_id, (*ev).data) };
            match id {
                mpvlib::EVENT_SHUTDOWN => {
                    if !reported {
                        let _ = tx.send(HdrMsg::Closed);
                    }
                    break;
                }
                mpvlib::EVENT_FILE_LOADED => {
                    ever_loaded = true;
                    loaded_at = Some(Instant::now());
                    vo_checked = false;
                    playing = api.get_i64(h, "playlist-playing-pos").unwrap_or(-1);
                    if let Ok(mut s) = shared.lock() {
                        s.index = playing;
                        s.dur = 0.0;
                        s.played = 0.0;
                        s.file_start = if need_seek { start_secs } else { 0.0 };
                        s.pos = s.file_start;
                    }
                    if need_seek {
                        need_seek = false;
                        let _ = api.command(h, &["seek", &format!("{:.3}", start_secs), "absolute"]);
                    }
                }
                mpvlib::EVENT_CLIENT_MESSAGE => {
                    if !data.is_null() {
                        let words = unsafe { &*(data as *const mpvlib::EventClientMessage) }.words();
                        let m = match words.first().map(|w| w.as_str()) {
                            Some("foyer-fullscreen") => Some(HdrMsg::ToggleFullscreen),
                            Some("foyer-escape") => Some(HdrMsg::Escape),
                            Some("foyer-find") => Some(HdrMsg::Find),
                            Some("foyer-find-close") => Some(HdrMsg::FindClose),
                            Some("foyer-find-pick") => words.get(1).and_then(|n| n.parse().ok()).map(HdrMsg::FindPick),
                            Some("foyer-picked") => {
                                let a = api.get_string(h, "current-tracks/audio/lang").unwrap_or_default();
                                let s = if api.get_string(h, "current-tracks/sub/id").is_none() { "no".to_string() } else { api.get_string(h, "current-tracks/sub/lang").unwrap_or_default() };
                                Some(HdrMsg::Picked(a, s))
                            }
                            _ => None,
                        };
                        if let Some(m) = m {
                            let _ = tx.send(m);
                            wake(&ctx);
                        }
                    }
                }
                mpvlib::EVENT_LOG_MESSAGE => {
                    if !data.is_null() {
                        let m = unsafe { &*(data as *const mpvlib::EventLogMessage) };
                        let t = unsafe { mpvlib::cstr_to_string(m.text) };
                        if !t.is_empty() {
                            last_log = t;
                        }
                    }
                }
                mpvlib::EVENT_END_FILE => {
                    if !data.is_null() {
                        let e = unsafe { &*(data as *const mpvlib::EventEndFile) };
                        if e.reason == mpvlib::END_REASON_EOF && eof_marked != playing {
                            eof_marked = playing;
                            if let Ok(mut s) = shared.lock() {
                                let w = crate::downloads::really_watched(s.dur, s.dur, s.file_start, s.played, true);
                                s.finished.push((playing, w));
                            }
                        }
                        if e.reason == mpvlib::END_REASON_ERROR && !ever_loaded && !reported {
                            let mut m = api.err(e.error);
                            if !last_log.is_empty() {
                                m = format!("{} ({})", m, last_log);
                            }
                            reported = true;
                            let _ = tx.send(HdrMsg::Failed(m));
                            wake(&ctx);
                        }
                    }
                }
                _ => {}
            }
        }
        if (stop.load(Ordering::SeqCst) || reported) && !quit_sent {
            quit_sent = true;
            let _ = api.command(h, &["quit"]);
        }
        let sets: Vec<(String, String)> = shared.lock().map(|mut s| s.sets.drain(..).collect()).unwrap_or_default();
        for (k, v) in sets {
            api.set(h, &k, &v);
        }
        let cmds: Vec<Vec<String>> = shared.lock().map(|mut s| s.cmds.drain(..).collect()).unwrap_or_default();
        for c in cmds {
            let refs: Vec<&str> = c.iter().map(|s| s.as_str()).collect();
            let _ = api.command(h, &refs);
        }
        if last_poll.elapsed() >= Duration::from_millis(400) {
            last_poll = Instant::now();
            if let Ok(mut s) = shared.lock() {
                if let Some(p) = api.get_f64(h, "time-pos") {
                    let step = p - s.pos;
                    if step > 0.0 && step < 3.0 && !api.get_flag(h, "pause").unwrap_or(true) {
                        s.played += step;
                    }
                    s.pos = p;
                }
                if let Some(d) = api.get_f64(h, "duration") {
                    s.dur = d;
                }
                s.volume = api.get_f64(h, "volume").or(s.volume);
                s.sub_scale = api.get_f64(h, "sub-scale").or(s.sub_scale);
            }
            // With keep-open=always the end of a file shows as eof-reached rather than an end-file event.
            if playing >= 0 && eof_marked != playing && api.get_flag(h, "eof-reached").unwrap_or(false) {
                eof_marked = playing;
                if let Ok(mut s) = shared.lock() {
                    let w = crate::downloads::really_watched(s.dur, s.dur, s.file_start, s.played, true);
                    s.finished.push((playing, w));
                }
            }
            let l = track_labels(api, h);
            if l != labels {
                api.set(h, "user-data/foyer/audio", &l.0);
                api.set(h, "user-data/foyer/sub", &l.1);
                labels = l;
            }
            if ever_loaded && info_at.elapsed() >= Duration::from_secs(1) {
                info_at = Instant::now();
                let i = crate::mediainfo::gather(&|k| api.get_string(h, k), true, display_hdr);
                if i != info {
                    api.set(h, "user-data/foyer/info", &i.text());
                    api.set(h, "user-data/foyer/badge", &i.badge);
                    info = i;
                }
            }
            // The video output can fail to start (no Direct3D 11 / driver problem): mpv then plays the sound only.
            if let Some(t) = loaded_at {
                if !vo_checked && !reported {
                    if api.get_flag(h, "vo-configured").unwrap_or(false) {
                        vo_checked = true;
                    } else if t.elapsed() > Duration::from_secs(20) {
                        vo_checked = true;
                        let has_video = api.get_string(h, "vid").map(|v| v != "no" && !v.is_empty()).unwrap_or(false);
                        if has_video {
                            reported = true;
                            let m = if last_log.is_empty() { "the video output did not start".to_string() } else { last_log.clone() };
                            let _ = tx.send(HdrMsg::Failed(m));
                            wake(&ctx);
                        }
                    }
                }
            }
            wake(&ctx);
        }
    }
    api.destroy(h);
    wake(&ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_parsing_round_trips() {
        for m in [HdrMode::Auto, HdrMode::Always, HdrMode::Off] {
            assert_eq!(HdrMode::parse(m.key()), m);
        }
        assert_eq!(HdrMode::parse(""), HdrMode::Auto);
        assert_eq!(HdrMode::parse("garbage"), HdrMode::Auto);
        assert_eq!(HdrMode::parse(" ALWAYS "), HdrMode::Always);
    }

    #[test]
    fn detects_hdr_streams() {
        assert!(is_hdr_video("bt.2020", "pq"));
        assert!(is_hdr_video("bt.2020", "hlg"));
        assert!(is_hdr_video("display-p3", "pq"));
        assert!(!is_hdr_video("bt.709", "bt.1886"));
        assert!(!is_hdr_video("bt.2020", "bt.1886"));
        assert!(!is_hdr_video("bt.709", "pq"));
        assert!(!is_hdr_video("", ""));
    }

    #[test]
    fn switch_decision_needs_hdr_video_and_hdr_display() {
        assert!(should_switch_to_hdr(HdrMode::Auto, true, true));
        assert!(!should_switch_to_hdr(HdrMode::Auto, true, false));
        assert!(!should_switch_to_hdr(HdrMode::Auto, false, true));
        assert!(!should_switch_to_hdr(HdrMode::Off, true, true));
        assert!(!should_switch_to_hdr(HdrMode::Always, true, true)); // Always never probes: it starts in the HDR window
        assert!(starts_in_hdr_window(HdrMode::Always));
        assert!(!starts_in_hdr_window(HdrMode::Auto));
        assert!(!starts_in_hdr_window(HdrMode::Off));
    }

    #[test]
    fn windows_color_info_bits() {
        assert!(color_info2_is_hdr(2));
        assert!(!color_info2_is_hdr(1));
        assert!(!color_info2_is_hdr(0));
        assert!(color_info1_is_hdr(0b0011));
        assert!(!color_info1_is_hdr(0b0001));
        assert!(!color_info1_is_hdr(0b1010)); // force-disabled
    }

    #[test]
    fn option_building() {
        let e = Embed { wid: 42, script: "c.lua".into(), fonts_dir: String::new() };
        let on = hdr_options(true, Some(&e));
        let get = |v: &[Opt], n: &str| v.iter().find(|o| o.name == n).map(|o| o.value.clone());
        assert_eq!(get(&on, "vo").as_deref(), Some("gpu-next"));
        assert_eq!(get(&on, "gpu-context").as_deref(), Some("d3d11"));
        assert_eq!(get(&on, "target-colorspace-hint").as_deref(), Some("yes"));
        assert_eq!(get(&on, "osc").as_deref(), Some("no"));
        assert_eq!(get(&on, "wid").as_deref(), Some("42"));
        assert_eq!(get(&on, "scripts").as_deref(), Some("c.lua"));
        assert!(get(&on, "osd-font").is_none());
        let own = hdr_options(true, None);
        assert_eq!(get(&own, "osc").as_deref(), Some("yes"));
        assert!(get(&own, "wid").is_none());
        let off = hdr_options(false, None);
        assert_eq!(get(&off, "target-colorspace-hint").as_deref(), Some("no"));
        assert!(on.iter().filter(|o| o.required).count() >= 4);
        let mut names: Vec<_> = on.iter().map(|o| o.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), on.len());
    }

    #[test]
    fn playlist_order() {
        let urls: Vec<(String, String)> = ["a", "b", "c", "d"].iter().map(|s| (s.to_string(), String::new())).collect();
        let c = playlist_commands(&urls, 2);
        assert_eq!(c[0], vec!["loadfile", "c", "replace"]);
        assert_eq!(c[1], vec!["loadfile", "d", "append"]);
        assert_eq!(c[2], vec!["loadfile", "a", "insert-at", "0"]);
        assert_eq!(c[3], vec!["loadfile", "b", "insert-at", "1"]);
        assert_eq!(c.len(), 4);
        assert_eq!(playlist_commands(&urls, 99)[0][1], "d");
        let with: Vec<(String, String)> = vec![("a".into(), "alang=jpn".into()), ("b".into(), "alang=jpn".into())];
        let c = playlist_commands(&with, 1);
        assert_eq!(c[0], vec!["loadfile", "b", "replace", "-1", "alang=jpn"]);
        assert_eq!(c[1], vec!["loadfile", "a", "insert-at", "0", "alang=jpn"]);
        assert!(playlist_commands(&[], 0).is_empty());
        assert_eq!(playlist_commands(&urls[..1], 0).len(), 1);
    }
}
