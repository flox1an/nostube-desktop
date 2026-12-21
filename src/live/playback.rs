#![allow(dead_code)]

use std::fmt;

use crate::live::model::{LiveStream, LiveStreamStatus, safe_live_media_url};

/// Separates normal on-demand video playback from live stream playback so
/// callers skip file-proxy caching, watch history, resume, and auto-advance
/// while watching a live stream.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PlaybackMode {
    #[default]
    Video,
    Live {
        stream_address: String,
        status: LiveStreamStatus,
    },
}

/// Resolved playback parameters handed to the existing mpv player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LivePlaybackPlan {
    pub mode: PlaybackMode,
    pub direct_url: String,
    pub use_file_proxy: bool,
    pub save_watch_history: bool,
    pub enable_resume: bool,
    pub auto_advance: bool,
    pub show_progress_bar: bool,
    pub allow_reconnect: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LivePlaybackError {
    UnsafeUrl,
    StreamEndedNoRecording,
    StreamNotReady,
    Interrupted { reason: String },
}

impl fmt::Display for LivePlaybackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsafeUrl => write!(f, "unsafe or missing live media URL"),
            Self::StreamEndedNoRecording => write!(f, "stream ended without a recording URL"),
            Self::StreamNotReady => write!(f, "stream is not live yet"),
            Self::Interrupted { reason } => write!(f, "stream interrupted: {reason}"),
        }
    }
}

impl std::error::Error for LivePlaybackError {}

/// Builds a playback plan for a NIP-53 `LiveStream`.
///
/// Production callers MUST pass `test_override_url: None`. When `None`, the
/// stream URL (`streaming_url` for live/stale, `recording_url` for ended) is
/// always validated through [`safe_live_media_url`], rejecting `file://`,
/// `localhost`, loopback, private IPs, and IPv6 literals from foreign events.
///
/// `test_override_url` is a test-only hook allowing local HLS fixture manifests
/// to be exercised without relaxing foreign event validation.
pub fn build_live_playback_plan(
    stream: &LiveStream,
    test_override_url: Option<&str>,
) -> Result<LivePlaybackPlan, LivePlaybackError> {
    let (is_live, has_known_duration) = match stream.status {
        LiveStreamStatus::Planned => return Err(LivePlaybackError::StreamNotReady),
        LiveStreamStatus::Live | LiveStreamStatus::Stale => (true, false),
        LiveStreamStatus::Ended => {
            let known_duration =
                matches!((stream.starts_at, stream.ends_at), (Some(s), Some(e)) if e > s);
            (false, known_duration)
        }
    };

    let direct_url = if let Some(override_url) = test_override_url {
        let trimmed = override_url.trim();
        if trimmed.is_empty() {
            return Err(LivePlaybackError::UnsafeUrl);
        }
        trimmed.to_string()
    } else if stream.status == LiveStreamStatus::Ended {
        let recording = stream
            .recording_url
            .as_deref()
            .ok_or(LivePlaybackError::StreamEndedNoRecording)?;
        safe_live_media_url(recording).ok_or(LivePlaybackError::UnsafeUrl)?
    } else {
        let streaming = stream
            .streaming_url
            .as_deref()
            .ok_or(LivePlaybackError::UnsafeUrl)?;
        safe_live_media_url(streaming).ok_or(LivePlaybackError::UnsafeUrl)?
    };

    let mode = PlaybackMode::Live {
        stream_address: stream.address.clone(),
        status: stream.status,
    };

    Ok(LivePlaybackPlan {
        mode,
        direct_url,
        use_file_proxy: false,
        save_watch_history: false,
        enable_resume: false,
        auto_advance: false,
        show_progress_bar: !is_live && has_known_duration,
        allow_reconnect: is_live,
    })
}

/// Tracks active live playback mode, interruption reason, and reconnect count.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LivePlaybackState {
    pub mode: PlaybackMode,
    pub active_plan: Option<LivePlaybackPlan>,
    pub interrupted_reason: Option<String>,
    pub reconnect_attempts: u32,
}

impl LivePlaybackState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open_live(
        &mut self,
        stream: &LiveStream,
    ) -> Result<&LivePlaybackPlan, LivePlaybackError> {
        let plan = build_live_playback_plan(stream, None)?;
        self.mode = plan.mode.clone();
        self.active_plan = Some(plan);
        self.interrupted_reason = None;
        self.reconnect_attempts = 0;
        Ok(self.active_plan.as_ref().expect("active plan just set"))
    }

    pub fn mark_interrupted(&mut self, reason: impl Into<String>) {
        self.interrupted_reason = Some(reason.into());
    }

    pub fn reconnect(
        &mut self,
        stream: &LiveStream,
    ) -> Result<&LivePlaybackPlan, LivePlaybackError> {
        self.reconnect_attempts = self.reconnect_attempts.saturating_add(1);
        let plan = build_live_playback_plan(stream, None)?;
        self.mode = plan.mode.clone();
        self.active_plan = Some(plan);
        self.interrupted_reason = None;
        Ok(self.active_plan.as_ref().expect("active plan just set"))
    }

    pub fn return_to_video_mode(&mut self) {
        self.mode = PlaybackMode::Video;
        self.active_plan = None;
        self.interrupted_reason = None;
        self.reconnect_attempts = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_stream(status: LiveStreamStatus) -> LiveStream {
        LiveStream {
            address: "30311:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa:demo"
                .to_string(),
            event_id: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                .to_string(),
            publisher_pubkey: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                .to_string(),
            host_pubkey: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                .to_string(),
            identifier: "demo".to_string(),
            title: "Demo Live".to_string(),
            summary: String::new(),
            image_url: None,
            streaming_url: Some("https://cdn.example/live.m3u8".to_string()),
            recording_url: None,
            status,
            raw_status: match status {
                LiveStreamStatus::Planned => "planned",
                LiveStreamStatus::Live | LiveStreamStatus::Stale => "live",
                LiveStreamStatus::Ended => "ended",
            }
            .to_string(),
            starts_at: Some(1_800_000_000),
            ends_at: None,
            updated_at: 1_800_000_010,
            relays: vec!["wss://relay.example/".to_string()],
            tags: Vec::new(),
            content_warning: None,
            viewers: Some(12),
        }
    }

    #[test]
    fn live_plan_skips_proxy_history_resume_auto_advance_and_progress_bar() {
        let stream = sample_stream(LiveStreamStatus::Live);
        let plan = build_live_playback_plan(&stream, None).expect("build live plan");

        assert_eq!(
            plan.mode,
            PlaybackMode::Live {
                stream_address: stream.address,
                status: LiveStreamStatus::Live,
            }
        );
        assert_eq!(plan.direct_url, "https://cdn.example/live.m3u8");
        assert!(!plan.use_file_proxy);
        assert!(!plan.save_watch_history);
        assert!(!plan.enable_resume);
        assert!(!plan.auto_advance);
        assert!(!plan.show_progress_bar);
        assert!(plan.allow_reconnect);
    }

    #[test]
    fn foreign_event_with_local_or_private_url_is_strictly_rejected() {
        for bad_url in [
            "http://cdn.example/live.m3u8",
            "file:///tmp/manifest.m3u8",
            "https://127.0.0.1/live.m3u8",
            "https://localhost/live.m3u8",
            "https://10.0.0.5/live.m3u8",
            "https://192.168.1.10/live.m3u8",
            "https://[::1]/live.m3u8",
        ] {
            let mut stream = sample_stream(LiveStreamStatus::Live);
            stream.streaming_url = Some(bad_url.to_string());
            assert_eq!(
                build_live_playback_plan(&stream, None),
                Err(LivePlaybackError::UnsafeUrl),
                "expected reject for {bad_url}"
            );

            let mut ended = sample_stream(LiveStreamStatus::Ended);
            ended.recording_url = Some(bad_url.to_string());
            assert_eq!(
                build_live_playback_plan(&ended, None),
                Err(LivePlaybackError::UnsafeUrl),
                "expected ended recording reject for {bad_url}"
            );
        }

        let mut missing_url = sample_stream(LiveStreamStatus::Live);
        missing_url.streaming_url = None;
        assert_eq!(
            build_live_playback_plan(&missing_url, None),
            Err(LivePlaybackError::UnsafeUrl)
        );
    }

    #[test]
    fn ended_stream_plays_recording_only_when_present_and_safe() {
        let mut without_recording = sample_stream(LiveStreamStatus::Ended);
        without_recording.recording_url = None;
        assert_eq!(
            build_live_playback_plan(&without_recording, None),
            Err(LivePlaybackError::StreamEndedNoRecording)
        );

        let mut with_recording = sample_stream(LiveStreamStatus::Ended);
        with_recording.recording_url = Some("https://cdn.example/recording.mp4".to_string());
        with_recording.ends_at = None;
        let plan_unknown_duration =
            build_live_playback_plan(&with_recording, None).expect("play recording");
        assert_eq!(
            plan_unknown_duration.direct_url,
            "https://cdn.example/recording.mp4"
        );
        assert!(!plan_unknown_duration.show_progress_bar);
        assert!(!plan_unknown_duration.allow_reconnect);

        with_recording.ends_at = Some(1_800_003_600);
        let plan_known_duration =
            build_live_playback_plan(&with_recording, None).expect("play recording with duration");
        assert!(plan_known_duration.show_progress_bar);
        assert!(!plan_known_duration.use_file_proxy);
        assert!(!plan_known_duration.save_watch_history);
        assert!(!plan_known_duration.enable_resume);
        assert!(!plan_known_duration.auto_advance);
    }

    #[test]
    fn planned_stream_returns_stream_not_ready() {
        let stream = sample_stream(LiveStreamStatus::Planned);
        assert_eq!(
            build_live_playback_plan(&stream, None),
            Err(LivePlaybackError::StreamNotReady)
        );
    }

    #[test]
    fn interruption_and_reconnect_increment_attempt_and_restore_live_plan() {
        let stream = sample_stream(LiveStreamStatus::Live);
        let mut state = LivePlaybackState::new();
        assert_eq!(state.mode, PlaybackMode::Video);

        state.open_live(&stream).expect("open live");
        assert_eq!(state.reconnect_attempts, 0);
        assert_eq!(state.interrupted_reason, None);

        state.mark_interrupted("network reset");
        assert_eq!(state.interrupted_reason.as_deref(), Some("network reset"));

        let plan = state.reconnect(&stream).expect("reconnect live");
        assert_eq!(plan.direct_url, "https://cdn.example/live.m3u8");
        assert_eq!(state.reconnect_attempts, 1);
        assert_eq!(state.interrupted_reason, None);
        assert_eq!(
            state.mode,
            PlaybackMode::Live {
                stream_address: stream.address.clone(),
                status: LiveStreamStatus::Live,
            }
        );

        state.mark_interrupted("buffer stall");
        state.reconnect(&stream).expect("second reconnect");
        assert_eq!(state.reconnect_attempts, 2);
        assert_eq!(state.interrupted_reason, None);
    }

    #[test]
    fn return_to_video_mode_clears_live_state_cleanly() {
        let stream = sample_stream(LiveStreamStatus::Live);
        let mut state = LivePlaybackState::new();
        state.open_live(&stream).expect("open live");
        state.mark_interrupted("dropped");
        state.reconnect(&stream).expect("reconnect");

        state.return_to_video_mode();
        assert_eq!(state.mode, PlaybackMode::Video);
        assert_eq!(state.active_plan, None);
        assert_eq!(state.interrupted_reason, None);
        assert_eq!(state.reconnect_attempts, 0);
    }

    #[test]
    fn injected_test_hls_manifest_works_only_via_test_override_hook() {
        let mut stream = sample_stream(LiveStreamStatus::Live);
        stream.streaming_url = Some("file:///tmp/fixture/stream.m3u8".to_string());

        // Without override hook, local path is strictly rejected.
        assert_eq!(
            build_live_playback_plan(&stream, None),
            Err(LivePlaybackError::UnsafeUrl)
        );

        // With explicit test override hook, local HLS manifest fixture is allowed.
        let plan = build_live_playback_plan(&stream, Some("http://127.0.0.1:41234/live.m3u8"))
            .expect("test override works");
        assert_eq!(plan.direct_url, "http://127.0.0.1:41234/live.m3u8");
        assert!(!plan.use_file_proxy);
        assert!(!plan.save_watch_history);
        assert!(!plan.enable_resume);
        assert!(!plan.auto_advance);
        assert!(!plan.show_progress_bar);
        assert!(plan.allow_reconnect);

        // Empty override is rejected.
        assert_eq!(
            build_live_playback_plan(&stream, Some("   ")),
            Err(LivePlaybackError::UnsafeUrl)
        );
    }
}
