//! Persistent playback & navigation session (`session.json`).
//!
//! Saves the active view, currently loaded audio track / video, playback position, audio queue,
//! and mini-player window state in the background so restarting the app picks up right where
//! the user left off (paused at the exact second).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::audio_view::AudioBrowseTab;
use crate::audio::AudioTrack;
use crate::audio::catalog_db::AudioSourceFilter;
use crate::audio::queue::Repeat;
use crate::window_fit::{self, WindowRect};
use crate::*;

const MAX_SAVED_QUEUE: usize = 250;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum SavedMedia {
    Audio {
        track: AudioTrack,
        #[serde(default)]
        queue: Vec<AudioTrack>,
        #[serde(default)]
        shuffle: bool,
        #[serde(default)]
        repeat: Repeat,
        #[serde(default)]
        position_secs: f64,
    },
    Video {
        video: VideoItem,
        #[serde(default)]
        position_secs: f64,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SavedSession {
    pub main_view_mode: Option<MainViewMode>,
    pub audio_browse_tab: AudioBrowseTab,
    pub audio_source_filter: AudioSourceFilter,
    pub active_artist: Option<(String, String)>,
    pub active_album_key: Option<String>,
    pub active_author_pubkey: Option<String>,
    pub media: Option<SavedMedia>,
    pub window_mini: bool,
    pub normal_frame: Option<WindowRect>,
    pub mini_frame: Option<WindowRect>,
    pub mini_return_mode: Option<MainViewMode>,
}

fn session_path() -> PathBuf {
    AppSettings::config_path().with_file_name("session.json")
}

/// Keeps a bounded window of `queue` centered around `current_id` so `session.json` stays tiny.
pub(crate) fn trim_queue_for_save(queue: &[AudioTrack], current_id: &str) -> Vec<AudioTrack> {
    if queue.len() <= MAX_SAVED_QUEUE {
        return queue.to_vec();
    }
    let pos = queue.iter().position(|t| t.id == current_id).unwrap_or(0);
    let half = MAX_SAVED_QUEUE / 2;
    let start = pos
        .saturating_sub(half)
        .min(queue.len().saturating_sub(MAX_SAVED_QUEUE));
    let end = (start + MAX_SAVED_QUEUE).min(queue.len());
    queue[start..end].to_vec()
}

/// Sanitizes a saved playback position into `[0.0, duration - 2s]`, resetting finished media.
pub(crate) fn clamp_resume_position(pos: f64, duration: f64, eof: bool) -> f64 {
    if eof || !pos.is_finite() || pos <= 0.0 {
        return 0.0;
    }
    if duration.is_finite() && duration > 4.0 && pos >= duration - 2.0 {
        return 0.0;
    }
    (pos * 10.0).round() / 10.0
}

fn is_local_video(video: &VideoItem) -> bool {
    video.pubkey == crate::audio::local::LOCAL_PUBKEY || video.id.starts_with("file:")
}

fn is_live_video(video: &VideoItem) -> bool {
    video.kind == 30311
}

fn media_is_available(media: &SavedMedia) -> bool {
    match media {
        SavedMedia::Audio { track, .. } => {
            if track.is_local() {
                track
                    .audio_urls
                    .first()
                    .is_some_and(|p| Path::new(p).is_file())
            } else {
                !track.audio_urls.is_empty()
            }
        }
        SavedMedia::Video { video, .. } => {
            if is_local_video(video) {
                video
                    .video_urls
                    .first()
                    .is_some_and(|p| Path::new(p).is_file())
            } else {
                !video.video_urls.is_empty() && !is_live_video(video)
            }
        }
    }
}

pub(crate) fn load_saved_session() -> Option<SavedSession> {
    let bytes = std::fs::read(session_path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

impl NosTubeApp {
    pub(crate) fn capture_window_frame(&mut self, window: &Window) {
        if let Some(native) = window_fit::native(window)
            && let Some((rect, _)) = native.frame_and_visible()
        {
            if self.mini_window_active {
                self.mini_window_frame = Some(rect);
            } else {
                self.normal_window_frame = Some(rect);
            }
        }
    }

    pub(crate) fn build_saved_session(&self, window: Option<&Window>) -> SavedSession {
        let state = self.player.state();
        let pos = if state.position.is_finite() && state.position > 0.0 {
            state.position
        } else {
            self.playback.position
        };
        let dur = if state.duration > 0.0 {
            state.duration
        } else {
            self.playback.duration
        };
        let eof = state.eof || self.playback.eof;
        let clean_pos = clamp_resume_position(pos, dur, eof);

        let media = if let Some(track) = &self.audio.selected {
            let queue = trim_queue_for_save(&self.audio.queue, &track.id);
            let track_dur = if dur > 0.0 {
                dur
            } else {
                track.duration_secs as f64
            };
            Some(SavedMedia::Audio {
                track: track.clone(),
                queue,
                shuffle: self.audio.shuffle,
                repeat: self.audio.repeat,
                position_secs: clamp_resume_position(pos, track_dur, eof),
            })
        } else if let Some(video) = &self.selected_video {
            (!is_live_video(video)).then(|| SavedMedia::Video {
                video: video.clone(),
                position_secs: clean_pos,
            })
        } else {
            None
        };

        let mut normal_frame = self.normal_window_frame;
        let mut mini_frame = self.mini_window_frame;
        if let Some(window) = window
            && let Some(native) = window_fit::native(window)
            && let Some((rect, _)) = native.frame_and_visible()
        {
            if self.mini_window_active {
                mini_frame = Some(rect);
            } else {
                normal_frame = Some(rect);
            }
        }

        SavedSession {
            main_view_mode: Some(self.main_view_mode),
            audio_browse_tab: self.audio.browse_tab,
            audio_source_filter: self.audio.source_filter,
            active_artist: self
                .audio
                .active_artist_key
                .as_ref()
                .map(|k| (k.clone(), self.audio.active_artist_uploader.clone())),
            active_album_key: self.audio.active_album_key.clone(),
            active_author_pubkey: self.active_author_pubkey.clone(),
            media,
            window_mini: self.mini_window_active,
            normal_frame,
            mini_frame,
            mini_return_mode: self.mini_return_mode,
        }
    }

    /// Serializes and queues the current session snapshot for background writing if changed.
    pub(crate) fn save_session_now(&mut self, window: Option<&Window>) {
        if !self.settings.resume_last_session {
            return;
        }
        let snapshot = self.build_saved_session(window);
        if let Ok(json) = serde_json::to_vec(&snapshot) {
            if self.last_session_json.as_deref() == Some(json.as_slice()) {
                return;
            }
            self.last_session_json = Some(json.clone());
            self.last_session_save = Instant::now();
            crate::persist::write_in_background(session_path(), json);
        }
    }

    /// Restores the saved view, audio/video playback position (paused), and window frame.
    pub(crate) fn restore_saved_session(
        &mut self,
        has_initial_files: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if has_initial_files || !self.settings.resume_last_session || self.onboarding.is_some() {
            return;
        }
        let Some(saved) = load_saved_session() else {
            return;
        };

        self.audio.browse_tab = saved.audio_browse_tab;
        self.audio.source_filter = saved.audio_source_filter;
        self.normal_window_frame = saved.normal_frame;
        self.mini_window_frame = saved.mini_frame;
        self.mini_window_active = saved.window_mini;
        self.mini_return_mode = saved.mini_return_mode;

        let mut media_restored = false;
        let mut restored_is_audio = false;
        let mut restored_is_short = false;
        if let Some(media) = saved.media.filter(media_is_available) {
            match media {
                SavedMedia::Audio {
                    track,
                    queue,
                    shuffle,
                    repeat,
                    position_secs,
                } => {
                    self.ensure_audio_db_loaded();
                    self.audio.shuffle = shuffle;
                    self.audio.repeat = repeat;
                    let queue = if queue.is_empty() {
                        vec![track.clone()]
                    } else {
                        queue
                    };
                    self.start_audio_track(track, queue, position_secs, true, cx);
                    media_restored = true;
                    restored_is_audio = true;
                }
                SavedMedia::Video {
                    video,
                    position_secs,
                } => {
                    restored_is_short = crate::is_short_video(&video);
                    self.start_video_with_options(
                        video,
                        ActiveQueue::GlobalFeed,
                        Some(position_secs),
                        true,
                        cx,
                    );
                    media_restored = true;
                }
            }
        }

        if let Some(mode) = saved.main_view_mode {
            let target = match mode {
                MainViewMode::AudioPlayer if !restored_is_audio => MainViewMode::AudioGrid,
                MainViewMode::Player if !media_restored || restored_is_audio => {
                    MainViewMode::BrowseGrid
                }
                MainViewMode::Shorts if !media_restored || !restored_is_short => {
                    MainViewMode::ShortsGrid
                }
                MainViewMode::AudioArtist => {
                    self.ensure_audio_db_loaded();
                    if let Some((key, uploader)) = saved.active_artist {
                        self.audio.active_artist_key = Some(key);
                        self.audio.active_artist_uploader = uploader;
                        MainViewMode::AudioArtist
                    } else {
                        MainViewMode::AudioGrid
                    }
                }
                MainViewMode::AudioAlbum => {
                    self.ensure_audio_db_loaded();
                    if let Some(album_key) = saved.active_album_key {
                        self.audio.active_album_key = Some(album_key);
                        MainViewMode::AudioAlbum
                    } else {
                        MainViewMode::AudioGrid
                    }
                }
                MainViewMode::AuthorFull(tab) => {
                    if let Some(pk) = saved.active_author_pubkey {
                        self.open_author(pk, vec![], cx);
                        MainViewMode::AuthorFull(tab)
                    } else {
                        MainViewMode::BrowseGrid
                    }
                }
                other => other,
            };
            self.main_view_mode = target;
            if matches!(
                target,
                MainViewMode::AudioGrid
                    | MainViewMode::AudioArtist
                    | MainViewMode::AudioAlbum
                    | MainViewMode::AudioPlayer
            ) {
                self.ensure_audio_db_loaded();
                if !self.settings.music_folders.is_empty()
                    && !self.audio.local_scan_started
                    && !self.audio.catalog.has_local_tracks()
                {
                    self.scan_local_music_folders(false, cx);
                }
            }
        }

        self.sync_menus(cx);
        self.update_sync();
        self.last_session_json = serde_json::to_vec(&self.build_saved_session(None)).ok();

        let restore_rect = if saved.window_mini {
            saved.mini_frame
        } else {
            saved.normal_frame
        };
        if let Some(rect) = restore_rect {
            cx.spawn_in(window, async move |_, cx| {
                if let Ok(Some(native)) = cx.update(|window, _| window_fit::native(window)) {
                    native.set_frame(rect);
                }
            })
            .detach();
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::KIND_MUSIC_TRACK;

    fn sample_audio(id: &str) -> AudioTrack {
        AudioTrack {
            id: id.to_owned(),
            kind: KIND_MUSIC_TRACK,
            identifier: Some(id.to_owned()),
            pubkey: "aa".repeat(32),
            title: id.to_owned(),
            artist: "Artist".to_owned(),
            album_artist: None,
            album: Some("Album".to_owned()),
            album_ref: None,
            disc_number: None,
            track_number: Some(1),
            audio_urls: vec![format!("https://cdn.example/{id}.mp3")],
            cover_url: None,
            duration_secs: 180,
            format: Some("MP3".to_owned()),
            released: None,
            tags: Vec::new(),
            preview_only: false,
            description: String::new(),
            published_at: 100,
            client: None,
        }
    }

    #[test]
    fn clamp_resume_position_resets_eof_and_near_end() {
        assert_eq!(clamp_resume_position(42.34, 180.0, false), 42.3);
        assert_eq!(clamp_resume_position(179.0, 180.0, false), 0.0);
        assert_eq!(clamp_resume_position(42.0, 180.0, true), 0.0);
        assert_eq!(clamp_resume_position(-5.0, 180.0, false), 0.0);
        assert_eq!(clamp_resume_position(f64::NAN, 180.0, false), 0.0);
    }

    #[test]
    fn trim_queue_keeps_window_around_current_track() {
        let queue: Vec<AudioTrack> = (0..400).map(|i| sample_audio(&format!("t{i}"))).collect();
        let trimmed = trim_queue_for_save(&queue, "t220");
        assert_eq!(trimmed.len(), MAX_SAVED_QUEUE);
        assert!(trimmed.iter().any(|t| t.id == "t220"));
    }

    #[test]
    fn saved_session_round_trips_audio_and_window_state() {
        let session = SavedSession {
            main_view_mode: Some(MainViewMode::AudioPlayer),
            audio_browse_tab: AudioBrowseTab::Albums,
            audio_source_filter: AudioSourceFilter::Local,
            active_artist: Some(("artist".into(), "local-file".into())),
            active_album_key: Some("virtual:artist:album".into()),
            active_author_pubkey: None,
            media: Some(SavedMedia::Audio {
                track: sample_audio("t1"),
                queue: vec![sample_audio("t1")],
                shuffle: true,
                repeat: Repeat::All,
                position_secs: 67.5,
            }),
            window_mini: true,
            normal_frame: Some(WindowRect {
                x: 100.0,
                y: 120.0,
                width: 1320.0,
                height: 840.0,
            }),
            mini_frame: Some(WindowRect {
                x: 1040.0,
                y: 740.0,
                width: 380.0,
                height: 124.0,
            }),
            mini_return_mode: Some(MainViewMode::AudioGrid),
        };
        let json = serde_json::to_string(&session).unwrap();
        let decoded: SavedSession = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.main_view_mode, session.main_view_mode);
        assert_eq!(decoded.audio_browse_tab, session.audio_browse_tab);
        assert_eq!(decoded.audio_source_filter, session.audio_source_filter);
        assert_eq!(decoded.active_artist, session.active_artist);
        assert_eq!(decoded.active_album_key, session.active_album_key);
        assert_eq!(decoded.window_mini, session.window_mini);
        assert_eq!(decoded.normal_frame, session.normal_frame);
        assert_eq!(decoded.mini_frame, session.mini_frame);
        assert_eq!(decoded.mini_return_mode, session.mini_return_mode);
        match decoded.media {
            Some(SavedMedia::Audio {
                track,
                queue,
                shuffle,
                repeat,
                position_secs,
            }) => {
                assert_eq!(track.id, "t1");
                assert_eq!(queue.len(), 1);
                assert!(shuffle);
                assert_eq!(repeat, Repeat::All);
                assert_eq!(position_secs, 67.5);
            }
            other => panic!("unexpected media: {other:?}"),
        }
    }
}
