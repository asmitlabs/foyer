//! The built-in player: libmpv renders into Foyer's own OpenGL context through an egui paint callback, and the
//! controls are drawn with egui on top of the video.

use crate::mpvlib::{self, Api, Handle, OpenGlFbo, OpenGlInitParams, RenderParam};
use crate::{AMBER, INK, MUTED, PAPER, WARN};
use eframe::egui;
use eframe::egui_glow;
use eframe::glow::{self, HasContext};
use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------------------------------------------
// Pure helpers (unit tested)

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Audio,
    Sub,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub kind: Kind,
    pub id: i64,
    pub lang: String,
    pub title: String,
    pub codec: String,
    pub selected: bool,
}

/// Builds a track from the strings mpv reports for `track-list/N/...`. Video tracks and bad rows give None.
pub fn parse_track(kind: &str, id: &str, lang: &str, title: &str, codec: &str, selected: &str) -> Option<Track> {
    let kind = match kind.trim() {
        "audio" => Kind::Audio,
        "sub" => Kind::Sub,
        _ => return None,
    };
    let id = id.trim().parse::<i64>().ok()?;
    Some(Track {
        kind,
        id,
        lang: lang.trim().to_string(),
        title: title.trim().to_string(),
        codec: codec.trim().to_string(),
        selected: selected.trim() == "yes",
    })
}

pub fn lang_name(code: &str) -> String {
    let c = code.trim().to_lowercase();
    let n = match c.as_str() {
        "eng" | "en" => "English",
        "hin" | "hi" => "Hindi",
        "spa" | "es" => "Spanish",
        "fre" | "fra" | "fr" => "French",
        "ger" | "deu" | "de" => "German",
        "ita" | "it" => "Italian",
        "por" | "pt" => "Portuguese",
        "rus" | "ru" => "Russian",
        "jpn" | "ja" => "Japanese",
        "kor" | "ko" => "Korean",
        "chi" | "zho" | "zh" => "Chinese",
        "ara" | "ar" => "Arabic",
        "tam" | "ta" => "Tamil",
        "tel" | "te" => "Telugu",
        "mal" | "ml" => "Malayalam",
        "kan" | "kn" => "Kannada",
        "ben" | "bn" => "Bengali",
        "mar" | "mr" => "Marathi",
        "tur" | "tr" => "Turkish",
        "dut" | "nld" | "nl" => "Dutch",
        "pol" | "pl" => "Polish",
        "swe" | "sv" => "Swedish",
        "und" | "" => "",
        _ => return code.trim().to_string(),
    };
    n.to_string()
}

pub fn track_label(t: &Track) -> String {
    let lang = lang_name(&t.lang);
    let mut s = if lang.is_empty() { format!("Track {}", t.id) } else { lang };
    if !t.title.is_empty() && !s.eq_ignore_ascii_case(&t.title) {
        s.push_str(" - ");
        s.push_str(&t.title);
    }
    if !t.codec.is_empty() {
        s.push_str(&format!(" ({})", t.codec));
    }
    s
}

/// How long the "Next episode in" countdown runs at the end of an episode.
const UP_NEXT: Duration = Duration::from_secs(5);

const SUB_SCALE_MIN: f64 = 0.3;
const SUB_SCALE_MAX: f64 = 4.0;

/// Moves the subtitle size by `delta` (0.1 = 10%), kept between 30% and 400% and rounded to whole percents.
pub fn step_sub_scale(cur: f64, delta: f64) -> f64 {
    (((cur + delta) * 100.0).round() / 100.0).clamp(SUB_SCALE_MIN, SUB_SCALE_MAX)
}

/// Arguments for mpv's `loadfile`, with per-file options (such as "alang=jpn") when there are any.
pub fn loadfile_args(url: &str, flag: &str, index: i64, opts: &str) -> Vec<String> {
    let mut v = vec!["loadfile".to_string(), url.to_string(), flag.to_string()];
    if !opts.is_empty() {
        v.push(index.to_string());
        v.push(opts.to_string());
    }
    v
}

fn run_loadfile(api: &Api, h: Handle, args: &[String]) -> Result<(), String> {
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    api.command(h, &refs)
}

pub fn fmt_time(secs: f64) -> String {
    let s = if secs.is_finite() && secs > 0.0 { secs as u64 } else { 0 };
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{}:{:02}", m, s)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// OpenGL plumbing

unsafe extern "C" fn get_proc_address(_ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    if name.is_null() {
        return std::ptr::null_mut();
    }
    static GL: OnceLock<Option<Library>> = OnceLock::new();
    let lib = match GL.get_or_init(|| unsafe { Library::new("opengl32.dll").ok() }) {
        Some(l) => l,
        None => return std::ptr::null_mut(),
    };
    let bytes = CStr::from_ptr(name).to_bytes_with_nul();
    // wglGetProcAddress serves extension and 1.2+ functions; plain GL 1.1 functions come from opengl32 itself.
    if let Ok(wgl) = lib.get::<unsafe extern "system" fn(*const c_char) -> *mut c_void>(b"wglGetProcAddress\0") {
        let p = wgl(name);
        let v = p as usize;
        if v > 3 && v != usize::MAX {
            return p;
        }
    }
    match lib.get::<unsafe extern "C" fn()>(bytes) {
        Ok(f) => *f as usize as *mut c_void,
        Err(_) => std::ptr::null_mut(),
    }
}

/// mpv calls this from its own threads when a new video frame is ready.
unsafe extern "C" fn on_update(data: *mut c_void) {
    if !data.is_null() {
        let ctx = &*(data as *const egui::Context);
        ctx.request_repaint();
    }
}

/// State touched only while the GL context is current (inside the paint callback).
struct GlState {
    api: &'static Api,
    h: usize,
    render: usize,
    wake: usize,
    err: Option<String>,
    closing: bool,
    freed: bool,
}

impl GlState {
    fn paint(&mut self, info: &egui::PaintCallbackInfo, painter: &egui_glow::Painter) {
        if self.freed {
            return;
        }
        if self.closing {
            if self.render != 0 {
                self.api.render_set_update_callback(self.render as *mut c_void, None, std::ptr::null_mut());
                self.api.render_free(self.render as *mut c_void);
                self.render = 0;
            }
            self.freed = true;
            return;
        }
        if self.err.is_some() {
            return;
        }
        if self.render == 0 {
            let api_type = CString::new("opengl").unwrap_or_default();
            let mut init = OpenGlInitParams { get_proc_address: Some(get_proc_address), get_proc_address_ctx: std::ptr::null_mut() };
            let mut params = [
                RenderParam { kind: mpvlib::RENDER_PARAM_API_TYPE, data: api_type.as_ptr() as *mut c_void },
                RenderParam { kind: mpvlib::RENDER_PARAM_OPENGL_INIT_PARAMS, data: &mut init as *mut OpenGlInitParams as *mut c_void },
                RenderParam { kind: 0, data: std::ptr::null_mut() },
            ];
            match self.api.render_create(self.h as *mut c_void, &mut params) {
                Ok(ctx) => {
                    self.render = ctx as usize;
                    self.api.render_set_update_callback(ctx, Some(on_update), self.wake as *mut c_void);
                }
                Err(e) => {
                    self.err = Some(e);
                    return;
                }
            }
        }
        let [w, h] = info.screen_size_px;
        unsafe {
            painter.gl().disable(glow::SCISSOR_TEST);
        }
        let mut fbo = OpenGlFbo { fbo: 0, w: w as c_int, h: h as c_int, internal_format: 0 };
        let mut flip: c_int = 1;
        let mut block: c_int = 0;
        let mut params = [
            RenderParam { kind: mpvlib::RENDER_PARAM_OPENGL_FBO, data: &mut fbo as *mut OpenGlFbo as *mut c_void },
            RenderParam { kind: mpvlib::RENDER_PARAM_FLIP_Y, data: &mut flip as *mut c_int as *mut c_void },
            RenderParam { kind: mpvlib::RENDER_PARAM_BLOCK_FOR_TARGET_TIME, data: &mut block as *mut c_int as *mut c_void },
            RenderParam { kind: 0, data: std::ptr::null_mut() },
        ];
        self.api.render(self.render as *mut c_void, &mut params);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The player

pub enum Action {
    None,
    /// Leave the player and go back to the library.
    Close,
    /// Leave the player and open the video in the external player instead. The text explains why (may be empty).
    External(String),
    /// Play the next (+1) or previous (-1) video of the folder.
    Step(i32),
    /// The video is HDR and the display is too: reopen it (at this many seconds) in the HDR window.
    SwitchHdr(f64),
    /// Find subtitles online for this video.
    FindSubs,
    /// Download and load this result of the subtitle search.
    PickSub(usize),
    CloseFind,
}

pub struct Player {
    api: &'static Api,
    h: Handle,
    gl: Arc<Mutex<GlState>>,
    pub title: String,
    pos: f64,
    dur: f64,
    paused: bool,
    buffering: bool,
    muted: bool,
    volume: f64,
    sub_scale: f64,
    loaded: bool,
    err: Option<String>,
    last_log: String,
    audio: Vec<Track>,
    subs: Vec<Track>,
    tracks_at: Instant,
    fullscreen: bool,
    last_active: Instant,
    seek_drag: Option<f64>,
    closing: bool,
    /// Set by the app: whether there is a video before / after this one in the folder.
    pub has_prev: bool,
    pub has_next: bool,
    ended: bool,
    /// Playback reached the end of the video (stays set until another video is loaded).
    finished: bool,
    want_step: i32,
    /// Set by the app in Auto HDR mode on an HDR display: look at the video's color space once it is known.
    pub probe_hdr: bool,
    hdr_checked: bool,
    want_hdr: Option<f64>,
    resume: Option<f64>,
    /// Info panel (I key or the Info button) and the HDR badge, refreshed every second or so.
    info: crate::mediainfo::Info,
    info_at: Instant,
    show_info: bool,
    display_hdr: bool,
    lang_pick: Option<(Kind, String)>,
    /// Seconds actually played of this video, and where this session started in it (for delete after watching).
    played: f64,
    session_start: f64,
    /// Set by the app: whether subtitle search is available, and the search panel's state.
    pub can_find: bool,
    pub find: Option<crate::subs::FindState>,
    want: Option<Action>,
    /// When the episode ended and the next one is about to start (the countdown on screen).
    up_next: Option<Instant>,
}

impl Player {
    /// `opts` are mpv per-file options for this video (remembered languages, subtitle files), may be empty.
    pub fn new(ctx: &egui::Context, url: &str, title: &str, volume: f64, sub_scale: f64, start: f64, opts: &str) -> Result<Player, String> {
        let api = mpvlib::api()?;
        let h = api.create()?;
        mpvlib::base_options(api, h);
        api.option(h, "vo", "libmpv");
        // Copy-back decoding works with Foyer's plain OpenGL context; zero-copy d3d11va needs ANGLE.
        api.option(h, "hwdec", "auto-copy-safe");
        api.option(h, "force-media-title", title);
        // A window size change (full screen in or out) makes mpv rebuild its scaling shaders. The default
        // high-quality scalers make that take seconds on some GPUs, so use the cheap ones.
        for (k, v) in [
            ("scale", "bilinear"),
            ("dscale", "bilinear"),
            ("cscale", "bilinear"),
            ("dither-depth", "no"),
            ("correct-downscaling", "no"),
            ("deband", "no"),
            ("sigmoid-upscaling", "no"),
            ("blend-subtitles", "no"),
        ] {
            api.option(h, k, v);
        }
        if let Err(e) = api.initialize(h) {
            api.destroy(h);
            return Err(e);
        }
        api.log_messages(h, "error");
        let volume = volume.clamp(0.0, 130.0);
        api.set(h, "volume", &format!("{}", volume));
        let sub_scale = sub_scale.clamp(SUB_SCALE_MIN, SUB_SCALE_MAX);
        api.set(h, "sub-scale", &format!("{}", sub_scale));
        api.set(h, "start", &format!("{}", start.max(0.0)));
        if let Err(e) = run_loadfile(api, h, &loadfile_args(url, "replace", -1, opts)) {
            api.destroy(h);
            return Err(format!("mpv could not open the video: {}", e));
        }
        // The Context clone lives as long as the process: mpv's threads may call back after the player is gone.
        let wake = Box::into_raw(Box::new(ctx.clone())) as usize;
        let gl = Arc::new(Mutex::new(GlState { api, h: h as usize, render: 0, wake, err: None, closing: false, freed: false }));
        Ok(Player {
            api,
            h,
            gl,
            title: title.to_string(),
            pos: 0.0,
            dur: 0.0,
            paused: false,
            buffering: false,
            muted: false,
            volume,
            sub_scale,
            loaded: false,
            err: None,
            last_log: String::new(),
            audio: vec![],
            subs: vec![],
            tracks_at: Instant::now(),
            fullscreen: false,
            last_active: Instant::now(),
            seek_drag: None,
            closing: false,
            has_prev: false,
            has_next: false,
            ended: false,
            finished: false,
            want_step: 0,
            probe_hdr: false,
            hdr_checked: false,
            want_hdr: None,
            resume: None,
            info: Default::default(),
            info_at: Instant::now(),
            show_info: false,
            display_hdr: crate::hdr::display_hdr_enabled(),
            lang_pick: None,
            played: 0.0,
            session_start: start.max(0.0),
            can_find: false,
            find: None,
            want: None,
            up_next: None,
        })
    }

    /// (position, duration, reached the end) once the video is playing; None while it is still opening.
    pub fn progress(&self) -> Option<(f64, f64, bool)> {
        if self.loaded && self.dur > 0.0 {
            Some((self.pos, self.dur, self.finished))
        } else {
            None
        }
    }

    /// Whether this video was watched to the end for real (not skipped to the credits). See downloads::really_watched.
    pub fn really_watched(&self) -> bool {
        crate::downloads::really_watched(self.pos, self.dur, self.session_start, self.played, self.finished)
    }

    /// Switches to another video in the same mpv instance (no window or player restart).
    pub fn switch_to(&mut self, url: &str, title: &str, start: f64, opts: &str) -> Result<(), String> {
        self.api.set(self.h, "start", &format!("{}", start.max(0.0)));
        self.finished = false;
        run_loadfile(self.api, self.h, &loadfile_args(url, "replace", -1, opts)).map_err(|e| format!("mpv could not open the video: {}", e))?;
        self.title = title.to_string();
        self.pos = start.max(0.0);
        self.played = 0.0;
        self.session_start = start.max(0.0);
        self.dur = 0.0;
        self.paused = false;
        self.buffering = false;
        self.loaded = false;
        self.err = None;
        self.audio.clear();
        self.subs.clear();
        self.ended = false;
        self.up_next = None;
        self.want_step = 0;
        self.hdr_checked = false;
        self.want_hdr = None;
        self.info = Default::default();
        self.last_active = Instant::now();
        Ok(())
    }

    /// Continue at this position once the video has loaded (used when coming back from the HDR window).
    #[allow(dead_code)]
    pub fn resume_at(&mut self, secs: f64) {
        self.resume = if secs > 1.0 { Some(secs) } else { None };
    }

    pub fn volume(&self) -> f64 {
        self.volume
    }

    pub fn sub_scale(&self) -> f64 {
        self.sub_scale
    }

    fn change_sub_scale(&mut self, delta: f64) {
        self.sub_scale = step_sub_scale(self.sub_scale, delta);
        self.api.set(self.h, "sub-scale", &format!("{}", self.sub_scale));
    }

    fn pump(&mut self) {
        for _ in 0..64 {
            let ev = self.api.poll_event(self.h);
            if ev.is_null() {
                break;
            }
            let (id, data) = unsafe { ((*ev).event_id, (*ev).data) };
            match id {
                mpvlib::EVENT_NONE => break,
                mpvlib::EVENT_FILE_LOADED => {
                    self.loaded = true;
                    if let Some(t) = self.resume.take() {
                        self.seek_abs(t);
                    }
                    self.refresh_tracks();
                }
                mpvlib::EVENT_END_FILE => {
                    if !data.is_null() {
                        let e = unsafe { &*(data as *const mpvlib::EventEndFile) };
                        if e.reason == mpvlib::END_REASON_EOF {
                            self.ended = true;
                            self.finished = true;
                        }
                        if e.reason == mpvlib::END_REASON_ERROR {
                            let mut m = self.api.err(e.error);
                            if !self.last_log.is_empty() {
                                m = format!("{} ({})", m, self.last_log);
                            }
                            self.err = Some(m);
                        }
                    }
                }
                mpvlib::EVENT_LOG_MESSAGE => {
                    if !data.is_null() {
                        let m = unsafe { &*(data as *const mpvlib::EventLogMessage) };
                        let t = unsafe { mpvlib::cstr_to_string(m.text) };
                        if !t.is_empty() {
                            self.last_log = t;
                        }
                    }
                }
                mpvlib::EVENT_SHUTDOWN => self.err = Some("The player engine stopped".into()),
                _ => {}
            }
        }
    }

    fn poll(&mut self) {
        let before = self.pos;
        self.pos = self.api.get_f64(self.h, "time-pos").unwrap_or(self.pos);
        // Count only time that really played (small forward steps while playing), not seeks.
        let step = self.pos - before;
        if self.loaded && !self.paused && step > 0.0 && step < 3.0 {
            self.played += step;
        }
        self.dur = self.api.get_f64(self.h, "duration").unwrap_or(self.dur);
        self.paused = self.api.get_flag(self.h, "pause").unwrap_or(self.paused);
        self.muted = self.api.get_flag(self.h, "mute").unwrap_or(self.muted);
        self.buffering = self.api.get_flag(self.h, "paused-for-cache").unwrap_or(false);
        if self.probe_hdr && self.loaded && !self.hdr_checked {
            if let Some(g) = self.api.get_string(self.h, "video-params/gamma").filter(|g| !g.is_empty()) {
                self.hdr_checked = true;
                let p = self.api.get_string(self.h, "video-params/primaries").unwrap_or_default();
                if crate::hdr::is_hdr_video(&p, &g) {
                    self.want_hdr = Some(self.pos);
                }
            }
        }
        if self.loaded && self.tracks_at.elapsed() > Duration::from_secs(2) {
            self.refresh_tracks();
        }
        if self.loaded && self.info_at.elapsed() > Duration::from_secs(1) {
            self.info_at = Instant::now();
            let (api, h) = (self.api, self.h);
            self.info = crate::mediainfo::gather(&|k| api.get_string(h, k), false, self.display_hdr);
        }
    }

    fn refresh_tracks(&mut self) {
        self.tracks_at = Instant::now();
        let n = self.api.get_i64(self.h, "track-list/count").unwrap_or(0).clamp(0, 200);
        let (mut a, mut s) = (vec![], vec![]);
        for i in 0..n {
            let p = |k: &str| self.api.get_string(self.h, &format!("track-list/{}/{}", i, k)).unwrap_or_default();
            if let Some(t) = parse_track(&p("type"), &p("id"), &p("lang"), &p("title"), &p("codec"), &p("selected")) {
                if t.kind == Kind::Audio {
                    a.push(t);
                } else {
                    s.push(t);
                }
            }
        }
        self.audio = a;
        self.subs = s;
    }

    fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        self.api.set(self.h, "pause", if self.paused { "yes" } else { "no" });
    }

    fn seek_abs(&mut self, secs: f64) {
        let t = secs.clamp(0.0, if self.dur > 0.0 { self.dur } else { f64::MAX });
        let _ = self.api.command(self.h, &["seek", &format!("{:.3}", t), "absolute"]);
        self.pos = t;
    }

    fn seek_rel(&mut self, d: f64) {
        let _ = self.api.command(self.h, &["seek", &format!("{}", d), "relative"]);
    }

    fn set_volume(&mut self, v: f64) {
        self.volume = v.clamp(0.0, 130.0);
        self.api.set(self.h, "volume", &format!("{}", self.volume));
    }

    fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        self.api.set(self.h, "mute", if self.muted { "yes" } else { "no" });
    }

    fn pick_track(&mut self, kind: Kind, id: Option<i64>) {
        let prop = if kind == Kind::Audio { "aid" } else { "sid" };
        let v = id.map(|i| i.to_string()).unwrap_or_else(|| "no".into());
        self.api.set(self.h, prop, &v);
        let list = if kind == Kind::Audio { &self.audio } else { &self.subs };
        let lang = match id {
            None => "no".to_string(),
            Some(i) => list.iter().find(|t| t.id == i).map(|t| t.lang.clone()).unwrap_or_default(),
        };
        self.lang_pick = Some((kind, lang));
        self.refresh_tracks();
    }

    /// Adds a subtitle file and shows it (a subtitle found online).
    pub fn add_sub(&mut self, path: &str, title: &str, lang: &str) {
        let mut args = vec!["sub-add", path, "select", title];
        if !lang.is_empty() {
            args.push(lang);
        }
        let _ = self.api.command(self.h, &args);
        self.refresh_tracks();
    }

    /// The language the user just picked by hand (subtitles off is "no"), for remembering it for the show.
    pub fn take_lang_pick(&mut self) -> Option<(Kind, String)> {
        self.lang_pick.take()
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.fullscreen = on;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }

    /// Starts shutting down: stops playback and lets the next paint callback free the render context.
    pub fn begin_close(&mut self, ctx: &egui::Context) {
        if self.closing {
            return;
        }
        self.closing = true;
        if self.fullscreen {
            self.set_fullscreen(ctx, false);
        }
        let _ = self.api.command(self.h, &["stop"]);
        if let Ok(mut g) = self.gl.lock() {
            g.closing = true;
        }
        ctx.request_repaint();
    }

    fn add_callback(&self, ui: &egui::Ui, rect: egui::Rect) {
        let st = self.gl.clone();
        let cb = egui_glow::CallbackFn::new(move |info, painter| {
            if let Ok(mut g) = st.lock() {
                g.paint(&info, painter);
            }
        });
        ui.painter().add(egui::PaintCallback { rect, callback: Arc::new(cb) });
    }

    /// Call every frame after begin_close. Returns true when mpv has been destroyed and the player can be dropped.
    pub fn close_tick(&mut self, ui: &egui::Ui) -> bool {
        self.add_callback(ui, egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1.0, 1.0)));
        ui.ctx().request_repaint();
        let freed = self.gl.lock().map(|g| g.freed).unwrap_or(true);
        if freed {
            self.api.destroy(self.h);
            return true;
        }
        false
    }

    fn render_error(&self) -> Option<String> {
        self.gl.lock().ok().and_then(|g| g.err.clone())
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> Action {
        let ctx = ui.ctx().clone();
        self.pump();
        self.poll();
        if let Some(e) = self.render_error() {
            return Action::External(format!("The built-in player could not start video output ({})", e));
        }

        // No text fields here, so drop widget focus: otherwise Space would also press the last clicked button.
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        let (space, left, right, up, down, mute, full, esc) = ctx.input_mut(|i| {
            use egui::{Key, Modifiers};
            (
                i.consume_key(Modifiers::NONE, Key::Space),
                i.consume_key(Modifiers::NONE, Key::ArrowLeft),
                i.consume_key(Modifiers::NONE, Key::ArrowRight),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::M),
                i.consume_key(Modifiers::NONE, Key::F),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if space {
            self.toggle_pause();
        }
        if left {
            self.seek_rel(-5.0);
        }
        if right {
            self.seek_rel(5.0);
        }
        if up {
            self.set_volume(self.volume + 5.0);
        }
        if down {
            self.set_volume(self.volume - 5.0);
        }
        if mute {
            self.toggle_mute();
        }
        let (smaller, larger, prev_key, next_key, info_key) = ctx.input_mut(|i| {
            use egui::{Key, Modifiers};
            (
                i.consume_key(Modifiers::NONE, Key::OpenBracket),
                i.consume_key(Modifiers::NONE, Key::CloseBracket),
                i.consume_key(Modifiers::NONE, Key::P) || i.consume_key(Modifiers::NONE, Key::PageUp),
                i.consume_key(Modifiers::NONE, Key::N) || i.consume_key(Modifiers::NONE, Key::PageDown),
                i.consume_key(Modifiers::NONE, Key::I),
            )
        });
        if info_key {
            self.show_info = !self.show_info;
        }
        if prev_key && self.has_prev {
            self.want_step = -1;
        }
        if next_key && self.has_next {
            self.want_step = 1;
        }
        if self.ended {
            self.ended = false;
            if self.has_next {
                self.up_next = Some(Instant::now());
            }
        }
        if let Some(t) = self.up_next {
            if t.elapsed() >= UP_NEXT {
                self.up_next = None;
                self.want_step = 1;
            }
        }
        if smaller {
            self.change_sub_scale(-0.1);
        }
        if larger {
            self.change_sub_scale(0.1);
        }
        if full {
            self.set_fullscreen(&ctx, !self.fullscreen);
        }
        if esc && self.fullscreen {
            self.set_fullscreen(&ctx, false);
        }
        let moved = ctx.input(|i| i.pointer.delta().length_sq() > 0.0 || i.pointer.any_down());
        if moved || space || left || right || up || down || mute || full || esc || smaller || larger || prev_key || next_key || info_key {
            self.last_active = Instant::now();
        }

        let mut action = Action::None;
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            let rect = ui.max_rect();
            self.add_callback(ui, rect);

            let bg = ui.interact(rect, egui::Id::new("foyer-video"), egui::Sense::click());
            if bg.double_clicked() {
                self.set_fullscreen(&ctx, !self.fullscreen);
            } else if bg.clicked() {
                self.toggle_pause();
            }

            let top = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), 56.0));
            let bottom = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 104.0), rect.max);
            let over_bars = ctx.pointer_hover_pos().map(|p| top.contains(p) || bottom.contains(p)).unwrap_or(false);
            let controls = self.paused
                || self.err.is_some()
                || !self.loaded
                || over_bars
                || self.last_active.elapsed() < Duration::from_secs(3)
                || self.find.as_ref().map(|f| f.open).unwrap_or(false)
                || self.up_next.is_some()
                || egui::Popup::is_any_open(&ctx);
            if !controls {
                ctx.set_cursor_icon(egui::CursorIcon::None);
            }

            let painter = ui.painter().clone();
            if self.err.is_none() && (!self.loaded || self.buffering) {
                let msg = if self.loaded { "Buffering..." } else { "Opening..." };
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(20.0), PAPER);
            }

            if controls {
                painter.rect_filled(top, 0.0, egui::Color32::from_black_alpha(170));
                ui.scope_builder(egui::UiBuilder::new().max_rect(top.shrink2(egui::vec2(16.0, 12.0))), |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("Back").clicked() {
                            action = Action::Close;
                        }
                        ui.label(egui::RichText::new(self.title.clone()).color(PAPER).strong().size(16.0));
                        if !self.info.badge.is_empty() {
                            let b = egui::Button::new(egui::RichText::new(self.info.badge.clone()).color(INK).strong().size(12.0)).fill(AMBER).sense(egui::Sense::hover());
                            ui.add(b).on_hover_text("This video is HDR. Info shows how it reaches your screen.");
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !self.info.rows.is_empty() && ui.selectable_label(self.show_info, "Info").on_hover_text("Video details (I)").clicked() {
                                self.show_info = !self.show_info;
                            }
                        });
                    });
                });

                painter.rect_filled(bottom, 0.0, egui::Color32::from_black_alpha(170));
                ui.scope_builder(egui::UiBuilder::new().max_rect(bottom.shrink2(egui::vec2(16.0, 10.0))), |ui| {
                    self.controls_ui(ui, &ctx);
                });
            }

            if let Some(t) = self.up_next {
                let left = UP_NEXT.saturating_sub(t.elapsed()).as_secs_f32().ceil() as u32;
                let r = egui::Rect::from_min_size(egui::pos2(rect.right() - 336.0, rect.bottom() - 112.0 - 92.0), egui::vec2(320.0, 84.0));
                painter.rect_filled(r, 8.0, INK.gamma_multiply(0.95));
                ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink(14.0)), |ui| {
                    ui.label(egui::RichText::new(format!("Next episode in {}", left)).color(PAPER).strong().size(15.0));
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(egui::RichText::new("Play now").color(INK).strong()).fill(AMBER)).clicked() {
                            self.up_next = None;
                            self.want_step = 1;
                        }
                        if ui.button("Cancel").clicked() {
                            self.up_next = None;
                        }
                    });
                });
            }

            if let Some(f) = self.find.clone().filter(|f| f.open) {
                let rows = f.results.len().min(12);
                let h = 86.0 + rows as f32 * 26.0;
                let r = egui::Rect::from_min_size(egui::pos2(rect.left() + 16.0, rect.bottom() - 112.0 - h), egui::vec2(620.0_f32.min(rect.width() - 32.0), h));
                painter.rect_filled(r, 8.0, INK.gamma_multiply(0.95));
                ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink(14.0)), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Find subtitles").color(AMBER).strong().size(15.0));
                        if f.busy {
                            ui.spinner();
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Close").clicked() {
                                self.want = Some(Action::CloseFind);
                            }
                        });
                    });
                    if !f.note.is_empty() {
                        ui.label(egui::RichText::new(f.note.clone()).color(MUTED).size(12.0));
                    } else if f.busy && f.results.is_empty() {
                        ui.label(egui::RichText::new("Searching...").color(MUTED).size(12.0));
                    }
                    egui::ScrollArea::vertical().max_height(rows as f32 * 26.0 + 4.0).show(ui, |ui| {
                        for (i, x) in f.results.iter().enumerate() {
                            ui.horizontal(|ui| {
                                if ui.add_enabled(!f.busy, egui::Button::new("Use")).clicked() {
                                    self.want = Some(Action::PickSub(i));
                                }
                                ui.label(egui::RichText::new(x.label()).color(if x.exact { AMBER } else { PAPER }).size(13.0));
                            });
                        }
                    });
                });
            }

            if self.show_info && !self.info.rows.is_empty() {
                let h = 44.0 + self.info.rows.len() as f32 * 20.0;
                let r = egui::Rect::from_min_size(egui::pos2(rect.right() - 396.0, rect.top() + 64.0), egui::vec2(380.0, h));
                painter.rect_filled(r, 8.0, INK.gamma_multiply(0.92));
                ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink(14.0)), |ui| {
                    ui.label(egui::RichText::new("Info").color(AMBER).strong().size(15.0));
                    egui::Grid::new("foyer-info").num_columns(2).spacing(egui::vec2(14.0, 4.0)).show(ui, |ui| {
                        for (k, v) in &self.info.rows {
                            ui.label(egui::RichText::new(k).color(MUTED).size(13.0));
                            ui.label(egui::RichText::new(v).color(PAPER).size(13.0));
                            ui.end_row();
                        }
                    });
                });
            }

            if let Some(e) = self.err.clone() {
                let r = egui::Rect::from_center_size(rect.center(), egui::vec2(540.0, 160.0));
                painter.rect_filled(r, 10.0, INK);
                painter.rect_stroke(r, 10.0, egui::Stroke::new(1.0, WARN), egui::StrokeKind::Inside);
                ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink(18.0)), |ui| {
                    ui.label(egui::RichText::new("This video could not be played").strong().size(18.0).color(WARN));
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(e).color(MUTED));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Back").clicked() {
                            action = Action::Close;
                        }
                        if ui.button("Open in the external player").clicked() {
                            action = Action::External(String::new());
                        }
                    });
                });
            }
        });
        ctx.request_repaint_after(Duration::from_millis(100));
        if matches!(action, Action::None) {
            if let Some(p) = self.want_hdr.take() {
                action = Action::SwitchHdr(p);
            }
        }
        if matches!(action, Action::None) {
            if let Some(a) = self.want.take() {
                action = a;
            }
        }
        if matches!(action, Action::None) && self.want_step != 0 {
            action = Action::Step(self.want_step);
            self.want_step = 0;
        }
        action
    }

    fn controls_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Seek bar
        let shown = self.seek_drag.map(|f| f * self.dur).unwrap_or(self.pos);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(fmt_time(shown)).color(PAPER));
            let w = (ui.available_width() - 70.0).max(60.0);
            let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 20.0), egui::Sense::click_and_drag());
            let frac_at = |x: f32| ((x - r.left()) / r.width().max(1.0)).clamp(0.0, 1.0) as f64;
            if resp.dragged() || resp.drag_started() {
                if let Some(p) = resp.interact_pointer_pos() {
                    self.seek_drag = Some(frac_at(p.x));
                }
            }
            if resp.drag_stopped() {
                if let Some(f) = self.seek_drag.take() {
                    if self.dur > 0.0 {
                        self.seek_abs(f * self.dur);
                    }
                }
            } else if resp.clicked() {
                if let Some(p) = resp.interact_pointer_pos() {
                    if self.dur > 0.0 {
                        self.seek_abs(frac_at(p.x) * self.dur);
                    }
                }
            }
            let frac = if self.dur > 0.0 { (shown / self.dur).clamp(0.0, 1.0) as f32 } else { 0.0 };
            let track = egui::Rect::from_center_size(r.center(), egui::vec2(r.width(), 4.0));
            let p = ui.painter();
            p.rect_filled(track, 2.0, egui::Color32::from_white_alpha(50));
            let done = egui::Rect::from_min_max(track.min, egui::pos2(track.left() + track.width() * frac, track.bottom()));
            p.rect_filled(done, 2.0, AMBER);
            p.circle_filled(egui::pos2(track.left() + track.width() * frac, r.center().y), if resp.hovered() || resp.dragged() { 7.0 } else { 5.0 }, AMBER);
            ui.label(egui::RichText::new(fmt_time(self.dur)).color(PAPER));
        });

        ui.add_space(4.0);
        let mut pick_audio: Option<Option<i64>> = None;
        let mut pick_sub: Option<Option<i64>> = None;
        ui.horizontal(|ui| {
            let label = if self.paused { "Play" } else { "Pause" };
            let b = egui::Button::new(egui::RichText::new(label).color(INK).strong()).fill(AMBER).min_size(egui::vec2(72.0, 28.0));
            if ui.add(b).clicked() {
                self.toggle_pause();
            }
            if ui.add_enabled(self.has_prev, egui::Button::new("|< Prev")).on_hover_text("Previous episode (P or Page Up)").clicked() {
                self.want_step = -1;
            }
            if ui.add_enabled(self.has_next, egui::Button::new("Next >|")).on_hover_text("Next episode (N or Page Down)").clicked() {
                self.want_step = 1;
            }
            if ui.button("-5s").clicked() {
                self.seek_rel(-5.0);
            }
            if ui.button("+5s").clicked() {
                self.seek_rel(5.0);
            }
            ui.separator();
            if ui.button(if self.muted { "Unmute" } else { "Mute" }).clicked() {
                self.toggle_mute();
            }
            ui.spacing_mut().slider_width = 100.0;
            let mut v = self.volume as f32;
            if ui.add(egui::Slider::new(&mut v, 0.0..=130.0).show_value(false)).changed() {
                self.set_volume(v as f64);
            }
            ui.label(egui::RichText::new(format!("{}%", self.volume.round() as i64)).color(MUTED));
            ui.separator();

            ui.label(egui::RichText::new("Audio").color(MUTED));
            let cur_a = self.audio.iter().find(|t| t.selected).map(track_label).unwrap_or_else(|| "Off".to_string());
            egui::ComboBox::from_id_salt("foyer-audio").selected_text(cur_a).width(170.0).show_ui(ui, |ui| {
                for t in &self.audio {
                    if ui.selectable_label(t.selected, track_label(t)).clicked() {
                        pick_audio = Some(Some(t.id));
                    }
                }
                if ui.selectable_label(!self.audio.iter().any(|t| t.selected), "Off").clicked() {
                    pick_audio = Some(None);
                }
            });
            ui.label(egui::RichText::new("Subtitles").color(MUTED));
            let cur_s = self.subs.iter().find(|t| t.selected).map(track_label).unwrap_or_else(|| "Off".to_string());
            egui::ComboBox::from_id_salt("foyer-subs").selected_text(cur_s).width(170.0).show_ui(ui, |ui| {
                if ui.selectable_label(!self.subs.iter().any(|t| t.selected), "Off").clicked() {
                    pick_sub = Some(None);
                }
                for t in &self.subs {
                    if ui.selectable_label(t.selected, track_label(t)).clicked() {
                        pick_sub = Some(Some(t.id));
                    }
                }
            });

            if self.can_find && ui.button("Find").on_hover_text("Find subtitles online").clicked() {
                self.want = Some(Action::FindSubs);
            }

            ui.label(egui::RichText::new("Size").color(MUTED));
            if ui.button("A-").on_hover_text("Smaller subtitles ([)").clicked() {
                self.change_sub_scale(-0.1);
            }
            ui.label(egui::RichText::new(format!("{}%", (self.sub_scale * 100.0).round() as i64)).color(MUTED));
            if ui.button("A+").on_hover_text("Larger subtitles (])").clicked() {
                self.change_sub_scale(0.1);
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(if self.fullscreen { "Exit full screen" } else { "Full screen" }).clicked() {
                    self.set_fullscreen(ctx, !self.fullscreen);
                }
            });
        });
        if let Some(id) = pick_audio {
            self.pick_track(Kind::Audio, id);
        }
        if let Some(id) = pick_sub {
            self.pick_track(Kind::Sub, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_size_steps_and_limits() {
        assert_eq!(step_sub_scale(1.0, 0.1), 1.1);
        assert_eq!(step_sub_scale(1.0, -0.1), 0.9);
        assert_eq!(step_sub_scale(0.3, -0.1), 0.3);
        assert_eq!(step_sub_scale(4.0, 0.1), 4.0);
        // repeated steps do not drift away from whole percents
        let mut s = 1.0;
        for _ in 0..7 {
            s = step_sub_scale(s, 0.1);
        }
        assert_eq!(s, 1.7);
    }

    #[test]
    fn time_formatting() {
        assert_eq!(fmt_time(0.0), "0:00");
        assert_eq!(fmt_time(5.9), "0:05");
        assert_eq!(fmt_time(65.0), "1:05");
        assert_eq!(fmt_time(3599.0), "59:59");
        assert_eq!(fmt_time(3600.0), "1:00:00");
        assert_eq!(fmt_time(7384.4), "2:03:04");
        assert_eq!(fmt_time(-3.0), "0:00");
        assert_eq!(fmt_time(f64::NAN), "0:00");
    }

    #[test]
    fn parses_tracks() {
        let a = parse_track("audio", "2", "eng", "Commentary", "ac3", "yes").unwrap();
        assert_eq!(a.kind, Kind::Audio);
        assert_eq!(a.id, 2);
        assert!(a.selected);
        let s = parse_track("sub", "3", "", "", "subrip", "no").unwrap();
        assert_eq!(s.kind, Kind::Sub);
        assert!(!s.selected);
        assert!(parse_track("video", "1", "", "", "h264", "yes").is_none());
        assert!(parse_track("audio", "x", "", "", "", "").is_none());
    }

    #[test]
    fn labels() {
        let t = |lang: &str, title: &str, codec: &str| Track { kind: Kind::Audio, id: 4, lang: lang.into(), title: title.into(), codec: codec.into(), selected: false };
        assert_eq!(track_label(&t("eng", "Commentary", "ac3")), "English - Commentary (ac3)");
        assert_eq!(track_label(&t("hin", "", "eac3")), "Hindi (eac3)");
        assert_eq!(track_label(&t("", "", "")), "Track 4");
        assert_eq!(track_label(&t("xyz", "", "")), "xyz");
        assert_eq!(track_label(&t("eng", "English", "")), "English");
    }
}
