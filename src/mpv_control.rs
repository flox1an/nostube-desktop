use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::ffi::{
    MPV_END_FILE_REASON_EOF, MPV_END_FILE_REASON_ERROR, MPV_END_FILE_REASON_STOP,
    MPV_ERROR_OPTION_ERROR, MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_NONE,
    MPV_EVENT_PLAYBACK_RESTART, MPV_EVENT_SHUTDOWN, MPV_EVENT_START_FILE, MPV_EVENT_VIDEO_RECONFIG,
    MpvEvent, MpvEventEndFile, MpvHandle, error_string, get_double_property, get_flag_property,
    get_i64_property, get_string_property, mpv_wait_event, run_command, set_double_property,
    set_flag_property,
};
use super::source::Source;
use super::{
    Picture, PlaybackState, PlayerCommand, SendMpvHandle, lock_unpoisoned, normalize_rotation_deg,
    oriented_dimensions,
};
use crate::media_url::clean_http_url;

#[cfg(target_os = "windows")]
use crate::gpu_video::GpuVideo;

// ---------------------------------------------------------------------------
// Dedicated Control & Event Thread (ONLY thread calling normal mpv_* functions)
// ---------------------------------------------------------------------------

struct ControlContext {
    mpv: *mut MpvHandle,
    state: Arc<Mutex<PlaybackState>>,
    video_w: Arc<AtomicU32>,
    video_h: Arc<AtomicU32>,
    video_rotate: Arc<AtomicU32>,
    picture: Arc<Picture>,
    /// Number of the newest load for `Picture::load_started`.
    load: u64,
    /// Whether mpv has begun to play the current source, and its frames were let through.
    playback_started: bool,
    picture_shown: bool,
    #[cfg(target_os = "windows")]
    window_output: Option<super::window_output::WindowOutput>,
    fallback_urls: Vec<Source>,
    fallback_index: usize,
    pending_subtitles: Vec<String>,
    pending_start_secs: Option<f64>,
    pending_start_paused: bool,
    subtitles_loaded: bool,
    loaded_sub_sids: HashMap<usize, i64>,
    file_loaded: bool,
    switching_file: bool,
    /// mpv plays for a moment to show the next single picture. That still counts as paused.
    stepping_frame: bool,
    /// Wanted by the user, in seconds; positive plays the sound later.
    audio_offset: f64,
    /// Delay of the output that mpv does not know about, see `audio_latency`.
    output_latency: f64,
    /// Last value set by `sync_audio_delay`.
    audio_delay: f64,
    /// Last value reported by `log_decoder`.
    decoder: String,
}

pub(super) fn sanitize_start_secs(start_secs: f64) -> Option<f64> {
    if start_secs.is_finite() && start_secs > 0.0 {
        Some(start_secs)
    } else {
        None
    }
}

/// The pause state to show, and whether the single picture is still on its way.
fn pause_while_stepping(stepping: bool, paused: Option<bool>) -> (Option<bool>, bool) {
    if stepping {
        (Some(true), paused != Some(true))
    } else {
        (paused, false)
    }
}

/// mpv's `audio-delay`: negative values hold back the picture. mpv counts it in time of the
/// video, so at double speed the same real delay takes twice the value.
fn audio_delay(user_offset: f64, output_latency: f64, speed: f64) -> f64 {
    (user_offset - output_latency) * speed
}

const LOUDNESS_NORM_FILTER: &str = "lavfi=[dynaudnorm=f=150:g=15]";

pub(super) fn loudness_filter(enabled: bool) -> &'static str {
    if enabled { LOUDNESS_NORM_FILTER } else { "" }
}

impl ControlContext {
    fn refresh_tracks(&mut self) {
        if let Some(json) = get_string_property(self.mpv, c"track-list") {
            let (audio_tracks, video_tracks) = super::parse_track_list(&json);
            let mut st = lock_unpoisoned(&self.state);
            st.audio_tracks = audio_tracks;
            st.video_tracks = video_tracks;
        }
    }

    fn refresh_output_latency(&mut self) {
        let latency = crate::audio_latency::unreported_secs();
        if latency != self.output_latency {
            eprintln!("[mpv] extra delay of the audio output: {latency:.2} s");
            self.output_latency = latency;
            self.sync_audio_delay();
        }
    }

    fn sync_audio_delay(&mut self) {
        let speed = lock_unpoisoned(&self.state).speed;
        let delay = audio_delay(self.audio_offset, self.output_latency, speed);
        if delay != self.audio_delay && set_double_property(self.mpv, c"audio-delay", delay) >= 0 {
            self.audio_delay = delay;
        }
    }

    fn load_current_fallback(&mut self, status_prefix: Option<&str>) {
        let Some(source) = self.fallback_urls.get(self.fallback_index).cloned() else {
            return;
        };

        self.file_loaded = false;
        self.stepping_frame = false;
        self.close_picture();
        self.subtitles_loaded = false;
        self.loaded_sub_sids.clear();
        let start_position = self.pending_start_secs.unwrap_or(0.0);

        eprintln!(
            "[mpv] loading ({}/{}): {}",
            self.fallback_index + 1,
            self.fallback_urls.len(),
            source.url
        );

        let rc = if source.apply(self.mpv) {
            run_command(self.mpv, &["loadfile", &source.url, "replace"])
        } else {
            MPV_ERROR_OPTION_ERROR
        };
        self.switching_file = rc >= 0;
        if rc >= 0 {
            let _ = set_flag_property(self.mpv, c"pause", self.pending_start_paused);
        }

        let mut st = lock_unpoisoned(&self.state);
        st.position = start_position;
        st.duration = 0.0;
        st.paused = self.pending_start_paused;
        st.eof = false;
        st.current_url = Some(source.url);
        if rc < 0 {
            st.buffering = false;
            st.status_text = format!("Load error: {}", error_string(rc));
        } else {
            st.buffering = true;
            st.status_text = match status_prefix {
                Some(prefix) => prefix.to_string(),
                None => "Loading...".to_string(),
            };
        }
    }

    fn handle_command(&mut self, cmd: PlayerCommand) -> bool {
        match cmd {
            PlayerCommand::LoadUrls {
                urls,
                subtitles,
                start_secs,
                start_paused,
                load,
            } => {
                self.load = load;
                let urls: Vec<Source> = urls.iter().filter_map(|u| Source::new(u)).collect();
                let own_file = !urls.is_empty() && urls.iter().all(Source::is_own_file);
                let subtitles = subtitle_sources(&subtitles, own_file);

                if urls.is_empty() {
                    self.fallback_urls.clear();
                    self.fallback_index = 0;
                    self.pending_subtitles.clear();
                    self.pending_start_secs = None;
                    self.pending_start_paused = false;
                    self.subtitles_loaded = false;
                    self.loaded_sub_sids.clear();
                    self.file_loaded = false;
                    self.close_picture();
                    self.switching_file = false;
                    let _ = run_command(self.mpv, &["stop"]);
                    self.video_w.store(0, Ordering::Relaxed);
                    self.video_h.store(0, Ordering::Relaxed);
                    self.video_rotate.store(0, Ordering::Relaxed);
                    let mut st = lock_unpoisoned(&self.state);
                    st.position = 0.0;
                    st.duration = 0.0;
                    st.paused = false;
                    st.buffering = false;
                    st.eof = false;
                    st.current_url = None;
                    st.video_width = 0;
                    st.video_height = 0;
                    st.has_subtitles = false;
                    st.selected_sub_index = None;
                    st.audio_tracks.clear();
                    st.video_tracks.clear();
                    st.status_text = "Load error: no playable URL".to_string();
                    return true;
                }

                self.fallback_urls = urls;
                self.fallback_index = 0;
                self.pending_subtitles = subtitles;
                self.pending_start_secs = sanitize_start_secs(start_secs);
                self.pending_start_paused = start_paused;
                self.loaded_sub_sids.clear();
                self.video_w.store(0, Ordering::Relaxed);
                self.video_h.store(0, Ordering::Relaxed);
                {
                    let mut st = lock_unpoisoned(&self.state);
                    st.video_width = 0;
                    st.video_height = 0;
                    st.has_subtitles = !self.pending_subtitles.is_empty();
                    st.selected_sub_index = if self.pending_subtitles.is_empty() {
                        None
                    } else {
                        Some(0)
                    };
                    st.audio_tracks.clear();
                    st.video_tracks.clear();
                }
                self.load_current_fallback(None);
            }
            PlayerCommand::Stop => {
                self.fallback_urls.clear();
                self.fallback_index = 0;
                self.pending_subtitles.clear();
                self.pending_start_secs = None;
                self.pending_start_paused = false;
                self.stepping_frame = false;
                self.subtitles_loaded = false;
                self.loaded_sub_sids.clear();
                self.file_loaded = false;
                self.close_picture();
                self.switching_file = false;
                let _ = run_command(self.mpv, &["stop"]);
                self.video_w.store(0, Ordering::Relaxed);
                self.video_h.store(0, Ordering::Relaxed);
                let mut st = lock_unpoisoned(&self.state);
                st.position = 0.0;
                st.duration = 0.0;
                st.paused = false;
                st.buffering = false;
                st.eof = false;
                st.current_url = None;
                st.video_width = 0;
                st.video_height = 0;
                st.has_subtitles = false;
                st.selected_sub_index = None;
                st.audio_tracks.clear();
                st.video_tracks.clear();
                st.status_text = "Stopped".to_string();
            }
            PlayerCommand::TogglePause => {
                if std::mem::take(&mut self.stepping_frame) {
                    let _ = set_flag_property(self.mpv, c"pause", false);
                } else {
                    let _ = run_command(self.mpv, &["cycle", "pause"]);
                }
                self.poll_properties();
            }
            PlayerCommand::SetPause(paused) => {
                self.stepping_frame = false;
                let _ = set_flag_property(self.mpv, c"pause", paused);
                self.poll_properties();
            }
            PlayerCommand::SeekAbsolute(secs) => {
                let target = format!("{:.3}", secs.max(0.0));
                let rc = run_command(self.mpv, &["seek", &target, "absolute"]);
                if crate::video_proxy::debug_seek_enabled() {
                    let seekable = get_flag_property(self.mpv, c"seekable");
                    let partial = get_flag_property(self.mpv, c"partially-seekable");
                    let pos = get_double_property(self.mpv, c"time-pos");
                    let dur = get_double_property(self.mpv, c"duration");
                    let cache_dur = get_double_property(self.mpv, c"demuxer-cache-duration");
                    eprintln!(
                        "[mpv:debug] SeekAbsolute({target}) rc={rc} seekable={seekable:?} partial={partial:?} pos={pos:?} dur={dur:?} cache_dur={cache_dur:?}"
                    );
                }
                self.poll_properties();
            }
            PlayerCommand::SeekRelative(delta_secs) => {
                let target = format!("{delta_secs:.3}");
                let rc = run_command(self.mpv, &["seek", &target, "relative"]);
                if crate::video_proxy::debug_seek_enabled() {
                    let pos = get_double_property(self.mpv, c"time-pos");
                    eprintln!("[mpv:debug] SeekRelative({target}) rc={rc} pos={pos:?}");
                }
                self.poll_properties();
            }
            PlayerCommand::SeekLiveEdge => {
                self.stepping_frame = false;
                let _ = run_command(self.mpv, &["seek", "100", "absolute-percent"]);
                let _ = set_flag_property(self.mpv, c"pause", false);
                self.poll_properties();
            }
            PlayerCommand::StepFrame { forward } => {
                let step = if forward {
                    "frame-step"
                } else {
                    "frame-back-step"
                };
                self.stepping_frame = forward;
                let _ = run_command(self.mpv, &[step]);
                self.poll_properties();
            }
            PlayerCommand::SetVolume(vol) => {
                let clamped = vol.clamp(0.0, 100.0);
                let _ = set_double_property(self.mpv, c"volume", clamped);
                lock_unpoisoned(&self.state).volume = clamped;
            }
            PlayerCommand::SetSpeed(speed) => {
                let clamped = speed.clamp(0.25, 4.0);
                let _ = set_double_property(self.mpv, c"speed", clamped);
                lock_unpoisoned(&self.state).speed = clamped;
                self.sync_audio_delay();
            }
            PlayerCommand::SetAudioOffset(secs) => {
                self.audio_offset = secs;
                self.sync_audio_delay();
            }
            PlayerCommand::SetLoudnessNormalization(enabled) => {
                let _ = run_command(self.mpv, &["set", "af", loudness_filter(enabled)]);
            }
            PlayerCommand::ToggleMute => {
                let _ = run_command(self.mpv, &["cycle", "mute"]);
                self.poll_properties();
            }
            PlayerCommand::ToggleSubtitles => {
                let _ = run_command(self.mpv, &["cycle", "sub-visibility"]);
                self.poll_properties();
            }
            PlayerCommand::SelectSubtitle(index) => {
                match index {
                    None => {
                        let _ = set_flag_property(self.mpv, c"sub-visibility", false);
                        // The track stays selected, so that it can be shown again.
                        lock_unpoisoned(&self.state).sub_visible = false;
                    }
                    Some(idx) => {
                        if let Some(sub_url) = self.pending_subtitles.get(idx).cloned() {
                            if let Some(&sid) = self.loaded_sub_sids.get(&idx) {
                                let _ = run_command(self.mpv, &["set", "sid", &sid.to_string()]);
                            } else {
                                let _ = run_command(self.mpv, &["sub-add", &sub_url, "select"]);
                                if let Some(sid) = get_i64_property(self.mpv, c"sid")
                                    && sid > 0
                                {
                                    self.loaded_sub_sids.insert(idx, sid);
                                }
                            }
                            let _ = set_flag_property(self.mpv, c"sub-visibility", true);
                            let mut st = lock_unpoisoned(&self.state);
                            st.sub_visible = true;
                            st.selected_sub_index = Some(idx);
                        }
                    }
                }
                self.poll_properties();
            }
            PlayerCommand::SelectAudioTrack(id) => {
                let _ = run_command(self.mpv, &["set", "aid", &id.to_string()]);
                self.refresh_tracks();
            }
            PlayerCommand::SelectVideoTrack(id) => {
                let _ = run_command(self.mpv, &["set", "vid", &id.to_string()]);
                self.refresh_tracks();
                self.refresh_video_dimensions();
            }
            PlayerCommand::SelectUrl { url, start_secs } => {
                if let Some(source) = Source::new(&url) {
                    self.fallback_urls = vec![source];
                    self.fallback_index = 0;
                    self.pending_start_secs = start_secs.and_then(sanitize_start_secs);
                    self.subtitles_loaded = false;
                    self.loaded_sub_sids.clear();
                    {
                        let mut st = lock_unpoisoned(&self.state);
                        st.audio_tracks.clear();
                        st.video_tracks.clear();
                    }
                    self.load_current_fallback(None);
                }
            }
            PlayerCommand::Shutdown => {
                return false;
            }
        }
        true
    }

    fn handle_event(&mut self, ev: &MpvEvent) -> bool {
        match ev.event_id {
            MPV_EVENT_SHUTDOWN => {
                return false;
            }
            MPV_EVENT_START_FILE => {
                self.file_loaded = false;
                self.switching_file = false;
                let mut st = lock_unpoisoned(&self.state);
                st.buffering = true;
                st.eof = false;
                if self.fallback_index > 0 && !self.fallback_urls.is_empty() {
                    st.status_text = format!(
                        "Loading fallback {}/{}...",
                        self.fallback_index + 1,
                        self.fallback_urls.len()
                    );
                } else {
                    st.status_text = "Loading...".to_string();
                }
            }
            MPV_EVENT_FILE_LOADED => {
                if self.switching_file {
                    // Still the source that is being replaced.
                    return true;
                }
                self.file_loaded = true;
                let current_url = lock_unpoisoned(&self.state).current_url.clone();
                eprintln!("[mpv] loaded: {:?}", current_url);
                if !self.subtitles_loaded && !self.pending_subtitles.is_empty() {
                    let sub_url = self.pending_subtitles[0].clone();
                    let _ = run_command(self.mpv, &["sub-add", &sub_url, "select"]);
                    if let Some(sid) = get_i64_property(self.mpv, c"sid")
                        && sid > 0
                    {
                        self.loaded_sub_sids.insert(0, sid);
                    }
                    self.subtitles_loaded = true;
                    lock_unpoisoned(&self.state).selected_sub_index = Some(0);
                }
                if let Some(secs) = self.pending_start_secs.take() {
                    let target = format!("{secs:.3}");
                    let _ = run_command(self.mpv, &["seek", &target, "absolute"]);
                    lock_unpoisoned(&self.state).position = secs;
                }
                self.refresh_tracks();
                self.poll_properties();
            }
            MPV_EVENT_VIDEO_RECONFIG => {
                self.refresh_video_dimensions();
                self.refresh_tracks();
                self.log_decoder();
            }
            MPV_EVENT_END_FILE => {
                // While switching, this is the end of the replaced source. It must not affect
                // the new one, nor its pending resume position.
                if ev.data.is_null() || self.switching_file {
                    return true;
                }
                // SAFETY: For MPV_EVENT_END_FILE, `ev.data` points to `mpv_event_end_file`.
                let end = unsafe { &*(ev.data as *const MpvEventEndFile) };
                match end.reason {
                    MPV_END_FILE_REASON_ERROR => {
                        let was_loaded = std::mem::take(&mut self.file_loaded);
                        self.close_picture();
                        eprintln!(
                            "[mpv] playback error ({}): {:?}",
                            error_string(end.error),
                            self.fallback_urls.get(self.fallback_index).map(|s| &s.url)
                        );
                        if self.fallback_index + 1 < self.fallback_urls.len() {
                            self.fallback_index += 1;
                            // The other source goes on where this one failed.
                            if was_loaded && self.pending_start_secs.is_none() {
                                let position = lock_unpoisoned(&self.state).position;
                                self.pending_start_secs = sanitize_start_secs(position);
                            }
                            let status = format!(
                                "Trying fallback {}/{}...",
                                self.fallback_index + 1,
                                self.fallback_urls.len()
                            );
                            self.load_current_fallback(Some(&status));
                        } else {
                            self.pending_start_secs = None;
                            let msg = error_string(end.error);
                            let mut st = lock_unpoisoned(&self.state);
                            st.buffering = false;
                            st.status_text = format!("Playback error: {msg}");
                        }
                    }
                    MPV_END_FILE_REASON_EOF => {
                        self.pending_start_secs = None;
                        let mut st = lock_unpoisoned(&self.state);
                        st.eof = true;
                        st.buffering = false;
                        st.status_text = "Ended".to_string();
                    }
                    MPV_END_FILE_REASON_STOP => {
                        self.pending_start_secs = None;
                        self.file_loaded = false;
                        let mut st = lock_unpoisoned(&self.state);
                        if st.current_url.is_none() {
                            st.buffering = false;
                            st.status_text = "Stopped".to_string();
                        }
                    }
                    _ => {
                        self.pending_start_secs = None;
                    }
                }
            }
            // Playback has started or resumed after a seek, and mpv has shown the first frame.
            MPV_EVENT_PLAYBACK_RESTART if self.file_loaded => {
                self.playback_started = true;
                self.show_picture_once_ready();
            }
            _ => {}
        }
        true
    }

    fn close_picture(&mut self) {
        self.playback_started = false;
        self.picture_shown = false;
        self.picture.close();
    }

    /// Lets the frames of the current source through as soon as mpv shows one of them.
    fn show_picture_once_ready(&mut self) {
        if self.picture_shown || !self.playback_started {
            return;
        }
        // Not (yet) in audio files.
        if get_i64_property(self.mpv, c"video-params/w").unwrap_or(0) <= 0 {
            return;
        }
        self.picture_shown = true;
        self.picture.load_started(self.load);
        #[cfg(target_os = "windows")]
        if let Some(output) = &mut self.window_output {
            output.first_frame_shown(self.mpv);
        }
        // The first frame came too early for the render thread; it may be the only one. An
        // output of mpv's own needs nothing.
        if get_string_property(self.mpv, c"current-vo").as_deref() == Some("libmpv") {
            self.picture.request_redraw();
        }
    }

    /// Reports which decoder mpv picked, whenever that changes.
    fn log_decoder(&mut self) {
        let Some(decoder) = get_string_property(self.mpv, c"hwdec-current") else {
            return;
        };
        if !decoder.is_empty() && decoder != self.decoder {
            eprintln!("[mpv] hardware decoding: {decoder}");
            self.decoder = decoder;
        }
    }

    #[cfg(target_os = "windows")]
    fn sync_window_output(&mut self) {
        if let Some(output) = &mut self.window_output {
            output.sync(self.mpv);
        }
    }

    fn refresh_video_dimensions(&mut self) {
        let w = get_i64_property(self.mpv, c"video-params/w")
            .unwrap_or(0)
            .max(0) as u32;
        let h = get_i64_property(self.mpv, c"video-params/h")
            .unwrap_or(0)
            .max(0) as u32;
        let rot =
            normalize_rotation_deg(get_i64_property(self.mpv, c"video-params/rotate").unwrap_or(0));
        self.video_rotate.store(rot, Ordering::Relaxed);
        if w > 0 && h > 0 {
            self.video_w.store(w, Ordering::Relaxed);
            self.video_h.store(h, Ordering::Relaxed);
            let (disp_w, disp_h) = oriented_dimensions(w, h, rot);
            let mut st = lock_unpoisoned(&self.state);
            st.video_width = disp_w;
            st.video_height = disp_h;
        }
    }

    fn poll_properties(&mut self) {
        let time_pos = get_double_property(self.mpv, c"time-pos");
        let duration = get_double_property(self.mpv, c"duration");
        let (paused, stepping) =
            pause_while_stepping(self.stepping_frame, get_flag_property(self.mpv, c"pause"));
        self.stepping_frame = stepping;
        let paused_for_cache = get_flag_property(self.mpv, c"paused-for-cache");
        let eof_reached = get_flag_property(self.mpv, c"eof-reached");
        let volume = get_double_property(self.mpv, c"volume");
        let speed = get_double_property(self.mpv, c"speed");
        let muted = get_flag_property(self.mpv, c"mute");
        let sub_visible = get_flag_property(self.mpv, c"sub-visibility");
        let vid_w = get_i64_property(self.mpv, c"video-params/w")
            .unwrap_or(0)
            .max(0) as u32;
        let vid_h = get_i64_property(self.mpv, c"video-params/h")
            .unwrap_or(0)
            .max(0) as u32;
        let vid_rot =
            normalize_rotation_deg(get_i64_property(self.mpv, c"video-params/rotate").unwrap_or(0));
        self.video_rotate.store(vid_rot, Ordering::Relaxed);

        if vid_w > 0 && vid_h > 0 {
            self.video_w.store(vid_w, Ordering::Relaxed);
            self.video_h.store(vid_h, Ordering::Relaxed);
        }

        self.show_picture_once_ready();

        let mut st = lock_unpoisoned(&self.state);
        if vid_w > 0 && vid_h > 0 {
            let (disp_w, disp_h) = oriented_dimensions(vid_w, vid_h, vid_rot);
            st.video_width = disp_w;
            st.video_height = disp_h;
        }
        if let Some(v) = volume {
            st.volume = v;
        }
        if let Some(s) = speed {
            st.speed = s;
        }
        if let Some(m) = muted {
            st.muted = m;
        }
        if let Some(sv) = sub_visible {
            st.sub_visible = sv;
        }
        st.has_subtitles = !self.pending_subtitles.is_empty();
        if st.current_url.is_none() {
            return;
        }
        // Before that, mpv still reports the values of the previous source.
        if self.file_loaded {
            if let Some(pos) = time_pos {
                st.position = pos.max(0.0);
            }
            if let Some(dur) = duration {
                st.duration = dur.max(0.0);
            }
            if let Some(eof) = eof_reached {
                st.eof = eof;
            }
        }
        if let Some(p) = paused {
            st.paused = p;
        }
        if let Some(buf) = paused_for_cache {
            st.buffering = buf;
        }

        if st.eof {
            st.status_text = "Ended".to_string();
        } else if st.buffering && self.file_loaded {
            st.status_text = "Buffering...".to_string();
        } else if self.file_loaded {
            st.status_text = if st.paused {
                "Paused".to_string()
            } else {
                "Playing".to_string()
            };
        }
    }
}

pub(super) fn control_loop(
    mpv_send: SendMpvHandle,
    cmd_rx: mpsc::Receiver<PlayerCommand>,
    shutdown: Arc<AtomicBool>,
    state: Arc<Mutex<PlaybackState>>,
    video_w: Arc<AtomicU32>,
    video_h: Arc<AtomicU32>,
    video_rotate: Arc<AtomicU32>,
    picture: Arc<Picture>,
    #[cfg(target_os = "windows")] gpu: Option<Arc<GpuVideo>>,
) {
    let mut ctx = ControlContext {
        mpv: mpv_send.0,
        state,
        video_w,
        video_h,
        video_rotate,
        #[cfg(target_os = "windows")]
        window_output: gpu.map(super::window_output::WindowOutput::new),
        picture,
        load: 0,
        playback_started: false,
        picture_shown: false,
        fallback_urls: Vec::new(),
        fallback_index: 0,
        pending_subtitles: Vec::new(),
        pending_start_secs: None,
        pending_start_paused: false,
        subtitles_loaded: false,
        loaded_sub_sids: HashMap::new(),
        file_loaded: false,
        switching_file: false,
        stepping_frame: false,
        audio_offset: 0.0,
        output_latency: 0.0,
        audio_delay: 0.0,
        decoder: String::new(),
    };

    let poll_interval = Duration::from_millis(100);
    let mut last_poll = crate::past_instant(poll_interval);

    // The user may switch to an AirPlay speaker at any time.
    let latency_interval = Duration::from_secs(1);
    ctx.refresh_output_latency();
    let mut last_latency_check = Instant::now();

    while !shutdown.load(Ordering::Acquire) {
        // 1. Drain pending player commands.
        loop {
            match cmd_rx.try_recv() {
                Ok(cmd) => {
                    // The output window has to be known before the first file loads.
                    #[cfg(target_os = "windows")]
                    ctx.sync_window_output();
                    if !ctx.handle_command(cmd) {
                        return;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }

        #[cfg(target_os = "windows")]
        ctx.sync_window_output();

        // 2. Wait up to 50ms for the next mpv event, then drain any additional queued events.
        // SAFETY: Only the control thread calls `mpv_wait_event` on `ctx.mpv`.
        let mut timeout = 0.05;
        loop {
            let ev_ptr = unsafe { mpv_wait_event(ctx.mpv, timeout) };
            timeout = 0.0;
            if ev_ptr.is_null() {
                break;
            }
            // SAFETY: Returned pointer is valid until the next `mpv_wait_event` call.
            let ev = unsafe { &*ev_ptr };
            if ev.event_id == MPV_EVENT_NONE {
                break;
            }
            if !ctx.handle_event(ev) {
                return;
            }
        }

        // 3. Periodically refresh playback properties (~10x/sec).
        if last_poll.elapsed() >= poll_interval {
            ctx.poll_properties();
            last_poll = Instant::now();
        }
        if last_latency_check.elapsed() >= latency_interval {
            ctx.refresh_output_latency();
            last_latency_check = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_sound_holds_back_the_picture() {
        assert_eq!(audio_delay(0.0, 0.0, 2.0), 0.0);
        assert_eq!(audio_delay(0.0, 2.0, 1.0), -2.0);
        assert_eq!(audio_delay(0.0, 2.0, 2.0), -4.0);
        assert_eq!(audio_delay(0.25, 2.0, 1.0), -1.75);
        assert_eq!(audio_delay(0.25, 0.0, 0.5), 0.125);
    }

    #[test]
    fn a_single_picture_does_not_look_like_playing() {
        assert_eq!(pause_while_stepping(true, Some(false)), (Some(true), true));
        assert_eq!(pause_while_stepping(true, Some(true)), (Some(true), false));
        assert_eq!(pause_while_stepping(true, None), (Some(true), true));
        assert_eq!(
            pause_while_stepping(false, Some(false)),
            (Some(false), false)
        );
    }
}

/// Subtitles in events are web addresses. Only a file the user opened brings local ones.
fn subtitle_sources(subtitles: &[String], own_file: bool) -> Vec<String> {
    subtitles
        .iter()
        .filter_map(|raw| {
            clean_http_url(raw).or_else(|| {
                (own_file && std::path::Path::new(raw).is_absolute()).then(|| raw.clone())
            })
        })
        .collect()
}

#[cfg(test)]
mod subtitle_tests {
    use super::*;

    #[test]
    fn loudness_filter_toggles_dynaudnorm() {
        assert_eq!(loudness_filter(false), "");
        assert!(loudness_filter(true).contains("dynaudnorm"));
    }

    #[test]
    fn local_subtitles_need_a_local_video() {
        let subs = [
            "/tmp/a.srt".to_owned(),
            "https://x.example/a.vtt".to_owned(),
        ];
        assert_eq!(subtitle_sources(&subs, true), subs);
        assert_eq!(subtitle_sources(&subs, false), subs[1..]);
    }
}
