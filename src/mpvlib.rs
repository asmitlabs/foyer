//! Loading libmpv at run time.
//!
//! The release build embeds a gzip-compressed libmpv-2.dll (see build.rs and tools/fetch-libmpv.ps1). On first use it is
//! unpacked to %LOCALAPPDATA%\Foyer\bin, checked against its SHA-256 and loaded with LoadLibrary. Only the handful of
//! libmpv functions Foyer needs are looked up, so no import library or header is needed to build.

use libloading::Library;
use sha2::{Digest, Sha256};
use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[cfg(has_libmpv)]
static BLOB: &[u8] = include_bytes!(env!("FOYER_LIBMPV_GZ"));
#[cfg(not(has_libmpv))]
static BLOB: &[u8] = &[];

/// SHA-256 of the uncompressed libmpv-2.dll that was embedded (empty when nothing was embedded).
const BLOB_SHA256: &str = env!("FOYER_LIBMPV_SHA256");

pub const FORMAT_FLAG: c_int = 3;
pub const FORMAT_INT64: c_int = 4;
pub const FORMAT_DOUBLE: c_int = 5;

pub const EVENT_NONE: c_int = 0;
pub const EVENT_SHUTDOWN: c_int = 1;
pub const EVENT_LOG_MESSAGE: c_int = 2;
pub const EVENT_START_FILE: c_int = 6;
pub const EVENT_END_FILE: c_int = 7;
pub const EVENT_FILE_LOADED: c_int = 8;
pub const EVENT_CLIENT_MESSAGE: c_int = 16;

pub const END_REASON_EOF: c_int = 0;
pub const END_REASON_ERROR: c_int = 4;

pub const RENDER_PARAM_API_TYPE: c_int = 1;
pub const RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub const RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub const RENDER_PARAM_FLIP_Y: c_int = 4;
pub const RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;

#[repr(C)]
pub struct RenderParam {
    pub kind: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct OpenGlInitParams {
    pub get_proc_address: Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void>,
    pub get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub struct OpenGlFbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

#[repr(C)]
pub struct Event {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct EventEndFile {
    pub reason: c_int,
    pub error: c_int,
}

#[repr(C)]
pub struct EventClientMessage {
    pub num_args: c_int,
    pub args: *const *const c_char,
}

impl EventClientMessage {
    /// The message's words (`script-message a b` gives ["a", "b"]).
    pub fn words(&self) -> Vec<String> {
        if self.args.is_null() || self.num_args <= 0 {
            return vec![];
        }
        (0..self.num_args as usize).map(|i| unsafe { cstr_to_string(*self.args.add(i)) }).collect()
    }
}

#[repr(C)]
pub struct EventLogMessage {
    pub prefix: *const c_char,
    pub level: *const c_char,
    pub text: *const c_char,
    pub log_level: c_int,
}

pub type Handle = *mut c_void;
pub type UpdateCb = unsafe extern "C" fn(*mut c_void);

/// The libmpv entry points Foyer uses. The Library is kept alive for the whole process.
pub struct Api {
    _lib: Library,
    create: unsafe extern "C" fn() -> Handle,
    initialize: unsafe extern "C" fn(Handle) -> c_int,
    terminate_destroy: unsafe extern "C" fn(Handle),
    set_option_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    set_property_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    get_property_string: unsafe extern "C" fn(Handle, *const c_char) -> *mut c_char,
    get_property: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int,
    command: unsafe extern "C" fn(Handle, *mut *const c_char) -> c_int,
    free: unsafe extern "C" fn(*mut c_void),
    wait_event: unsafe extern "C" fn(Handle, c_double) -> *mut Event,
    request_log_messages: unsafe extern "C" fn(Handle, *const c_char) -> c_int,
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    render_create: unsafe extern "C" fn(*mut *mut c_void, Handle, *mut RenderParam) -> c_int,
    render_set_update_callback: unsafe extern "C" fn(*mut c_void, Option<UpdateCb>, *mut c_void),
    render_render: unsafe extern "C" fn(*mut c_void, *mut RenderParam) -> c_int,
    render_free: unsafe extern "C" fn(*mut c_void),
}

unsafe fn sym<T: Copy>(lib: &Library, name: &str) -> Result<T, String> {
    let mut n = name.as_bytes().to_vec();
    n.push(0);
    lib.get::<T>(&n).map(|s| *s).map_err(|e| format!("libmpv is missing {} ({})", name, e))
}

fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

impl Api {
    fn load(path: &Path) -> Result<Api, String> {
        unsafe {
            let lib = Library::new(path).map_err(|e| format!("could not load {} ({})", path.display(), e))?;
            Ok(Api {
                create: sym(&lib, "mpv_create")?,
                initialize: sym(&lib, "mpv_initialize")?,
                terminate_destroy: sym(&lib, "mpv_terminate_destroy")?,
                set_option_string: sym(&lib, "mpv_set_option_string")?,
                set_property_string: sym(&lib, "mpv_set_property_string")?,
                get_property_string: sym(&lib, "mpv_get_property_string")?,
                get_property: sym(&lib, "mpv_get_property")?,
                command: sym(&lib, "mpv_command")?,
                free: sym(&lib, "mpv_free")?,
                wait_event: sym(&lib, "mpv_wait_event")?,
                request_log_messages: sym(&lib, "mpv_request_log_messages")?,
                error_string: sym(&lib, "mpv_error_string")?,
                render_create: sym(&lib, "mpv_render_context_create")?,
                render_set_update_callback: sym(&lib, "mpv_render_context_set_update_callback")?,
                render_render: sym(&lib, "mpv_render_context_render")?,
                render_free: sym(&lib, "mpv_render_context_free")?,
                _lib: lib,
            })
        }
    }

    pub fn err(&self, code: c_int) -> String {
        unsafe {
            let p = (self.error_string)(code);
            if p.is_null() {
                format!("error {}", code)
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    pub fn create(&self) -> Result<Handle, String> {
        let h = unsafe { (self.create)() };
        if h.is_null() {
            Err("mpv_create failed".into())
        } else {
            Ok(h)
        }
    }

    pub fn initialize(&self, h: Handle) -> Result<(), String> {
        let rc = unsafe { (self.initialize)(h) };
        if rc < 0 {
            Err(format!("mpv_initialize failed: {}", self.err(rc)))
        } else {
            Ok(())
        }
    }

    pub fn destroy(&self, h: Handle) {
        unsafe { (self.terminate_destroy)(h) }
    }

    /// Sets an option before initialize. Returns false (and carries on) if this build does not know the option.
    pub fn option(&self, h: Handle, name: &str, value: &str) -> bool {
        let (n, v) = (cstr(name), cstr(value));
        unsafe { (self.set_option_string)(h, n.as_ptr(), v.as_ptr()) >= 0 }
    }

    pub fn set(&self, h: Handle, name: &str, value: &str) -> bool {
        let (n, v) = (cstr(name), cstr(value));
        unsafe { (self.set_property_string)(h, n.as_ptr(), v.as_ptr()) >= 0 }
    }

    pub fn get_string(&self, h: Handle, name: &str) -> Option<String> {
        let n = cstr(name);
        unsafe {
            let p = (self.get_property_string)(h, n.as_ptr());
            if p.is_null() {
                return None;
            }
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            (self.free)(p as *mut c_void);
            Some(s)
        }
    }

    pub fn get_f64(&self, h: Handle, name: &str) -> Option<f64> {
        let n = cstr(name);
        let mut v: f64 = 0.0;
        let rc = unsafe { (self.get_property)(h, n.as_ptr(), FORMAT_DOUBLE, &mut v as *mut f64 as *mut c_void) };
        if rc >= 0 && v.is_finite() {
            Some(v)
        } else {
            None
        }
    }

    pub fn get_flag(&self, h: Handle, name: &str) -> Option<bool> {
        let n = cstr(name);
        let mut v: c_int = 0;
        let rc = unsafe { (self.get_property)(h, n.as_ptr(), FORMAT_FLAG, &mut v as *mut c_int as *mut c_void) };
        if rc >= 0 {
            Some(v != 0)
        } else {
            None
        }
    }

    pub fn get_i64(&self, h: Handle, name: &str) -> Option<i64> {
        let n = cstr(name);
        let mut v: i64 = 0;
        let rc = unsafe { (self.get_property)(h, n.as_ptr(), FORMAT_INT64, &mut v as *mut i64 as *mut c_void) };
        if rc >= 0 {
            Some(v)
        } else {
            None
        }
    }

    pub fn command(&self, h: Handle, args: &[&str]) -> Result<(), String> {
        let owned: Vec<CString> = args.iter().map(|a| cstr(a)).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        let rc = unsafe { (self.command)(h, ptrs.as_mut_ptr()) };
        if rc < 0 {
            Err(self.err(rc))
        } else {
            Ok(())
        }
    }

    pub fn log_messages(&self, h: Handle, level: &str) {
        let l = cstr(level);
        unsafe {
            (self.request_log_messages)(h, l.as_ptr());
        }
    }

    /// Polls one event without waiting. The pointer is valid until the next call.
    pub fn poll_event(&self, h: Handle) -> *mut Event {
        unsafe { (self.wait_event)(h, 0.0) }
    }

    pub fn wait_event(&self, h: Handle, secs: f64) -> *mut Event {
        unsafe { (self.wait_event)(h, secs) }
    }

    /// Must be called on the thread that owns the current OpenGL context.
    pub fn render_create(&self, h: Handle, params: &mut [RenderParam]) -> Result<*mut c_void, String> {
        let mut ctx: *mut c_void = std::ptr::null_mut();
        let rc = unsafe { (self.render_create)(&mut ctx, h, params.as_mut_ptr()) };
        if rc < 0 || ctx.is_null() {
            Err(format!("mpv_render_context_create failed: {}", self.err(rc)))
        } else {
            Ok(ctx)
        }
    }

    pub fn render_set_update_callback(&self, ctx: *mut c_void, cb: Option<UpdateCb>, data: *mut c_void) {
        unsafe { (self.render_set_update_callback)(ctx, cb, data) }
    }

    pub fn render(&self, ctx: *mut c_void, params: &mut [RenderParam]) -> c_int {
        unsafe { (self.render_render)(ctx, params.as_mut_ptr()) }
    }

    pub fn render_free(&self, ctx: *mut c_void) {
        unsafe { (self.render_free)(ctx) }
    }
}

/// Reads the text of an END_FILE / LOG_MESSAGE style C string safely.
pub unsafe fn cstr_to_string(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().trim().to_string()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Unpacking and loading

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

pub fn hash_matches(bytes: &[u8], expected: &str) -> bool {
    !expected.is_empty() && sha256_hex(bytes).eq_ignore_ascii_case(expected.trim())
}

pub fn gunzip(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(data).read_to_end(&mut out).map_err(|e| format!("could not unpack the player library ({})", e))?;
    Ok(out)
}

fn file_matches(path: &Path, expected: &str) -> bool {
    std::fs::read(path).map(|b| hash_matches(&b, expected)).unwrap_or(false)
}

/// Writes the DLL named after its hash into `dir` unless an intact copy is already there, and removes copies of
/// other versions. Returns the path to load.
pub fn extract_blob(dir: &Path, blob_gz: &[u8], expected_sha256: &str) -> Result<PathBuf, String> {
    if blob_gz.is_empty() || expected_sha256.len() < 12 {
        return Err("this build of Foyer does not include the player library".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {} ({})", dir.display(), e))?;
    let name = format!("libmpv-{}.dll", &expected_sha256[..12].to_lowercase());
    let target = dir.join(&name);
    if !file_matches(&target, expected_sha256) {
        let dll = gunzip(blob_gz)?;
        if !hash_matches(&dll, expected_sha256) {
            return Err("the embedded player library failed its integrity check".into());
        }
        let tmp = dir.join(format!("{}.{}.tmp", name, std::process::id()));
        std::fs::write(&tmp, &dll).map_err(|e| format!("could not write {} ({})", tmp.display(), e))?;
        if std::fs::rename(&tmp, &target).is_err() {
            // Another Foyer window may have finished first, or the old copy is in use: keep it if it is intact.
            let _ = std::fs::remove_file(&tmp);
            if !file_matches(&target, expected_sha256) {
                return Err(format!("could not install {}", target.display()));
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with("libmpv-") && n != name {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(target)
}

fn bin_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| std::env::var("TEMP").unwrap_or_else(|_| ".".into()));
    Path::new(&base).join("Foyer").join("bin")
}

fn locate() -> Result<PathBuf, String> {
    if !BLOB.is_empty() {
        return extract_blob(&bin_dir(), BLOB, BLOB_SHA256);
    }
    // Development builds: use a libmpv-2.dll next to the exe or the one named by FOYER_LIBMPV.
    if let Ok(p) = std::env::var("FOYER_LIBMPV") {
        return Ok(PathBuf::from(p));
    }
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("libmpv-2.dll")));
    match beside {
        Some(p) if p.exists() => Ok(p),
        _ => Err("this build of Foyer does not include the player library".into()),
    }
}

/// Unpacks (first time only) and loads libmpv, once per process. Safe to call from any thread; later calls are free.
pub fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| locate().and_then(|p| Api::load(&p))).as_ref().map_err(|e| e.clone())
}

/// Options shared by the in-app player and the self-check.
pub fn base_options(api: &Api, h: Handle) {
    for (k, v) in [
        ("config", "no"),
        ("terminal", "no"),
        ("load-scripts", "no"),
        ("ytdl", "no"),
        ("osc", "no"),
        ("osd-level", "0"),
        ("input-default-bindings", "no"),
        ("input-vo-keyboard", "no"),
        ("keep-open", "yes"),
        ("volume-max", "130"),
        ("network-timeout", "30"),
        ("cache", "yes"),
        ("demuxer-max-bytes", "256MiB"),
        ("demuxer-max-back-bytes", "64MiB"),
        ("user-agent", "Foyer"),
        ("audio-client-name", "Foyer"),
    ] {
        api.option(h, k, v);
    }
}

/// Headless check used by `foyer.exe --mpv-check out.txt`: loads libmpv, starts an mpv core without a window and plays
/// one second of a generated test pattern with the null outputs. Returns the report text and whether everything passed.
pub fn self_check() -> (String, bool) {
    let mut r = String::new();
    let mut ok = true;
    r.push_str(&format!("embedded: {} (sha256 {})\n", cfg!(has_libmpv), if BLOB_SHA256.is_empty() { "none" } else { BLOB_SHA256 }));
    let api = match api() {
        Ok(a) => a,
        Err(e) => {
            r.push_str(&format!("load: FAILED {}\n", e));
            return (r, false);
        }
    };
    r.push_str("load: ok\n");
    let h = match api.create() {
        Ok(h) => h,
        Err(e) => {
            r.push_str(&format!("create: FAILED {}\n", e));
            return (r, false);
        }
    };
    base_options(api, h);
    api.option(h, "vo", "null");
    api.option(h, "ao", "null");
    api.option(h, "hwdec", "no");
    if let Err(e) = api.initialize(h) {
        r.push_str(&format!("initialize: FAILED {}\n", e));
        return (r, false);
    }
    r.push_str("initialize: ok\n");
    for p in ["mpv-version", "ffmpeg-version", "libass-version"] {
        r.push_str(&format!("{}: {}\n", p, api.get_string(h, p).unwrap_or_else(|| "?".into())));
    }
    match api.command(h, &["loadfile", "av://lavfi:testsrc2=size=320x240:rate=30:duration=1"]) {
        Ok(()) => {
            let start = std::time::Instant::now();
            let mut loaded = false;
            let mut ended = false;
            while start.elapsed().as_secs() < 15 && !ended {
                let ev = api.wait_event(h, 0.2);
                if ev.is_null() {
                    continue;
                }
                match unsafe { (*ev).event_id } {
                    EVENT_FILE_LOADED => loaded = true,
                    EVENT_END_FILE | EVENT_SHUTDOWN => ended = true,
                    _ => {}
                }
                if loaded && api.get_f64(h, "time-pos").map(|t| t > 0.5).unwrap_or(false) {
                    ended = true;
                }
            }
            r.push_str(&format!("playback: {} (time-pos {:?})\n", if loaded { "ok" } else { "FAILED" }, api.get_f64(h, "time-pos")));
            if !loaded {
                ok = false;
            }
        }
        Err(e) => {
            r.push_str(&format!("loadfile: FAILED {}\n", e));
            ok = false;
        }
    }
    api.destroy(h);
    r.push_str("destroy: ok\n");

    // HDR window: every option it relies on must be understood by this libmpv build (the window itself needs a display).
    match api.create() {
        Ok(h2) => {
            base_options(api, h2);
            let embed = crate::hdr::Embed { wid: 0, script: String::new(), fonts_dir: String::new() };
            let (rejected, fatal) = crate::hdr::apply_options(api, h2, &crate::hdr::hdr_options(true, Some(&embed)));
            r.push_str(&format!("hdr options: {} (rejected: {:?})\n", if fatal { "FAILED" } else { "ok" }, rejected));
            if fatal {
                ok = false;
            }
            api.destroy(h2);
        }
        Err(e) => {
            r.push_str(&format!("hdr options: FAILED {}\n", e));
            ok = false;
        }
    }
    r.push_str(&format!("windows hdr enabled: {}\n", crate::hdr::display_hdr_enabled()));
    (r, ok)
}

/// Loads a gzip file from disk, used only by tests.
#[cfg(test)]
fn gzip(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_value() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn hash_check() {
        let h = sha256_hex(b"hello");
        assert!(hash_matches(b"hello", &h));
        assert!(hash_matches(b"hello", &h.to_uppercase()));
        assert!(!hash_matches(b"hellO", &h));
        assert!(!hash_matches(b"hello", ""));
    }

    #[test]
    fn gzip_roundtrip() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(gunzip(&gzip(&data)).unwrap(), data);
        assert!(gunzip(b"not gzip").is_err());
    }

    #[test]
    fn extract_writes_verifies_and_cleans_up() {
        let dir = std::env::temp_dir().join(format!("foyer-test-{}-{}", std::process::id(), sha256_hex(b"x").len()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("libmpv-oldversion.dll"), b"old").unwrap();
        let data = b"pretend this is a dll".to_vec();
        let sha = sha256_hex(&data);
        let gz = gzip(&data);

        let p = extract_blob(&dir, &gz, &sha).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), data);
        assert!(!dir.join("libmpv-oldversion.dll").exists());

        // A damaged copy is replaced.
        std::fs::write(&p, b"damaged").unwrap();
        let p2 = extract_blob(&dir, &gz, &sha).unwrap();
        assert_eq!(p, p2);
        assert_eq!(std::fs::read(&p2).unwrap(), data);

        // A blob that does not match the pinned hash is refused.
        let bad = extract_blob(&dir, &gzip(b"something else"), &sha);
        let _ = std::fs::remove_file(&p2);
        assert!(extract_blob(&dir, &gzip(b"something else"), &sha).is_err());
        assert!(bad.is_ok()); // the intact copy was still there at that point
        assert!(extract_blob(&dir, &[], &sha).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
