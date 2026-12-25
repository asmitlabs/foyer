//! HDR mode: a second playback path where libmpv owns its own native window (vo=gpu-next on Direct3D 11) so it can
//! switch the Windows display into HDR and hand it PQ / HLG video untouched. See docs/HDR.md for why this is a separate
//! window instead of a child of Foyer's OpenGL window.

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
            HdrMode::Auto => "Auto (HDR window for HDR videos)",
            HdrMode::Always => "Always use the HDR window",
            HdrMode::Off => "Never (built-in SDR player)",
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

/// Options for the HDR window. `display_hdr` decides whether mpv is asked to switch the swap chain to an HDR color
/// space (`target-colorspace-hint`); on an SDR display mpv tone-maps to SDR itself.
pub fn hdr_options(display_hdr: bool) -> Vec<Opt> {
    vec![
        opt("vo", "gpu-next", true),
        opt("gpu-api", "d3d11", true),
        opt("gpu-context", "d3d11", true),
        opt("target-colorspace-hint", if display_hdr { "yes" } else { "no" }, true),
        opt("hdr-compute-peak", "auto", false),
        opt("tone-mapping", "auto", false),
        opt("hwdec", "d3d11va,d3d11va-copy", false),
        opt("osc", "yes", false),
        opt("osd-level", "1", false),
        opt("input-default-bindings", "yes", false),
        opt("input-vo-keyboard", "yes", false),
        opt("load-scripts", "yes", false),
        opt("force-window", "immediate", false),
        opt("title", "${?media-title:${media-title}}${!media-title:Foyer} - Foyer (HDR)", false),
        opt("autofit-larger", "90%x90%", false),
    ]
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

/// Keys that Foyer adds on top of mpv's defaults: subtitle size and previous / next episode like the built-in player
/// (mpv's own < and > already move through the playlist, and so do the on-screen buttons).
const KEYBINDS: [(&str, &str); 4] =
    [("[", "add sub-scale -0.1"), ("]", "add sub-scale 0.1"), ("PGUP", "playlist-prev"), ("PGDWN", "playlist-next")];

/// Builds the playlist commands: the current item first, later ones appended, earlier ones inserted before it.
/// Returns (flags-and-url per command) as owned strings so the order can be tested.
pub fn playlist_commands(urls: &[String], pos: usize) -> Vec<Vec<String>> {
    if urls.is_empty() {
        return vec![];
    }
    let pos = pos.min(urls.len() - 1);
    let mut out = vec![vec!["loadfile".to_string(), urls[pos].clone(), "replace".to_string()]];
    for u in &urls[pos + 1..] {
        out.push(vec!["loadfile".to_string(), u.clone(), "append".to_string()]);
    }
    for (i, u) in urls[..pos].iter().enumerate() {
        out.push(vec!["loadfile".to_string(), u.clone(), "insert-at".to_string(), i.to_string()]);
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
// The HDR window player

pub enum HdrMsg {
    /// The user closed the mpv window (or quit with Q).
    Closed,
    /// HDR output did not come up; the app falls back to the built-in player at `pos` seconds.
    Failed(String),
}

#[derive(Default)]
struct Shared {
    pos: f64,
    volume: Option<f64>,
    sub_scale: Option<f64>,
}

pub struct HdrPlayer {
    rx: Receiver<HdrMsg>,
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
    pub title: String,
    pub display_hdr: bool,
    last_volume: f64,
    last_sub_scale: f64,
}

impl HdrPlayer {
    /// Opens the HDR window and starts playing `urls[pos]` (the rest of the folder is queued for next / previous
    /// episode). `start_secs` resumes inside the first video.
    pub fn new(ctx: &egui::Context, urls: &[String], pos: usize, title: &str, volume: f64, sub_scale: f64, start_secs: f64) -> Result<HdrPlayer, String> {
        if urls.is_empty() {
            return Err("nothing to play".into());
        }
        let api = mpvlib::api()?;
        let h = api.create()?;
        mpvlib::base_options(api, h);
        let display_hdr = display_hdr_enabled();
        let (rejected, fatal) = apply_options(api, h, &hdr_options(display_hdr));
        if fatal {
            api.destroy(h);
            return Err(format!("this libmpv build lacks HDR video output options: {}", rejected.join(", ")));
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
        let shared = Arc::new(Mutex::new(Shared { pos: start_secs, ..Default::default() }));
        let (stop2, shared2, ctx2, hv) = (stop.clone(), shared.clone(), ctx.clone(), h as usize);
        std::thread::spawn(move || run(api, hv as Handle, tx, ctx2, stop2, shared2, start_secs));
        Ok(HdrPlayer { rx, stop, shared, title: title.to_string(), display_hdr, last_volume: volume, last_sub_scale: sub_scale })
    }

    /// Returns a message when something happened since the last call.
    pub fn poll(&mut self) -> Option<HdrMsg> {
        if let Ok(s) = self.shared.lock() {
            if let Some(v) = s.volume {
                self.last_volume = v;
            }
            if let Some(v) = s.sub_scale {
                self.last_sub_scale = v;
            }
        }
        self.rx.try_recv().ok()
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

    /// Asks mpv to close its window; the worker thread destroys the player when it has shut down.
    pub fn close(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for HdrPlayer {
    fn drop(&mut self) {
        self.close();
    }
}

/// Worker: owns the mpv handle until the window is gone, then destroys it. Never touches egui state directly.
fn run(api: &'static Api, h: Handle, tx: Sender<HdrMsg>, ctx: egui::Context, stop: Arc<AtomicBool>, shared: Arc<Mutex<Shared>>, start_secs: f64) {
    let mut need_seek = start_secs > 1.0;
    let mut loaded_at: Option<Instant> = None;
    let mut ever_loaded = false;
    let mut vo_checked = false;
    let mut quit_sent = false;
    let mut reported = false;
    let mut last_log = String::new();
    let mut last_poll = Instant::now() - Duration::from_secs(1);
    let wake = |c: &egui::Context| c.request_repaint();
    loop {
        let ev = api.wait_event(h, 0.25);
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
                    if need_seek {
                        need_seek = false;
                        let _ = api.command(h, &["seek", &format!("{:.3}", start_secs), "absolute"]);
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
                    if !data.is_null() && !ever_loaded && !reported {
                        let e = unsafe { &*(data as *const mpvlib::EventEndFile) };
                        if e.reason == mpvlib::END_REASON_ERROR {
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
        if last_poll.elapsed() >= Duration::from_millis(500) {
            last_poll = Instant::now();
            if let Ok(mut s) = shared.lock() {
                if let Some(p) = api.get_f64(h, "time-pos") {
                    s.pos = p;
                }
                s.volume = api.get_f64(h, "volume").or(s.volume);
                s.sub_scale = api.get_f64(h, "sub-scale").or(s.sub_scale);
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
        let on = hdr_options(true);
        let get = |v: &[Opt], n: &str| v.iter().find(|o| o.name == n).map(|o| o.value.clone());
        assert_eq!(get(&on, "vo").as_deref(), Some("gpu-next"));
        assert_eq!(get(&on, "gpu-context").as_deref(), Some("d3d11"));
        assert_eq!(get(&on, "target-colorspace-hint").as_deref(), Some("yes"));
        assert_eq!(get(&on, "osc").as_deref(), Some("yes"));
        let off = hdr_options(false);
        assert_eq!(get(&off, "target-colorspace-hint").as_deref(), Some("no"));
        assert!(on.iter().filter(|o| o.required).count() >= 4);
        let mut names: Vec<_> = on.iter().map(|o| o.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), on.len());
    }

    #[test]
    fn playlist_order() {
        let urls: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let c = playlist_commands(&urls, 2);
        assert_eq!(c[0], vec!["loadfile", "c", "replace"]);
        assert_eq!(c[1], vec!["loadfile", "d", "append"]);
        assert_eq!(c[2], vec!["loadfile", "a", "insert-at", "0"]);
        assert_eq!(c[3], vec!["loadfile", "b", "insert-at", "1"]);
        assert_eq!(c.len(), 4);
        assert_eq!(playlist_commands(&urls, 99)[0][1], "d");
        assert!(playlist_commands(&[], 0).is_empty());
        assert_eq!(playlist_commands(&urls[..1], 0).len(), 1);
    }
}
