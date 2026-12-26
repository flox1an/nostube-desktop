use std::ffi::{CStr, CString, c_int, c_void};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Result, anyhow};

use crate::gpu_video::{GpuRenderer, GpuVideo, MPV_OWNS_OUTPUT};

#[path = "mpv_ffi.rs"]
mod ffi;
use ffi::*;

#[path = "mpv_render_context.rs"]
mod render_context;
use render_context::*;

#[cfg(target_os = "windows")]
#[path = "mpv_window_output.rs"]
mod window_output;

#[path = "mpv_picture.rs"]
mod picture;
use picture::Picture;

#[path = "mpv_source.rs"]
mod source;

#[path = "mpv_control.rs"]
mod control;
use control::{control_loop, sanitize_start_secs};

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackInfo {
    pub id: i64,
    pub lang: Option<String>,
    pub title: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// Parses mpv's `track-list` JSON property into `(audio_tracks, video_tracks)`.
pub fn parse_track_list(json: &str) -> (Vec<TrackInfo>, Vec<TrackInfo>) {
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(json) else {
        return (Vec::new(), Vec::new());
    };
    let mut audio = Vec::new();
    let mut video = Vec::new();
    for item in items {
        let Some(kind) = item.get("type").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(id) = item.get("id").and_then(|v| v.as_i64()) else {
            continue;
        };
        // Ignore attached album-art streams in video tracks.
        if kind == "video" && item.get("albumart").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let info = TrackInfo {
            id,
            lang: item
                .get("lang")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            title: item
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            codec: item
                .get("codec")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            selected: item
                .get("selected")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            width: item
                .get("demux-w")
                .and_then(|v| v.as_u64())
                .filter(|&w| w > 0)
                .and_then(|w| u32::try_from(w).ok()),
            height: item
                .get("demux-h")
                .and_then(|v| v.as_u64())
                .filter(|&h| h > 0)
                .and_then(|h| u32::try_from(h).ok()),
        };
        match kind {
            "audio" => audio.push(info),
            "video" => video.push(info),
            _ => {}
        }
    }
    (audio, video)
}

#[derive(Clone, Debug)]
pub struct PlaybackState {
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub buffering: bool,
    pub volume: f64,
    pub eof: bool,
    pub status_text: String,
    pub current_url: Option<String>,
    pub video_width: u32,
    pub video_height: u32,
    pub speed: f64,
    pub muted: bool,
    pub sub_visible: bool,
    pub has_subtitles: bool,
    pub selected_sub_index: Option<usize>,
    pub audio_tracks: Vec<TrackInfo>,
    pub video_tracks: Vec<TrackInfo>,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            position: 0.0,
            duration: 0.0,
            paused: false,
            buffering: false,
            volume: 0.0,
            eof: false,
            status_text: String::new(),
            current_url: None,
            video_width: 0,
            video_height: 0,
            speed: 1.0,
            muted: false,
            sub_visible: true,
            has_subtitles: false,
            selected_sub_index: None,
            audio_tracks: Vec::new(),
            video_tracks: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Internal messaging & thread-safety wrappers
// ---------------------------------------------------------------------------

type WakeupSignal = (Mutex<bool>, Condvar);

enum PlayerCommand {
    LoadUrls {
        urls: Vec<String>,
        subtitles: Vec<String>,
        start_secs: f64,
        start_paused: bool,
        /// See `Picture::begin_load`.
        load: u64,
    },
    #[allow(dead_code)]
    Stop,
    TogglePause,
    #[allow(dead_code)]
    SetPause(bool),
    SeekAbsolute(f64),
    SeekRelative(f64),
    SeekLiveEdge,
    /// One picture forward or back.
    StepFrame {
        forward: bool,
    },
    SetVolume(f64),
    SetSpeed(f64),
    /// Seconds by which the sound plays later than the picture, as set by the user.
    SetAudioOffset(f64),
    SetLoudnessNormalization(bool),
    ToggleMute,
    ToggleSubtitles,
    SelectSubtitle(Option<usize>),
    SelectAudioTrack(i64),
    SelectVideoTrack(i64),
    SelectUrl {
        url: String,
        start_secs: Option<f64>,
    },
    Shutdown,
}

struct SendMpvHandle(*mut MpvHandle);
// SAFETY: Only the single control/event thread accesses this `mpv_handle` until it exits;
// teardown happens in `Drop` after joining the thread.
unsafe impl Send for SendMpvHandle {}

struct SendRenderCtx(*mut MpvRenderContext);
// SAFETY: Only the single render thread calls `mpv_render_*` functions on this context;
// freeing happens in `Drop` after joining the render thread.
unsafe impl Send for SendRenderCtx {}

struct RawMpvHandles {
    mpv: *mut MpvHandle,
    render_ctx: *mut MpvRenderContext,
    cb_ctx: *mut Arc<WakeupSignal>,
}
// SAFETY: Accessed exclusively inside `MpvPlayer::drop` after coordinating worker thread joins.
unsafe impl Send for RawMpvHandles {}
unsafe impl Sync for RawMpvHandles {}

/// Invoked by libmpv on arbitrary internal threads when a frame update is ready.
/// MUST NOT call any `mpv_*` functions.
unsafe extern "C" fn render_update_callback(cb_ctx: *mut c_void) {
    if cb_ctx.is_null() {
        return;
    }
    // SAFETY: `cb_ctx` points to a leaked `Box<Arc<WakeupSignal>>` freed only in `Drop`
    // after both `mpv_render_context_free` and `mpv_terminate_destroy` have completed.
    let signal = unsafe { &*(cb_ctx as *const Arc<WakeupSignal>) };
    let (lock, cvar) = &**signal;
    if let Ok(mut dirty) = lock.lock() {
        *dirty = true;
        cvar.notify_one();
    }
}

/// Fits the video's aspect ratio within 1280x720 (default 1280x720 if unknown),
/// rounding width to a multiple of 16 (64-byte stride alignment) and height to
/// a multiple of 2, with minimum dimensions of 320x180.
fn normalize_rotation_deg(raw_deg: i64) -> u32 {
    let wrapped = raw_deg.rem_euclid(360);
    (((wrapped + 45) / 90) * 90 % 360) as u32
}

fn oriented_dimensions(w: u32, h: u32, rotate_deg: u32) -> (u32, u32) {
    if rotate_deg == 90 || rotate_deg == 270 {
        (h, w)
    } else {
        (w, h)
    }
}

/// Rotates a packed BGRA buffer clockwise by 0/90/180/270 degrees.
#[cfg(test)]
fn rotate_bgra(src: Vec<u8>, w: u32, h: u32, rotate_deg: u32) -> (Vec<u8>, u32, u32) {
    rotate_bgra_from(&src, w, h, rotate_deg).unwrap_or((src, w, h))
}

/// Rotated copy of a borrowed BGRA buffer, or `None` when no rotation applies. Lets
/// the render thread keep reusing its scratch buffer for rotated videos.
fn rotate_bgra_from(src: &[u8], w: u32, h: u32, rotate_deg: u32) -> Option<(Vec<u8>, u32, u32)> {
    let w_usize = w as usize;
    let h_usize = h as usize;
    if rotate_deg == 0 || w_usize == 0 || h_usize == 0 {
        return None;
    }
    if src.len() != w_usize * h_usize * 4 {
        return None;
    }

    match rotate_deg {
        90 => {
            let mut dst = vec![0u8; src.len()];
            let dst_w = h_usize;
            for y in 0..h_usize {
                let dst_x = h_usize - 1 - y;
                let src_row = y * w_usize;
                for x in 0..w_usize {
                    let s = (src_row + x) * 4;
                    let d = (x * dst_w + dst_x) * 4;
                    dst[d..d + 4].copy_from_slice(&src[s..s + 4]);
                }
            }
            Some((dst, h, w))
        }
        180 => {
            let mut dst = vec![0u8; src.len()];
            let total_px = w_usize * h_usize;
            for i in 0..total_px {
                let s = i * 4;
                let d = (total_px - 1 - i) * 4;
                dst[d..d + 4].copy_from_slice(&src[s..s + 4]);
            }
            Some((dst, w, h))
        }
        270 => {
            let mut dst = vec![0u8; src.len()];
            let dst_w = h_usize;
            for y in 0..h_usize {
                let dst_x = y;
                let src_row = y * w_usize;
                for x in 0..w_usize {
                    let s = (src_row + x) * 4;
                    let dst_y = w_usize - 1 - x;
                    let d = (dst_y * dst_w + dst_x) * 4;
                    dst[d..d + 4].copy_from_slice(&src[s..s + 4]);
                }
            }
            Some((dst, h, w))
        }
        _ => None,
    }
}

fn compute_render_size(src_w: u32, src_h: u32) -> (u32, u32) {
    const MAX_W: u32 = 1280;
    const MAX_H: u32 = 720;
    const MIN_W: u32 = 320;
    const MIN_H: u32 = 180;

    if src_w == 0 || src_h == 0 {
        return (MAX_W, MAX_H);
    }

    let aspect = src_w as f64 / src_h as f64;
    let max_aspect = MAX_W as f64 / MAX_H as f64;

    let (w, h) = if aspect >= max_aspect {
        let w = MAX_W as f64;
        (w, w / aspect)
    } else {
        let h = MAX_H as f64;
        (h * aspect, h)
    };

    let w = w.clamp(MIN_W as f64, MAX_W as f64);
    let h = h.clamp(MIN_H as f64, MAX_H as f64);

    let rw = ((w.round() as u32) / 16 * 16).clamp(MIN_W, MAX_W);
    let rh = ((h.round() as u32) / 2 * 2).clamp(MIN_H, MAX_H);

    (rw, rh)
}

fn lock_unpoisoned<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------
// MpvPlayer implementation
// ---------------------------------------------------------------------------

pub struct MpvPlayer {
    cmd_tx: Mutex<mpsc::Sender<PlayerCommand>>,
    state: Arc<Mutex<PlaybackState>>,
    picture: Arc<Picture>,
    /// Set when frames are shown on the GPU; `picture.frames` then stays empty.
    gpu: Option<Arc<GpuVideo>>,
    render_wakeup: Arc<WakeupSignal>,
    shutdown: Arc<AtomicBool>,
    render_thread: Option<JoinHandle<()>>,
    control_thread: Option<JoinHandle<()>>,
    raw: RawMpvHandles,
}

impl MpvPlayer {
    /// Renders into `gpu` if possible, otherwise in software.
    pub(crate) fn new(gpu: Option<GpuVideo>) -> Result<Self> {
        // SAFETY: Creating a fresh mpv handle; requires LC_NUMERIC="C" (Rust default).
        let mpv = unsafe { mpv_create() };
        if mpv.is_null() {
            return Err(anyhow!(
                "mpv_create() returned NULL (check memory and LC_NUMERIC=C)"
            ));
        }

        let gpu = gpu.map(Arc::new);
        let hwdec = if gpu.is_some() && !MPV_OWNS_OUTPUT {
            HWDEC_GPU
        } else {
            HWDEC_SOFTWARE
        };

        let options: &[(&CStr, &CStr)] = &[
            (c"vo", c"libmpv"),
            (c"hwdec", hwdec),
            (c"keep-open", c"yes"),
            (c"ytdl", c"no"),
            // The app finds the subtitle files itself, so that its menu lists them.
            (c"sub-auto", c"no"),
            (c"cache", c"yes"),
            (c"demuxer-max-bytes", c"64MiB"),
            (c"network-timeout", c"15"),
            (
                c"user-agent",
                c"Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            ),
            (c"hls-bitrate", c"max"),
            (c"volume", c"80"),
            (c"osc", c"no"),
            (c"osd-level", c"0"),
            (c"terminal", c"no"),
        ];

        for &(name, value) in options {
            let rc = set_option_string(mpv, name, value);
            if rc < 0 {
                if name == c"vo" {
                    // SAFETY: Initializing failed before worker threads exist.
                    unsafe { mpv_terminate_destroy(mpv) };
                    return Err(anyhow!(
                        "Failed to set mpv option {:?}={:?}: {}",
                        name,
                        value,
                        error_string(rc)
                    ));
                }
                eprintln!(
                    "mpv_player: warning setting option {:?}={:?}: {}",
                    name,
                    value,
                    error_string(rc)
                );
            }
        }

        // A log file for bug reports, as there is no other way to see what mpv is doing.
        if let Some(path) = std::env::var("NOSTUBE_MPV_LOG")
            .ok()
            .and_then(|path| CString::new(path).ok())
        {
            set_option_string(mpv, c"log-file", &path);
        }

        // SAFETY: `mpv` is valid and uninitialized.
        let init_rc = unsafe { mpv_initialize(mpv) };
        if init_rc < 0 {
            unsafe { mpv_terminate_destroy(mpv) };
            return Err(anyhow!(
                "mpv_initialize() failed: {}",
                error_string(init_rc)
            ));
        }

        // Prefer the GPU; without a usable GL context everything runs in software.
        // An output of mpv's own replaces the software context later (see `window_output`).
        let gpu_ctx = gpu
            .as_deref()
            .filter(|_| !MPV_OWNS_OUTPUT)
            .and_then(|gpu| create_gl_render_context(mpv, gpu));
        let (render_ctx, gpu) = match gpu_ctx {
            Some(ctx) => (ctx, gpu),
            None => {
                if gpu.is_some() && !MPV_OWNS_OUTPUT {
                    eprintln!("mpv_player: GPU rendering unavailable, using software");
                    set_option_string(mpv, c"hwdec", HWDEC_SOFTWARE);
                }
                match create_sw_render_context(mpv) {
                    Ok(ctx) => (ctx, gpu.filter(|_| MPV_OWNS_OUTPUT)),
                    Err(err) => {
                        unsafe { mpv_terminate_destroy(mpv) };
                        return Err(err);
                    }
                }
            }
        };

        eprintln!(
            "[mpv] video output: {}",
            if gpu.is_some() { "GPU" } else { "software" }
        );

        let render_wakeup: Arc<WakeupSignal> = Arc::new((Mutex::new(false), Condvar::new()));
        #[cfg(target_os = "linux")]
        if let Some(gpu) = &gpu {
            gpu.redraw_through(Arc::clone(&render_wakeup));
        }
        let cb_ctx_box: Box<Arc<WakeupSignal>> = Box::new(Arc::clone(&render_wakeup));
        let cb_ctx_ptr = Box::into_raw(cb_ctx_box);

        // SAFETY: `render_ctx` is valid; `cb_ctx_ptr` remains valid until after teardown in `Drop`.
        unsafe {
            mpv_render_context_set_update_callback(
                render_ctx,
                Some(render_update_callback),
                cb_ctx_ptr as *mut c_void,
            );
        }

        let state = Arc::new(Mutex::new(PlaybackState {
            volume: 80.0,
            speed: 1.0,
            sub_visible: true,
            status_text: "Ready".to_string(),
            ..Default::default()
        }));
        let picture = Arc::new(Picture::new(gpu.clone(), Arc::clone(&render_wakeup)));
        let shutdown = Arc::new(AtomicBool::new(false));
        let shared_video_w = Arc::new(AtomicU32::new(0));
        let shared_video_h = Arc::new(AtomicU32::new(0));
        let shared_video_rotate = Arc::new(AtomicU32::new(0));

        let (cmd_tx, cmd_rx) = mpsc::channel();

        let render_thread = {
            let render_ctx_send = SendRenderCtx(render_ctx);
            let wakeup = Arc::clone(&render_wakeup);
            let shutdown = Arc::clone(&shutdown);
            let picture = Arc::clone(&picture);
            let video_w = Arc::clone(&shared_video_w);
            let video_h = Arc::clone(&shared_video_h);
            let video_rotate = Arc::clone(&shared_video_rotate);
            let gpu = gpu.clone().filter(|_| !MPV_OWNS_OUTPUT);

            thread::Builder::new()
                .name("mpv-render".to_string())
                .spawn(move || {
                    render_loop(
                        render_ctx_send,
                        gpu,
                        wakeup,
                        shutdown,
                        picture,
                        video_w,
                        video_h,
                        video_rotate,
                    );
                })
        };

        let render_thread = match render_thread {
            Ok(h) => h,
            Err(err) => {
                unsafe {
                    free_render_context(render_ctx, gpu.as_deref());
                    mpv_terminate_destroy(mpv);
                    drop(Box::from_raw(cb_ctx_ptr));
                }
                return Err(anyhow!("Failed to spawn mpv render thread: {err}"));
            }
        };

        let control_thread = {
            let mpv_send = SendMpvHandle(mpv);
            let shutdown = Arc::clone(&shutdown);
            let state = Arc::clone(&state);
            let video_w = Arc::clone(&shared_video_w);
            let video_h = Arc::clone(&shared_video_h);
            let video_rotate = Arc::clone(&shared_video_rotate);
            let picture = Arc::clone(&picture);
            #[cfg(target_os = "windows")]
            let gpu = gpu.clone();

            thread::Builder::new()
                .name("mpv-control".to_string())
                .spawn(move || {
                    control_loop(
                        mpv_send,
                        cmd_rx,
                        shutdown,
                        state,
                        video_w,
                        video_h,
                        video_rotate,
                        picture,
                        #[cfg(target_os = "windows")]
                        gpu,
                    );
                })
        };

        let control_thread = match control_thread {
            Ok(h) => h,
            Err(err) => {
                shutdown.store(true, Ordering::SeqCst);
                {
                    let (lock, cvar) = &*render_wakeup;
                    *lock_unpoisoned(lock) = true;
                    cvar.notify_all();
                }
                let _ = render_thread.join();
                unsafe {
                    free_render_context(render_ctx, gpu.as_deref());
                    mpv_terminate_destroy(mpv);
                    drop(Box::from_raw(cb_ctx_ptr));
                }
                return Err(anyhow!("Failed to spawn mpv control thread: {err}"));
            }
        };

        Ok(Self {
            cmd_tx: Mutex::new(cmd_tx),
            state,
            picture,
            gpu,
            render_wakeup,
            shutdown,
            render_thread: Some(render_thread),
            control_thread: Some(control_thread),
            raw: RawMpvHandles {
                mpv,
                render_ctx,
                cb_ctx: cb_ctx_ptr,
            },
        })
    }

    pub fn load_urls(&self, urls: Vec<String>, subtitles: Vec<String>, start_secs: f64) {
        self.load_urls_with_pause(urls, subtitles, start_secs, false);
    }

    pub fn load_urls_paused(&self, urls: Vec<String>, subtitles: Vec<String>, start_secs: f64) {
        self.load_urls_with_pause(urls, subtitles, start_secs, true);
    }

    fn load_urls_with_pause(
        &self,
        urls: Vec<String>,
        subtitles: Vec<String>,
        start_secs: f64,
        start_paused: bool,
    ) {
        let load = self.picture.begin_load();
        {
            // Don't report an error of the previous source until the control thread gets to it.
            let mut state = lock_unpoisoned(&self.state);
            state.buffering = true;
            state.eof = false;
            state.paused = start_paused;
            state.status_text = "Loading...".to_string();
        }
        self.send_cmd(PlayerCommand::LoadUrls {
            urls,
            subtitles,
            start_secs,
            start_paused,
            load,
        });
    }

    #[allow(dead_code)]
    pub fn stop(&self) {
        self.send_cmd(PlayerCommand::Stop);
    }

    pub fn toggle_pause(&self) {
        self.send_cmd(PlayerCommand::TogglePause);
    }

    pub fn seek_absolute(&self, secs: f64) {
        self.send_cmd(PlayerCommand::SeekAbsolute(secs));
    }

    pub fn seek_relative(&self, delta_secs: f64) {
        self.send_cmd(PlayerCommand::SeekRelative(delta_secs));
    }

    /// Shows the next or previous picture. Only useful while paused.
    pub fn step_frame(&self, forward: bool) {
        self.send_cmd(PlayerCommand::StepFrame { forward });
    }

    pub fn seek_live_edge(&self) {
        self.send_cmd(PlayerCommand::SeekLiveEdge);
    }

    pub fn set_volume(&self, vol: f64) {
        self.send_cmd(PlayerCommand::SetVolume(vol));
    }

    pub fn set_speed(&self, speed: f64) {
        self.send_cmd(PlayerCommand::SetSpeed(speed));
    }

    pub fn set_audio_offset(&self, secs: f64) {
        self.send_cmd(PlayerCommand::SetAudioOffset(secs));
    }

    pub fn set_loudness_normalization(&self, enabled: bool) {
        self.send_cmd(PlayerCommand::SetLoudnessNormalization(enabled));
    }

    pub fn toggle_mute(&self) {
        self.send_cmd(PlayerCommand::ToggleMute);
    }

    #[allow(dead_code)]
    pub fn toggle_subtitles(&self) {
        self.send_cmd(PlayerCommand::ToggleSubtitles);
    }

    pub fn select_subtitle(&self, index: Option<usize>) {
        self.send_cmd(PlayerCommand::SelectSubtitle(index));
    }

    pub fn select_audio_track(&self, id: i64) {
        self.send_cmd(PlayerCommand::SelectAudioTrack(id));
    }

    pub fn select_video_track(&self, id: i64) {
        self.send_cmd(PlayerCommand::SelectVideoTrack(id));
    }

    pub fn select_url(&self, url: String) {
        self.send_cmd(PlayerCommand::SelectUrl {
            url,
            start_secs: None,
        });
    }

    pub fn select_url_at(&self, url: String, start_secs: f64) {
        self.send_cmd(PlayerCommand::SelectUrl {
            url,
            start_secs: sanitize_start_secs(start_secs),
        });
    }

    /// One consumer. Emptying the slot marks the frame as delivered.
    pub fn take_latest_frame(&self) -> Option<VideoFrame> {
        self.picture.frames.take()
    }

    /// The GPU output, if this player renders on the GPU.
    pub(crate) fn gpu_video(&self) -> Option<Arc<GpuVideo>> {
        self.gpu.clone()
    }

    /// Whether the GPU output shows a frame of the current source.
    pub(crate) fn gpu_has_frame(&self) -> bool {
        self.gpu.as_ref().is_some_and(|gpu| gpu.has_frame())
    }

    pub fn state(&self) -> PlaybackState {
        lock_unpoisoned(&self.state).clone()
    }

    fn send_cmd(&self, cmd: PlayerCommand) {
        let _ = lock_unpoisoned(&self.cmd_tx).send(cmd);
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        // 1. Signal shutdown to both threads.
        self.shutdown.store(true, Ordering::SeqCst);
        self.send_cmd(PlayerCommand::Shutdown);

        // 2. Wake render thread.
        {
            let (lock, cvar) = &*self.render_wakeup;
            *lock_unpoisoned(lock) = true;
            cvar.notify_all();
        }

        // 3. Join render thread so no mpv_render_* calls remain active.
        if let Some(handle) = self.render_thread.take() {
            let _ = handle.join();
        }

        // 4. Unregister update callback and free render context BEFORE destroying mpv.
        if !self.raw.render_ctx.is_null() {
            // SAFETY: Render thread has joined; no other thread calls `mpv_render_*`.
            unsafe {
                free_render_context(self.raw.render_ctx, self.gpu.as_deref());
            }
            self.raw.render_ctx = ptr::null_mut();
        }

        // 5. Join control/event thread so no mpv_* calls remain active.
        if let Some(handle) = self.control_thread.take() {
            let _ = handle.join();
        }

        // 6. Terminate and destroy mpv handle.
        if !self.raw.mpv.is_null() {
            // SAFETY: Render context is freed and control thread has joined.
            unsafe {
                mpv_terminate_destroy(self.raw.mpv);
            }
            self.raw.mpv = ptr::null_mut();
        }

        // 7. Reclaim callback userdata box safely after mpv core is completely destroyed.
        if !self.raw.cb_ctx.is_null() {
            // SAFETY: No mpv threads exist anymore to invoke the callback.
            unsafe {
                drop(Box::from_raw(self.raw.cb_ctx));
            }
            self.raw.cb_ctx = ptr::null_mut();
        }
    }
}

// ---------------------------------------------------------------------------
// Dedicated Render Thread (ONLY calls mpv_render_* functions)
// ---------------------------------------------------------------------------

fn render_loop(
    render_ctx: SendRenderCtx,
    gpu: Option<Arc<GpuVideo>>,
    wakeup: Arc<WakeupSignal>,
    shutdown: Arc<AtomicBool>,
    picture: Arc<Picture>,
    video_w: Arc<AtomicU32>,
    video_h: Arc<AtomicU32>,
    video_rotate: Arc<AtomicU32>,
) {
    let ctx = render_ctx.0;
    // Reused render target for rotated videos (their output is a fresh rotated copy).
    let mut scratch: Vec<u8> = Vec::new();
    let mut gpu_renderer = gpu.map(GpuRenderer::new);

    while !shutdown.load(Ordering::Acquire) {
        // Wait for update callback signal or 100ms timeout to check shutdown flag.
        {
            let (lock, cvar) = &*wakeup;
            let mut dirty = lock_unpoisoned(lock);
            if !*dirty && !shutdown.load(Ordering::Acquire) {
                let (guard, _) = cvar
                    .wait_timeout(dirty, Duration::from_millis(100))
                    .unwrap_or_else(|e| e.into_inner());
                dirty = guard;
            }
            *dirty = false;
        }

        if shutdown.load(Ordering::Acquire) {
            break;
        }

        // SAFETY: Render thread exclusively calls `mpv_render_*` functions on `ctx`.
        let flags = unsafe { mpv_render_context_update(ctx) };
        let redraw = picture.take_redraw_request()
            || gpu_renderer.as_ref().is_some_and(GpuRenderer::needs_redraw);
        if (flags & MPV_RENDER_UPDATE_FRAME) == 0 && !redraw {
            continue;
        }

        if let Some(renderer) = &mut gpu_renderer {
            // Unlike the software renderer, mpv's GL renderer applies the rotation itself.
            let oriented = oriented_dimensions(
                video_w.load(Ordering::Relaxed),
                video_h.load(Ordering::Relaxed),
                video_rotate.load(Ordering::Relaxed),
            );
            let drawn = renderer.render(oriented, |fbo, w, h| draw_to_framebuffer(ctx, fbo, w, h));
            if drawn {
                // SAFETY: Matches a successful render call on this thread.
                unsafe { mpv_render_context_report_swap(ctx) };
            }
            continue;
        }

        let (width, height) = compute_render_size(
            video_w.load(Ordering::Relaxed),
            video_h.load(Ordering::Relaxed),
        );
        let mut size: [c_int; 2] = [width as c_int, height as c_int];
        let format = c"bgr0";
        let mut stride: usize = (width as usize) * 4;
        let len = stride * (height as usize);
        let rot = video_rotate.load(Ordering::Relaxed);
        // Unrotated frames are handed to the UI as-is, so they need their own buffer;
        // rotated frames render into the reused scratch buffer instead.
        let mut buf = if rot == 0 {
            vec![0u8; len]
        } else {
            let mut reused = std::mem::take(&mut scratch);
            reused.resize(len, 0);
            reused
        };

        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_FORMAT,
                data: format.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_STRIDE,
                data: (&mut stride as *mut usize) as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_POINTER,
                data: buf.as_mut_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];

        // SAFETY: All pointers in `params` remain valid for the duration of this call;
        // `buf` has exactly `stride * height` bytes, and `stride` is 64-byte aligned.
        let rc = unsafe { mpv_render_context_render(ctx, params.as_mut_ptr()) };
        if rc >= 0 {
            // GPUI RenderImage expects BGRA with opaque alpha.
            for px in buf.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            let (final_buf, out_w, out_h) = match rotate_bgra_from(&buf, width, height, rot) {
                Some(rotated) => {
                    scratch = buf;
                    rotated
                }
                None => (buf, width, height),
            };
            picture.frames.publish(VideoFrame {
                width: out_w,
                height: out_h,
                bgra: final_buf,
            });
            // SAFETY: Matches a successful `mpv_render_context_render` call on this thread.
            unsafe { mpv_render_context_report_swap(ctx) };
        }
    }
}

#[cfg(test)]
#[path = "mpv_player_tests.rs"]
mod tests;
