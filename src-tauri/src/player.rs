//! Embedded native video player.
//!
//! Formats the webview cannot play (AVI, RMVB, WMV, HEVC, odd MKVs …) are
//! rendered by libmpv — which embeds its own demuxers/decoders, so the app
//! has no external runtime dependency: `libmpv-2.dll` ships with the app.
//!
//! The video is drawn into a borderless native child window positioned over
//! the webview at the rectangle the frontend requests. All chrome stays
//! HTML: mpv's OSC is disabled, the surface never takes keyboard focus
//! (WM_MOUSEACTIVATE → MA_NOACTIVATE) and playback is driven over IPC
//! (pause/seek/volume/status), so the UI looks identical to webview playback.

use serde::Serialize;

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct NativeStatus {
    pub time_pos: f64,
    pub duration: f64,
    pub paused: bool,
    pub active: bool,
}

/// A rounded hole to cut out of the native video surface (child-window
/// physical pixels) so an HTML overlay control shows through.
#[derive(serde::Deserialize, Clone, Copy)]
pub struct HoleRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Corner radius.
    pub r: i32,
}

#[cfg(windows)]
pub use imp::{grab_frame_jpeg, PlayerState};

/// Non-Windows: no libmpv loader wired up yet — extraction reports
/// unavailable and callers fall back (webview capture / image crate).
#[cfg(not(windows))]
pub fn grab_frame_jpeg(
    _src: &std::path::Path,
    _max_edge: u32,
    _is_video: bool,
) -> Option<(Vec<u8>, u32, u32)> {
    None
}

#[cfg(windows)]
mod imp {
    use super::{HoleRect, NativeStatus};
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicPtr, Ordering};
    use std::sync::{Mutex, OnceLock};

    use libloading::Library;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::CreateSolidBrush;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowPos, HWND_TOP,
        MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WM_LBUTTONDOWN,
        WM_MOUSEACTIVATE, WM_MOUSEMOVE, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_VISIBLE,
    };

    type MpvHandle = *mut c_void;

    #[allow(clippy::type_complexity)]
    struct MpvApi {
        _lib: Library,
        create: unsafe extern "C" fn() -> MpvHandle,
        initialize: unsafe extern "C" fn(MpvHandle) -> c_int,
        terminate_destroy: unsafe extern "C" fn(MpvHandle),
        set_option_string:
            unsafe extern "C" fn(MpvHandle, *const c_char, *const c_char) -> c_int,
        set_property_string:
            unsafe extern "C" fn(MpvHandle, *const c_char, *const c_char) -> c_int,
        get_property_string: unsafe extern "C" fn(MpvHandle, *const c_char) -> *mut c_char,
        command: unsafe extern "C" fn(MpvHandle, *mut *const c_char) -> c_int,
        free: unsafe extern "C" fn(*mut c_void),
        // Software render API — used for headless frame extraction (video
        // posters, HEIC/exotic-TIFF decode) fully in memory.
        render_context_create:
            unsafe extern "C" fn(*mut *mut c_void, MpvHandle, *mut RenderParam) -> c_int,
        render_context_update: unsafe extern "C" fn(*mut c_void) -> u64,
        render_context_render: unsafe extern "C" fn(*mut c_void, *mut RenderParam) -> c_int,
        render_context_free: unsafe extern "C" fn(*mut c_void),
    }

    /// mpv_render_param (render.h). Values from the mpv_render_param_type
    /// enum; the SW entries follow DRM_DISPLAY_V2 = 16.
    #[repr(C)]
    pub(crate) struct RenderParam {
        kind: c_int,
        data: *mut c_void,
    }
    const RP_API_TYPE: c_int = 1;
    const RP_SW_SIZE: c_int = 17;
    const RP_SW_FORMAT: c_int = 18;
    const RP_SW_STRIDE: c_int = 19;
    const RP_SW_POINTER: c_int = 20;
    const RENDER_UPDATE_FRAME: u64 = 1;
    unsafe impl Send for MpvApi {}
    unsafe impl Sync for MpvApi {}

    static API: OnceLock<Option<MpvApi>> = OnceLock::new();

    /// Handle of the currently playing mpv instance, readable from the video
    /// window's wndproc (both live on the main thread — mutations happen in
    /// main-thread closures, so there is no cross-thread race with teardown).
    static CURRENT_MPV: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

    /// App handle for the wndproc to report mouse activity over the video
    /// surface (drives the frontend's auto-hide chrome).
    static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();
    static LAST_ACTIVITY_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn report_surface_activity() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let last = LAST_ACTIVITY_MS.load(Ordering::Relaxed);
        if now.saturating_sub(last) < 200 {
            return;
        }
        LAST_ACTIVITY_MS.store(now, Ordering::Relaxed);
        if let Some(app) = APP_HANDLE.get() {
            use tauri::Emitter;
            let _ = app.emit("native-activity", ());
        }
    }

    /// Click on the video surface = play/pause, mirroring webview playback.
    /// A click after the file finished (keep-open holds the last frame)
    /// replays from the start instead.
    fn cycle_pause_current() {
        let mpv = CURRENT_MPV.load(Ordering::SeqCst);
        if mpv.is_null() {
            return;
        }
        let Some(api) = API.get().and_then(|a| a.as_ref()) else { return };

        let eof = CString::new("eof-reached").ok().and_then(|k| {
            let raw = unsafe { (api.get_property_string)(mpv, k.as_ptr()) };
            if raw.is_null() {
                return None;
            }
            let s = unsafe { std::ffi::CStr::from_ptr(raw) }.to_string_lossy().to_string();
            unsafe { (api.free)(raw as *mut c_void) };
            Some(s)
        });
        if eof.as_deref() == Some("yes") {
            let (Ok(c0), Ok(c1), Ok(c2)) =
                (CString::new("seek"), CString::new("0"), CString::new("absolute"))
            else {
                return;
            };
            let mut args = [c0.as_ptr(), c1.as_ptr(), c2.as_ptr(), std::ptr::null()];
            unsafe { (api.command)(mpv, args.as_mut_ptr()) };
            let (Ok(k), Ok(v)) = (CString::new("pause"), CString::new("no")) else { return };
            unsafe { (api.set_property_string)(mpv, k.as_ptr(), v.as_ptr()) };
            return;
        }

        let (Ok(c0), Ok(c1)) = (CString::new("cycle"), CString::new("pause")) else { return };
        let mut args = [c0.as_ptr(), c1.as_ptr(), std::ptr::null()];
        unsafe { (api.command)(mpv, args.as_mut_ptr()) };
    }

    fn load_api(extra_dirs: &[PathBuf]) -> Option<MpvApi> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("libmpv-2.dll"));
                candidates.push(dir.join("resources").join("libmpv-2.dll"));
            }
        }
        for d in extra_dirs {
            candidates.push(d.join("libmpv-2.dll"));
        }
        candidates.push(PathBuf::from("libmpv-2.dll")); // PATH fallback

        for cand in candidates {
            let lib = match unsafe { Library::new(&cand) } {
                Ok(l) => l,
                Err(_) => continue,
            };
            unsafe {
                macro_rules! sym {
                    ($name:literal) => {
                        match lib.get($name) {
                            Ok(s) => *s,
                            Err(_) => continue,
                        }
                    };
                }
                let api = MpvApi {
                    create: sym!(b"mpv_create\0"),
                    initialize: sym!(b"mpv_initialize\0"),
                    terminate_destroy: sym!(b"mpv_terminate_destroy\0"),
                    set_option_string: sym!(b"mpv_set_option_string\0"),
                    set_property_string: sym!(b"mpv_set_property_string\0"),
                    get_property_string: sym!(b"mpv_get_property_string\0"),
                    command: sym!(b"mpv_command\0"),
                    free: sym!(b"mpv_free\0"),
                    render_context_create: sym!(b"mpv_render_context_create\0"),
                    render_context_update: sym!(b"mpv_render_context_update\0"),
                    render_context_render: sym!(b"mpv_render_context_render\0"),
                    render_context_free: sym!(b"mpv_render_context_free\0"),
                    _lib: lib,
                };
                return Some(api);
            }
        }
        None
    }

    fn api(extra_dirs: &[PathBuf]) -> Option<&'static MpvApi> {
        API.get_or_init(|| load_api(extra_dirs)).as_ref()
    }

    struct Player {
        mpv: MpvHandle,
        child: isize,
    }
    unsafe impl Send for Player {}

    #[derive(Default)]
    pub struct PlayerState {
        inner: Mutex<Option<Player>>,
    }

    unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match msg {
            // Never steal keyboard focus from the webview.
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_MOUSEMOVE => {
                // Windows re-synthesizes WM_MOUSEMOVE whenever the window
                // under a STATIONARY cursor changes (SetWindowRgn/SetWindowPos
                // during chrome toggles) — only genuine movement counts as
                // activity, or the chrome could never auto-hide.
                static LAST_MOUSE_POS: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(u64::MAX);
                let pos = (l as u64) & 0xFFFF_FFFF;
                if LAST_MOUSE_POS.swap(pos, Ordering::Relaxed) != pos {
                    report_surface_activity();
                }
                DefWindowProcW(h, msg, w, l)
            }
            WM_LBUTTONDOWN => {
                report_surface_activity();
                cycle_pause_current();
                0
            }
            _ => DefWindowProcW(h, msg, w, l),
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn class_atom() -> &'static Vec<u16> {
        static CLASS: OnceLock<Vec<u16>> = OnceLock::new();
        CLASS.get_or_init(|| {
            let name = wide("VibeSeaVideoHost");
            unsafe {
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(wndproc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: GetModuleHandleW(std::ptr::null()),
                    hIcon: std::ptr::null_mut(),
                    hCursor: std::ptr::null_mut(),
                    // Matches the lightbox backdrop (#0A0A0E, BGR order).
                    hbrBackground: CreateSolidBrush(0x000E0A0A),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: name.as_ptr(),
                };
                RegisterClassW(&wc);
            }
            name
        })
    }

    fn create_child_on_main(
        app: &tauri::AppHandle,
        parent: isize,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> Result<isize, String> {
        let (tx, rx) = std::sync::mpsc::channel::<isize>();
        let app2 = app.clone();
        app2.run_on_main_thread(move || {
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class_atom().as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                    x,
                    y,
                    w.max(16),
                    h.max(16),
                    parent as HWND,
                    std::ptr::null_mut(),
                    GetModuleHandleW(std::ptr::null()),
                    std::ptr::null(),
                )
            };
            if !hwnd.is_null() {
                // The WebView2 child windows are siblings — make sure the
                // video surface sits above them.
                unsafe {
                    SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            let _ = tx.send(hwnd as isize);
        })
        .map_err(|e| e.to_string())?;
        rx.recv_timeout(std::time::Duration::from_secs(3))
            .map_err(|_| "child window creation timed out".to_string())
            .and_then(|h| if h == 0 { Err("CreateWindowExW failed".into()) } else { Ok(h) })
    }

    fn mset(api: &MpvApi, h: MpvHandle, k: &str, v: &str) {
        let (Ok(k), Ok(v)) = (CString::new(k), CString::new(v)) else { return };
        unsafe { (api.set_option_string)(h, k.as_ptr(), v.as_ptr()) };
    }

    fn get_prop(api: &MpvApi, h: MpvHandle, k: &str) -> Option<String> {
        let k = CString::new(k).ok()?;
        let raw = unsafe { (api.get_property_string)(h, k.as_ptr()) };
        if raw.is_null() {
            return None;
        }
        let s = unsafe { std::ffi::CStr::from_ptr(raw) }
            .to_string_lossy()
            .to_string();
        unsafe { (api.free)(raw as *mut c_void) };
        Some(s)
    }

    fn set_prop(api: &MpvApi, h: MpvHandle, k: &str, v: &str) {
        let (Ok(k), Ok(v)) = (CString::new(k), CString::new(v)) else { return };
        unsafe { (api.set_property_string)(h, k.as_ptr(), v.as_ptr()) };
    }

    fn destroy(app: &tauri::AppHandle, player: Player, api: &'static MpvApi) {
        // Teardown happens entirely on the main thread: the wndproc (also
        // main thread) can therefore never observe a dangling mpv handle.
        // (Raw pointers travel as usize — Rust 2021 captures fields
        // individually, and *mut c_void itself is !Send.)
        let mpv_addr = player.mpv as usize;
        let child = player.child;
        let _ = app.run_on_main_thread(move || unsafe {
            CURRENT_MPV.store(std::ptr::null_mut(), Ordering::SeqCst);
            (api.terminate_destroy)(mpv_addr as *mut c_void);
            DestroyWindow(child as HWND);
        });
    }

    pub fn stop_impl(app: &tauri::AppHandle, state: &PlayerState) {
        let taken = state.inner.lock().unwrap().take();
        if let Some(p) = taken {
            if let Some(api) = API.get().and_then(|a| a.as_ref()) {
                destroy(app, p, api);
            }
        }
    }

    fn cmd_args(api: &MpvApi, h: MpvHandle, args: &[&str]) -> bool {
        let cstrs: Vec<CString> = match args.iter().map(|a| CString::new(*a)).collect() {
            Ok(v) => v,
            Err(_) => return false,
        };
        let mut ptrs: Vec<*const c_char> = cstrs.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe { (api.command)(h, ptrs.as_mut_ptr()) >= 0 }
    }

    /// Poll the render context until mpv has a frame ready (or the file
    /// failed to load / the deadline passed).
    fn wait_frame(api: &MpvApi, mpv: MpvHandle, rctx: *mut c_void, timeout_ms: u64) -> bool {
        let start = std::time::Instant::now();
        loop {
            let flags = unsafe { (api.render_context_update)(rctx) };
            if flags & RENDER_UPDATE_FRAME != 0 {
                return true;
            }
            if start.elapsed().as_millis() as u64 > timeout_ms {
                return false;
            }
            // keep-open holds successful files; idle-active means load failed.
            if start.elapsed().as_millis() > 400
                && get_prop(api, mpv, "idle-active").as_deref() == Some("yes")
            {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }

    fn fit_dims(w: u32, h: u32, max_edge: u32) -> (u32, u32) {
        let long = w.max(h).max(1);
        if long <= max_edge {
            return (w.max(1), h.max(1));
        }
        let s = max_edge as f64 / long as f64;
        (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1))
    }

    /// Mean luma (0..1) of an RGB0 buffer, sampled sparsely.
    fn buf_luma(buf: &[u8]) -> f64 {
        let (mut sum, mut n) = (0u64, 0u64);
        for px in buf.chunks_exact(4).step_by(13) {
            let l = 0.2126 * px[0] as f64 + 0.7152 * px[1] as f64 + 0.0722 * px[2] as f64;
            sum += l as u64;
            n += 1;
        }
        if n == 0 { 0.0 } else { sum as f64 / n as f64 / 255.0 }
    }

    /// Detail richness of an RGB0 buffer: mean squared 4-neighbour Laplacian
    /// of the grayscale plane. Flat frames (solid color, fades, heavy
    /// out-of-focus) score near zero; busy, sharp frames score high.
    fn buf_detail(buf: &[u8], w: u32, h: u32) -> f64 {
        let (w, h) = (w as usize, h as usize);
        if w < 3 || h < 3 || buf.len() < w * h * 4 {
            return 0.0;
        }
        let mut g = vec![0f32; w * h];
        for (i, px) in buf.chunks_exact(4).take(w * h).enumerate() {
            g[i] = 0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32;
        }
        let mut sum = 0f64;
        let mut n = 0u64;
        for y in 1..h - 1 {
            let row = y * w;
            for x in 1..w - 1 {
                let c = 4.0 * g[row + x]
                    - g[row + x - 1]
                    - g[row + x + 1]
                    - g[row - w + x]
                    - g[row + w + x];
                sum += (c as f64) * (c as f64);
                n += 1;
            }
        }
        if n == 0 { 0.0 } else { sum / n as f64 }
    }

    fn render_rgb(api: &MpvApi, rctx: *mut c_void, w: u32, h: u32) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let mut size = [w as c_int, h as c_int];
        let format = b"rgb0\0";
        let mut stride: usize = (w * 4) as usize;
        let mut params = [
            RenderParam { kind: RP_SW_SIZE, data: size.as_mut_ptr() as *mut c_void },
            RenderParam { kind: RP_SW_FORMAT, data: format.as_ptr() as *mut c_void },
            RenderParam { kind: RP_SW_STRIDE, data: &mut stride as *mut usize as *mut c_void },
            RenderParam { kind: RP_SW_POINTER, data: buf.as_mut_ptr() as *mut c_void },
            RenderParam { kind: 0, data: std::ptr::null_mut() },
        ];
        let rc = unsafe { (api.render_context_render)(rctx, params.as_mut_ptr()) };
        if rc < 0 { None } else { Some(buf) }
    }

    fn encode_jpeg_rgb0(buf: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for px in buf.chunks_exact(4) {
            rgb.extend_from_slice(&px[..3]);
        }
        let img = image::RgbImage::from_raw(w, h, rgb)?;
        let mut out = Vec::new();
        let mut cur = std::io::Cursor::new(&mut out);
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cur, 84);
        img.write_with_encoder(enc).ok()?;
        Some(out)
    }

    /// Headless single-frame extraction via libmpv's software renderer —
    /// fully in memory, no external processes, no temp files.
    ///
    /// Videos (`is_video`): tries frames at 15% / 35% / 60% of the duration,
    /// skipping near-black candidates (keeps the brightest as fallback).
    /// Stills: renders the (only) frame. Returns JPEG bytes + rendered dims.
    pub fn grab_frame_jpeg(
        src: &std::path::Path,
        max_edge: u32,
        is_video: bool,
    ) -> Option<(Vec<u8>, u32, u32)> {
        let api = api(&[])?;

        let mpv = unsafe { (api.create)() };
        if mpv.is_null() {
            return None;
        }
        // Everything below must funnel through this cleanup.
        let result = (|| {
            for (k, v) in [
                ("vo", "libmpv"),
                ("hwdec", "no"),
                ("ao", "null"),
                ("aid", "no"),
                ("sid", "no"),
                ("sub-auto", "no"),
                ("audio-file-auto", "no"),
                ("pause", "yes"),
                ("keep-open", "yes"),
                ("idle", "yes"),
                ("config", "no"),
                ("terminal", "no"),
                ("load-scripts", "no"),
                ("image-display-duration", "inf"),
                ("network-timeout", "5"),
            ] {
                mset(api, mpv, k, v);
            }
            if is_video {
                mset(api, mpv, "start", "15%");
            }
            if unsafe { (api.initialize)(mpv) } < 0 {
                return None;
            }

            let api_type = b"sw\0";
            let mut cparams = [
                RenderParam { kind: RP_API_TYPE, data: api_type.as_ptr() as *mut c_void },
                RenderParam { kind: 0, data: std::ptr::null_mut() },
            ];
            let mut rctx: *mut c_void = std::ptr::null_mut();
            if unsafe { (api.render_context_create)(&mut rctx, mpv, cparams.as_mut_ptr()) } < 0
                || rctx.is_null()
            {
                return None;
            }

            let grabbed = (|| {
                if !cmd_args(api, mpv, &["loadfile", &src.to_string_lossy()]) {
                    return None;
                }
                if !wait_frame(api, mpv, rctx, 12_000) {
                    return None;
                }
                // Display dimensions (aspect-corrected), with a short settle.
                let mut vw = 0u32;
                let mut vh = 0u32;
                for _ in 0..100 {
                    let dw = get_prop(api, mpv, "dwidth").and_then(|s| s.parse::<u32>().ok());
                    let dh = get_prop(api, mpv, "dheight").and_then(|s| s.parse::<u32>().ok());
                    if let (Some(w), Some(h)) = (dw, dh) {
                        if w > 0 && h > 0 {
                            vw = w;
                            vh = h;
                            break;
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                if vw == 0 || vh == 0 {
                    return None;
                }
                let (tw, th) = fit_dims(vw, vh, max_edge);

                if !is_video {
                    let buf = render_rgb(api, rctx, tw, th)?;
                    return Some((buf, tw, th));
                }

                // Videos: score every candidate. Mean luma gates out
                // black/blown-white frames; among the survivors the highest
                // detail score (mean squared Laplacian) wins — busy, sharp
                // frames beat bright-but-flat ones. If nothing passes the
                // gate, fall back to the brightest frame seen.
                let dur: f64 = get_prop(api, mpv, "duration")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.0);
                let mut best_detail: Option<(f64, Vec<u8>)> = None;
                let mut brightest: Option<(f64, Vec<u8>)> = None;
                for (i, pct) in [15.0f64, 35.0, 60.0].iter().enumerate() {
                    if i > 0 {
                        let pct_s = format!("{pct}");
                        if !cmd_args(api, mpv, &["seek", &pct_s, "absolute-percent+exact"]) {
                            break;
                        }
                        // The render-update flag can fire for redraws of the
                        // PRE-seek frame — wait until the paused seek really
                        // lands (time-pos ≈ target) before trusting it.
                        if dur > 0.0 {
                            let target = dur * pct / 100.0;
                            let tol = (dur * 0.06).max(0.5);
                            let deadline =
                                std::time::Instant::now() + std::time::Duration::from_secs(8);
                            loop {
                                let tp = get_prop(api, mpv, "time-pos")
                                    .and_then(|s| s.parse::<f64>().ok());
                                if let Some(tp) = tp {
                                    if (tp - target).abs() <= tol {
                                        break;
                                    }
                                }
                                if std::time::Instant::now() > deadline {
                                    break;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(15));
                            }
                        }
                        if !wait_frame(api, mpv, rctx, 8_000) {
                            break;
                        }
                    }
                    let Some(buf) = render_rgb(api, rctx, tw, th) else { continue };
                    let luma = buf_luma(&buf);
                    if (0.05..=0.95).contains(&luma) {
                        let detail = buf_detail(&buf, tw, th);
                        if best_detail.as_ref().map(|(d, _)| detail > *d).unwrap_or(true) {
                            best_detail = Some((detail, buf.clone()));
                        }
                    }
                    if brightest.as_ref().map(|(l, _)| luma > *l).unwrap_or(true) {
                        brightest = Some((luma, buf));
                    }
                }
                best_detail.or(brightest).map(|(_, buf)| (buf, tw, th))
            })();

            unsafe { (api.render_context_free)(rctx) };
            grabbed
        })();

        unsafe { (api.terminate_destroy)(mpv) };

        let (buf, w, h) = result?;
        let jpeg = encode_jpeg_rgb0(&buf, w, h)?;
        Some((jpeg, w, h))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn play_impl(
        app: &tauri::AppHandle,
        state: &PlayerState,
        resource_dir: Option<PathBuf>,
        parent: isize,
        path: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        start_at: f64,
    ) -> Result<(), String> {
        stop_impl(app, state);

        let extra: Vec<PathBuf> = resource_dir.into_iter().collect();
        let api = api(&extra).ok_or("libmpv-2.dll not found — native playback unavailable")?;
        let _ = APP_HANDLE.set(app.clone());

        let child = create_child_on_main(app, parent, x, y, w, h)?;

        let mpv = unsafe { (api.create)() };
        if mpv.is_null() {
            let _ = app.run_on_main_thread(move || unsafe {
                DestroyWindow(child as HWND);
            });
            return Err("mpv_create failed".into());
        }

        mset(api, mpv, "wid", &child.to_string());
        mset(api, mpv, "osc", "no");
        mset(api, mpv, "config", "no");
        mset(api, mpv, "terminal", "no");
        mset(api, mpv, "input-default-bindings", "no");
        mset(api, mpv, "input-cursor", "no");
        mset(api, mpv, "cursor-autohide", "no");
        mset(api, mpv, "keep-open", "yes");
        mset(api, mpv, "hwdec", "auto-safe");
        mset(api, mpv, "vo", "gpu-next,gpu,direct3d");
        mset(api, mpv, "background-color", "#0A0A0E");
        mset(api, mpv, "background", "#0A0A0E");
        // Auto-load external subtitles next to the file (movie.srt, movie.chs.ass …).
        mset(api, mpv, "sub-auto", "fuzzy");
        mset(api, mpv, "slang", "chs,sc,zh,chi,cmn,eng,en");
        mset(api, mpv, "audio-client-name", "VibeSEA");
        if start_at > 0.5 {
            // Resume playback ("continue watching").
            mset(api, mpv, "start", &format!("{start_at:.2}"));
        }

        if unsafe { (api.initialize)(mpv) } < 0 {
            unsafe { (api.terminate_destroy)(mpv) };
            let _ = app.run_on_main_thread(move || unsafe {
                DestroyWindow(child as HWND);
            });
            return Err("mpv_initialize failed".into());
        }

        let cmd_load = CString::new("loadfile").unwrap();
        let cmd_path = CString::new(path).map_err(|_| "bad path".to_string())?;
        let mut args = [cmd_load.as_ptr(), cmd_path.as_ptr(), std::ptr::null()];
        if unsafe { (api.command)(mpv, args.as_mut_ptr()) } < 0 {
            unsafe { (api.terminate_destroy)(mpv) };
            let _ = app.run_on_main_thread(move || unsafe {
                DestroyWindow(child as HWND);
            });
            return Err("mpv loadfile failed".into());
        }

        *state.inner.lock().unwrap() = Some(Player { mpv, child });
        let mpv_addr = mpv as usize;
        let _ = app.run_on_main_thread(move || {
            CURRENT_MPV.store(mpv_addr as *mut c_void, Ordering::SeqCst);
        });
        Ok(())
    }

    pub fn set_rect_impl(app: &tauri::AppHandle, state: &PlayerState, x: i32, y: i32, w: i32, h: i32) {
        let child = state.inner.lock().unwrap().as_ref().map(|p| p.child);
        if let Some(child) = child {
            let _ = app.run_on_main_thread(move || unsafe {
                SetWindowPos(
                    child as HWND,
                    std::ptr::null_mut(),
                    x,
                    y,
                    w.max(16),
                    h.max(16),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            });
        }
    }

    /// Punch rounded holes into the video surface exactly where the HTML
    /// overlay controls sit (child-window physical px). The surface itself
    /// never moves or resizes — the picture stays full-bleed and the holes
    /// reveal the webview bars beneath; an empty list restores the full
    /// surface when the chrome auto-hides.
    pub fn set_holes_impl(app: &tauri::AppHandle, state: &PlayerState, holes: Vec<HoleRect>) {
        let child = state.inner.lock().unwrap().as_ref().map(|p| p.child);
        let Some(child) = child else { return };
        let _ = app.run_on_main_thread(move || unsafe {
            use windows_sys::Win32::Foundation::RECT;
            use windows_sys::Win32::Graphics::Gdi::{
                CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn,
                RGN_DIFF,
            };
            use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
            let hwnd = child as HWND;
            if holes.is_empty() {
                SetWindowRgn(hwnd, std::ptr::null_mut(), 1);
                return;
            }
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetClientRect(hwnd, &mut rc) == 0 {
                return;
            }
            let full = CreateRectRgn(0, 0, rc.right, rc.bottom);
            for h in &holes {
                let hole =
                    CreateRoundRectRgn(h.x, h.y, h.x + h.w.max(1), h.y + h.h.max(1), h.r, h.r);
                CombineRgn(full, full, hole, RGN_DIFF);
                DeleteObject(hole as _);
            }
            // SetWindowRgn takes ownership of the region handle.
            SetWindowRgn(hwnd, full, 1);
        });
    }

    fn with_mpv<R>(state: &PlayerState, f: impl FnOnce(&'static MpvApi, MpvHandle) -> R) -> Option<R> {
        let guard = state.inner.lock().unwrap();
        let p = guard.as_ref()?;
        let api = API.get().and_then(|a| a.as_ref())?;
        Some(f(api, p.mpv))
    }

    pub fn pause_impl(state: &PlayerState, paused: bool) {
        with_mpv(state, |api, h| set_prop(api, h, "pause", if paused { "yes" } else { "no" }));
    }

    pub fn seek_impl(state: &PlayerState, position: f64) {
        with_mpv(state, |api, h| set_prop(api, h, "time-pos", &format!("{position:.3}")));
    }

    pub fn volume_impl(state: &PlayerState, volume: f64) {
        with_mpv(state, |api, h| {
            set_prop(api, h, "volume", &format!("{:.0}", volume.clamp(0.0, 130.0)))
        });
    }

    pub fn status_impl(state: &PlayerState) -> NativeStatus {
        with_mpv(state, |api, h| NativeStatus {
            time_pos: get_prop(api, h, "time-pos").and_then(|s| s.parse().ok()).unwrap_or(0.0),
            duration: get_prop(api, h, "duration").and_then(|s| s.parse().ok()).unwrap_or(0.0),
            paused: get_prop(api, h, "pause").map(|s| s == "yes").unwrap_or(false),
            active: true,
        })
        .unwrap_or_default()
    }
}

// ---------------------------------------------------------------- commands

#[cfg(windows)]
mod cmds {
    use super::*;
    use std::path::PathBuf;
    use tauri::{AppHandle, Manager, State};

    fn parent_hwnd(app: &AppHandle) -> Result<isize, String> {
        let win = app
            .get_webview_window("main")
            .ok_or("main window missing")?;
        let hwnd = win.hwnd().map_err(|e| e.to_string())?;
        Ok(hwnd.0 as isize)
    }

    #[tauri::command]
    #[allow(clippy::too_many_arguments)]
    pub fn native_play(
        app: AppHandle,
        state: State<crate::AppState>,
        player: State<PlayerState>,
        path: String,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        start_at: Option<f64>,
    ) -> Result<(), String> {
        let p = PathBuf::from(&path);
        crate::ensure_within_roots(&state, &p)?;
        let parent = parent_hwnd(&app)?;
        let res_dir = app.path().resource_dir().ok();
        imp::play_impl(&app, &player, res_dir, parent, &path, x, y, w, h, start_at.unwrap_or(0.0))
    }

    #[tauri::command]
    pub fn native_stop(app: AppHandle, player: State<PlayerState>) {
        imp::stop_impl(&app, &player);
    }

    #[tauri::command]
    pub fn native_set_rect(app: AppHandle, player: State<PlayerState>, x: i32, y: i32, w: i32, h: i32) {
        imp::set_rect_impl(&app, &player, x, y, w, h);
    }

    #[tauri::command]
    pub fn native_set_holes(app: AppHandle, player: State<PlayerState>, holes: Vec<HoleRect>) {
        imp::set_holes_impl(&app, &player, holes);
    }

    #[tauri::command]
    pub fn native_pause(player: State<PlayerState>, paused: bool) {
        imp::pause_impl(&player, paused);
    }

    #[tauri::command]
    pub fn native_seek(player: State<PlayerState>, position: f64) {
        imp::seek_impl(&player, position);
    }

    #[tauri::command]
    pub fn native_set_volume(player: State<PlayerState>, volume: f64) {
        imp::volume_impl(&player, volume);
    }

    #[tauri::command]
    pub fn native_status(player: State<PlayerState>) -> NativeStatus {
        imp::status_impl(&player)
    }
}

#[cfg(windows)]
pub use cmds::*;

// Non-Windows: native playback not wired up yet — commands exist so the
// frontend can call them uniformly; they report "unavailable".

#[cfg(not(windows))]
#[derive(Default)]
pub struct PlayerState;

#[cfg(not(windows))]
mod cmds_stub {
    use super::*;
    use tauri::{AppHandle, State};

    #[tauri::command]
    #[allow(clippy::too_many_arguments)]
    pub fn native_play(
        _app: AppHandle,
        _state: State<crate::AppState>,
        _player: State<PlayerState>,
        _path: String,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _start_at: Option<f64>,
    ) -> Result<(), String> {
        Err("native playback is not available on this platform yet".into())
    }

    #[tauri::command]
    pub fn native_stop(_app: AppHandle, _player: State<PlayerState>) {}

    #[tauri::command]
    pub fn native_set_rect(_app: AppHandle, _player: State<PlayerState>, _x: i32, _y: i32, _w: i32, _h: i32) {}

    #[tauri::command]
    pub fn native_set_holes(_app: AppHandle, _player: State<PlayerState>, _holes: Vec<HoleRect>) {}

    #[tauri::command]
    pub fn native_pause(_player: State<PlayerState>, _paused: bool) {}

    #[tauri::command]
    pub fn native_seek(_player: State<PlayerState>, _position: f64) {}

    #[tauri::command]
    pub fn native_set_volume(_player: State<PlayerState>, _volume: f64) {}

    #[tauri::command]
    pub fn native_status(_player: State<PlayerState>) -> NativeStatus {
        NativeStatus::default()
    }
}

#[cfg(not(windows))]
pub use cmds_stub::*;
