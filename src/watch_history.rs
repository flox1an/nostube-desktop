use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::nostr_feed::VideoItem;

const MAX_AGE_SECS: u64 = 90 * 86_400;
const MAX_ENTRIES: usize = 120;
const MIN_RESUME_POSITION: f64 = 5.0;
const COMPLETED_FRACTION: f64 = 0.95;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WatchEntry {
    pub video: VideoItem,
    pub position: f64,
    pub duration: f64,
    pub watched_at: u64,
}

impl WatchEntry {
    fn effective_duration(&self) -> f64 {
        if self.duration.is_finite() && self.duration > 0.0 {
            self.duration
        } else {
            self.video.duration_secs as f64
        }
    }

    pub fn progress(&self) -> f32 {
        let duration = self.effective_duration();
        if !(duration > 0.0) || !self.position.is_finite() {
            return 0.0;
        }
        (self.position / duration).clamp(0.0, 1.0) as f32
    }

    pub fn is_in_progress(&self) -> bool {
        let duration = self.effective_duration();
        duration > 0.0
            && self.position.is_finite()
            && self.position >= MIN_RESUME_POSITION
            && self.position < duration * COMPLETED_FRACTION
    }
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct WatchHistory {
    #[serde(default)]
    pub entries: Vec<WatchEntry>,
    #[serde(skip)]
    clear_generation: u64,
    #[serde(skip)]
    removed_ids: HashMap<String, u64>,
}

impl WatchHistory {
    pub fn load() -> Self {
        Self::load_from(&Self::history_path())
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::history_path())
    }

    pub fn history_path() -> PathBuf {
        crate::settings::AppSettings::config_path().with_file_name("history.json")
    }

    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|data| serde_json::from_str(&data).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let json = serde_json::to_string_pretty(self)?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("history.json");
        let tmp_path =
            path.with_file_name(format!(".{file_name}.{}.{nanos}.tmp", std::process::id()));
        if let Err(err) = fs::write(&tmp_path, json) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err.into());
        }
        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err.into());
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn generation(&self) -> u64 {
        self.clear_generation
    }

    pub fn record(&mut self, video: &VideoItem, position: f64, duration: f64) {
        let _ = self.record_internal(video, position, duration);
    }

    #[cfg(test)]
    pub fn record_guarded(
        &mut self,
        video: &VideoItem,
        position_secs: f64,
        duration_secs: f64,
        generation: u64,
    ) -> bool {
        if generation < self.clear_generation {
            return false;
        }
        if let Some(&suppressed_until) = self.removed_ids.get(&video.id) {
            if generation < suppressed_until {
                return false;
            }
        }
        self.record_internal(video, position_secs, duration_secs)
    }

    fn record_internal(&mut self, video: &VideoItem, position: f64, duration: f64) -> bool {
        if video.id.trim().is_empty()
            || video.video_urls.iter().all(|url| url.trim().is_empty())
            || !position.is_finite()
        {
            return false;
        }

        self.removed_ids.remove(&video.id);

        let position = position.max(0.0);
        let video_duration = video.duration_secs as f64;
        let duration = if duration.is_finite() && duration > 0.0 {
            duration.max(video_duration)
        } else {
            video_duration
        };
        let now = unix_now();

        let old_video = self
            .entries
            .iter()
            .find(|entry| entry.video.id == video.id)
            .map(|entry| entry.video.clone());
        self.entries.retain(|entry| entry.video.id != video.id);

        let video = match old_video {
            Some(old) => merge_video(&old, video.clone()),
            None => video.clone(),
        };

        self.entries.insert(
            0,
            WatchEntry {
                video,
                position,
                duration,
                watched_at: now,
            },
        );

        let cutoff = now.saturating_sub(MAX_AGE_SECS);
        self.entries.retain(|entry| entry.watched_at >= cutoff);
        self.entries.truncate(MAX_ENTRIES);
        true
    }

    pub fn resume_position(&self, video_id: &str) -> Option<f64> {
        self.entries
            .iter()
            .find(|entry| entry.video.id == video_id)
            .filter(|entry| entry.is_in_progress())
            .map(|entry| entry.position)
    }

    pub fn continue_watching(&self, limit: usize) -> Vec<WatchEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.is_in_progress())
            .take(limit)
            .cloned()
            .collect()
    }

    #[allow(dead_code)]
    pub fn recent(&self, limit: usize) -> Vec<WatchEntry> {
        self.entries.iter().take(limit).cloned().collect()
    }

    pub fn remove(&mut self, video_id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.video.id != video_id);
        self.removed_ids.insert(
            video_id.to_string(),
            self.clear_generation.saturating_add(1),
        );
        self.entries.len() != before
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.removed_ids.clear();
        self.clear_generation = self.clear_generation.saturating_add(1);
    }

    pub fn clear_and_save(&mut self) -> Result<()> {
        self.clear();
        self.save()
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn merge_video(old: &VideoItem, mut new: VideoItem) -> VideoItem {
    if new.description.trim().is_empty() && !old.description.trim().is_empty() {
        new.description = old.description.clone();
    }
    if new.tags.is_empty() {
        new.tags = old.tags.clone();
    }
    if new.author_name.is_none() {
        new.author_name = old.author_name.clone();
    }
    if new.thumbnail_url.is_none() {
        new.thumbnail_url = old.thumbnail_url.clone();
        new.thumbnail_fallbacks = old.thumbnail_fallbacks.clone();
    }
    if new.content_warning.is_none() {
        new.content_warning = old.content_warning.clone();
    }
    if new.text_tracks.is_empty() {
        new.text_tracks = old.text_tracks.clone();
    }
    if new.variants.is_empty() {
        new.variants = old.variants.clone();
    }
    if new.video_urls.is_empty() {
        new.video_urls = old.video_urls.clone();
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_history_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "nostube-watch-history-{label}-{}-{nanos}",
            std::process::id()
        ));
        dir.join("history.json")
    }

    fn test_video(id: &str) -> VideoItem {
        VideoItem {
            id: id.to_string(),
            kind: 34235,
            identifier: None,
            title: format!("Video {id}"),
            description: "Description".to_string(),
            pubkey: "pubkey".to_string(),
            author_profile: None,
            author_name: Some("Author".to_string()),
            thumbnail_url: Some("https://example.com/thumb.jpg".to_string()),
            thumbnail_fallbacks: Vec::new(),
            duration_secs: 600,
            published_at: 0,
            video_urls: vec![format!("https://example.com/{id}.mp4")],
            variants: Vec::new(),
            text_tracks: Vec::new(),
            tags: vec!["tag".to_string()],
            content_warning: None,
            alias_ids: Vec::new(),
        }
    }

    #[test]
    fn roundtrip_persistence_and_corrupt_fallback() {
        let path = temp_history_path("roundtrip");
        assert!(WatchHistory::load_from(&path).entries.is_empty());

        let mut history = WatchHistory::default();
        history.record(&test_video("a"), 42.0, 600.0);
        history.save_to(&path).expect("save history");

        let loaded = WatchHistory::load_from(&path);
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].video.id, "a");
        assert_eq!(loaded.entries[0].position, 42.0);
        assert_eq!(loaded.entries[0].duration, 600.0);
        assert!(loaded.entries[0].watched_at > 0);

        fs::write(&path, "{ not valid json").expect("write corrupt file");
        assert!(WatchHistory::load_from(&path).entries.is_empty());

        let _ = fs::remove_dir_all(path.parent().expect("parent dir"));
    }

    #[test]
    fn resume_thresholds_and_continue_watching() {
        let mut history = WatchHistory::default();
        let mut below = test_video("below");
        below.duration_secs = 100;
        let mut active = test_video("active");
        active.duration_secs = 100;
        let mut completed = test_video("completed");
        completed.duration_secs = 100;
        let mut almost = test_video("almost");
        almost.duration_secs = 100;

        history.record(&below, 4.9, 100.0);
        assert_eq!(history.resume_position("below"), None);
        assert!(!history.entries[0].is_in_progress());
        assert!(history.continue_watching(10).is_empty());
        assert_eq!(history.recent(10).len(), 1);

        history.record(&active, 5.0, 100.0);
        assert_eq!(history.resume_position("active"), Some(5.0));
        assert!((history.entries[0].progress() - 0.05).abs() < 1e-6);

        history.record(&completed, 95.0, 100.0);
        assert_eq!(history.resume_position("completed"), None);
        assert!(!history.entries[0].is_in_progress());

        history.record(&almost, 94.9, 100.0);
        assert_eq!(history.resume_position("almost"), Some(94.9));

        let continue_ids: Vec<String> = history
            .continue_watching(10)
            .into_iter()
            .map(|entry| entry.video.id)
            .collect();
        assert_eq!(continue_ids, vec!["almost", "active"]);

        let recent_ids: Vec<String> = history
            .recent(10)
            .into_iter()
            .map(|entry| entry.video.id)
            .collect();
        assert_eq!(recent_ids, vec!["almost", "completed", "active", "below"]);
        assert_eq!(history.recent(2).len(), 2);
        assert_eq!(history.continue_watching(1).len(), 1);

        let fallback_duration = WatchEntry {
            video: test_video("fallback"),
            position: 150.0,
            duration: 0.0,
            watched_at: 1,
        };
        assert_eq!(fallback_duration.progress(), 0.25);
        let clamped = WatchEntry {
            video: test_video("clamped"),
            position: 900.0,
            duration: 600.0,
            watched_at: 1,
        };
        assert_eq!(clamped.progress(), 1.0);
    }

    #[test]
    fn record_ignores_invalid_and_clamps_position() {
        let mut history = WatchHistory::default();

        let mut empty_id = test_video("");
        history.record(&empty_id, 10.0, 100.0);
        empty_id.id = "keep".to_string();
        empty_id.video_urls.clear();
        history.record(&empty_id, 10.0, 100.0);
        history.record(&test_video("nan"), f64::NAN, 100.0);
        assert!(history.entries.is_empty());

        history.record(&test_video("negative"), -12.0, 100.0);
        assert_eq!(history.entries.len(), 1);
        assert_eq!(history.entries[0].position, 0.0);
    }

    #[test]
    fn prunes_old_entries_and_caps_length() {
        let now = unix_now();
        let mut history = WatchHistory {
            entries: vec![
                WatchEntry {
                    video: test_video("old"),
                    position: 50.0,
                    duration: 100.0,
                    watched_at: now.saturating_sub(91 * 86_400),
                },
                WatchEntry {
                    video: test_video("recent"),
                    position: 50.0,
                    duration: 100.0,
                    watched_at: now.saturating_sub(89 * 86_400),
                },
            ],
            ..Default::default()
        };

        history.record(&test_video("new"), 10.0, 100.0);
        let ids: Vec<&str> = history
            .entries
            .iter()
            .map(|entry| entry.video.id.as_str())
            .collect();
        assert_eq!(ids, vec!["new", "recent"]);

        let mut full = WatchHistory {
            entries: (0..125)
                .map(|i| WatchEntry {
                    video: test_video(&format!("v{i}")),
                    position: 10.0,
                    duration: 100.0,
                    watched_at: now,
                })
                .collect(),
            ..Default::default()
        };
        full.record(&test_video("extra"), 10.0, 100.0);
        assert_eq!(full.entries.len(), MAX_ENTRIES);
        assert_eq!(full.entries[0].video.id, "extra");
        assert!(full.entries.iter().all(|entry| entry.video.id != "v119"));
    }

    #[test]
    fn merge_preserves_richer_metadata_and_rewinds() {
        let mut history = WatchHistory::default();
        let mut rich = test_video("same");
        rich.description = "Rich description".to_string();
        rich.tags = vec!["rich".to_string()];
        rich.author_name = Some("Rich Author".to_string());
        rich.thumbnail_url = Some("https://example.com/rich.jpg".to_string());
        rich.content_warning = Some("warning".to_string());
        rich.text_tracks = vec![("en".to_string(), "https://example.com/en.vtt".to_string())];
        rich.variants = vec![crate::nostr_feed::VideoVariant {
            url: "https://example.com/rich.m3u8".to_string(),
            mime_type: Some("application/x-mpegURL".to_string()),
            dimensions: Some("1280x720".to_string()),
            quality: Some("720p".to_string()),
            fallback_urls: vec!["https://example.com/fallback.mp4".to_string()],
            is_hls: true,
        }];
        history.record(&rich, 100.0, 1000.0);
        history.record(&test_video("other"), 10.0, 100.0);

        let mut thin = test_video("same");
        thin.description.clear();
        thin.tags.clear();
        thin.author_name = None;
        thin.thumbnail_url = None;
        thin.content_warning = None;
        thin.text_tracks.clear();
        thin.variants.clear();
        thin.video_urls = vec!["https://example.com/new.mp4".to_string()];
        history.record(&thin, 20.0, 600.0);

        assert_eq!(history.entries.len(), 2);
        let entry = &history.entries[0];
        assert_eq!(entry.video.id, "same");
        assert_eq!(entry.position, 20.0);
        assert_eq!(entry.video.description, "Rich description");
        assert_eq!(entry.video.tags, vec!["rich".to_string()]);
        assert_eq!(entry.video.author_name.as_deref(), Some("Rich Author"));
        assert_eq!(
            entry.video.thumbnail_url.as_deref(),
            Some("https://example.com/rich.jpg")
        );
        assert_eq!(entry.video.content_warning.as_deref(), Some("warning"));
        assert_eq!(entry.video.text_tracks.len(), 1);
        assert_eq!(entry.video.variants.len(), 1);
        assert_eq!(entry.video.video_urls, vec!["https://example.com/new.mp4"]);

        let mut updated = test_video("same");
        updated.description = "New description".to_string();
        updated.tags = vec!["new".to_string()];
        updated.author_name = Some("New Author".to_string());
        updated.thumbnail_url = Some("https://example.com/new.jpg".to_string());
        updated.content_warning = Some("new warning".to_string());
        updated.text_tracks = vec![("fr".to_string(), "https://example.com/fr.vtt".to_string())];
        updated.variants = vec![crate::nostr_feed::VideoVariant {
            url: "https://example.com/new.m3u8".to_string(),
            mime_type: None,
            dimensions: None,
            quality: None,
            fallback_urls: Vec::new(),
            is_hls: true,
        }];
        history.record(&updated, 30.0, 600.0);

        let entry = &history.entries[0];
        assert_eq!(entry.video.description, "New description");
        assert_eq!(entry.video.tags, vec!["new".to_string()]);
        assert_eq!(entry.video.author_name.as_deref(), Some("New Author"));
        assert_eq!(
            entry.video.thumbnail_url.as_deref(),
            Some("https://example.com/new.jpg")
        );
        assert_eq!(entry.video.content_warning.as_deref(), Some("new warning"));
        assert_eq!(entry.video.text_tracks[0].0, "fr");
        assert_eq!(entry.video.variants[0].url, "https://example.com/new.m3u8");

        assert!(history.remove("same"));
        assert!(!history.remove("same"));
        assert_eq!(history.entries.len(), 1);
    }

    #[test]
    fn remove_clears_resume_and_suppresses_inflight_save() {
        let mut history = WatchHistory::default();
        let generation = history.generation();
        let video_a = test_video("a");
        let video_b = test_video("b");

        assert!(history.record_guarded(&video_a, 45.0, 600.0, generation));
        assert!(history.record_guarded(&video_b, 90.0, 600.0, generation));
        assert_eq!(history.resume_position("a"), Some(45.0));
        assert_eq!(history.resume_position("b"), Some(90.0));

        assert!(history.remove("a"));
        assert_eq!(history.resume_position("a"), None);
        assert!(history.entries.iter().all(|entry| entry.video.id != "a"));

        // Stale save from before remove for "a" is suppressed.
        assert!(!history.record_guarded(&video_a, 50.0, 600.0, generation));
        assert_eq!(history.resume_position("a"), None);

        // Save from the same generation for unrelated "b" is still accepted.
        assert!(history.record_guarded(&video_b, 120.0, 600.0, generation));
        assert_eq!(history.resume_position("b"), Some(120.0));
    }

    #[test]
    fn clear_wipes_entries_persists_atomically_and_suppresses_stale_writes() {
        let path = temp_history_path("clear-atomic");
        let mut history = WatchHistory::default();
        let gen_before_clear = history.generation();

        history.record(&test_video("a"), 60.0, 600.0);
        history.record(&test_video("b"), 120.0, 600.0);
        history.save_to(&path).expect("initial save");
        assert_eq!(history.resume_position("a"), Some(60.0));

        history.clear();
        assert!(history.entries.is_empty());
        assert_eq!(history.resume_position("a"), None);
        assert_eq!(history.resume_position("b"), None);
        assert!(history.generation() > gen_before_clear);

        history.save_to(&path).expect("save cleared history");
        let loaded = WatchHistory::load_from(&path);
        assert!(loaded.entries.is_empty());
        assert_eq!(loaded.resume_position("a"), None);

        // Ensure no leftover temporary files remain in the directory.
        let dir = path.parent().expect("parent dir");
        let file_names: Vec<String> = fs::read_dir(dir)
            .expect("read temp dir")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(file_names, vec!["history.json".to_string()]);

        // Late write from before clear is suppressed.
        assert!(!history.record_guarded(&test_video("a"), 75.0, 600.0, gen_before_clear));
        assert!(history.entries.is_empty());

        // Write from the new generation succeeds.
        let gen_after_clear = history.generation();
        assert!(history.record_guarded(&test_video("c"), 30.0, 600.0, gen_after_clear));
        assert_eq!(history.resume_position("c"), Some(30.0));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn record_rejects_whitespace_and_non_finite_and_normalizes_duration() {
        let mut history = WatchHistory::default();

        let mut blank_id = test_video("   ");
        history.record(&blank_id, 10.0, 100.0);

        blank_id.id = "blank-urls".to_string();
        blank_id.video_urls = vec!["   ".to_string(), "\t".to_string()];
        history.record(&blank_id, 10.0, 100.0);

        history.record(&test_video("pos-inf"), f64::INFINITY, 100.0);
        history.record(&test_video("neg-inf"), f64::NEG_INFINITY, 100.0);
        assert!(history.entries.is_empty());

        // One non-empty URL among blanks is accepted.
        let mut mixed_urls = test_video("mixed");
        mixed_urls.video_urls = vec![
            "  ".to_string(),
            "https://example.com/mixed.mp4".to_string(),
        ];
        mixed_urls.duration_secs = 200;
        history.record(&mixed_urls, 25.0, 0.0);
        assert_eq!(history.entries[0].duration, 200.0);

        // Non-finite duration falls back to video.duration_secs.
        history.record(&mixed_urls, 30.0, f64::NAN);
        assert_eq!(history.entries[0].duration, 200.0);
        history.record(&mixed_urls, 35.0, f64::INFINITY);
        assert_eq!(history.entries[0].duration, 200.0);

        // Smaller reported duration does not shrink below video.duration_secs; larger wins.
        history.record(&mixed_urls, 40.0, 150.0);
        assert_eq!(history.entries[0].duration, 200.0);
        history.record(&mixed_urls, 45.0, 350.0);
        assert_eq!(history.entries[0].duration, 350.0);
    }

    #[test]
    fn continue_watching_filters_zero_duration_just_started_and_near_end() {
        let mut history = WatchHistory::default();

        // Zero duration (both recorded and metadata)
        let mut zero = test_video("zero");
        zero.duration_secs = 0;
        history.record(&zero, 30.0, 0.0);
        assert!(!history.entries[0].is_in_progress());
        assert_eq!(history.entries[0].progress(), 0.0);
        assert_eq!(history.resume_position("zero"), None);

        // Non-finite duration with zero metadata duration
        let mut nan_zero = test_video("nan-zero");
        nan_zero.duration_secs = 0;
        history.record(&nan_zero, 15.0, f64::NAN);
        assert!(!history.entries[0].is_in_progress());
        assert_eq!(history.entries[0].progress(), 0.0);

        // Just started (below MIN_RESUME_POSITION = 5.0)
        let mut started = test_video("started");
        started.duration_secs = 100;
        history.record(&started, 0.0, 100.0);
        assert!(!history.entries[0].is_in_progress());
        history.record(&started, 4.999, 100.0);
        assert!(!history.entries[0].is_in_progress());

        // Completed videos near the end (>= COMPLETED_FRACTION = 0.95)
        let mut near_end_done = test_video("near-end-done");
        near_end_done.duration_secs = 100;
        history.record(&near_end_done, 95.0, 100.0);
        assert!(!history.entries[0].is_in_progress());
        history.record(&near_end_done, 99.9, 100.0);
        assert!(!history.entries[0].is_in_progress());
        history.record(&near_end_done, 120.0, 100.0);
        assert!(!history.entries[0].is_in_progress());
        assert_eq!(history.entries[0].progress(), 1.0);

        // In-progress videos: older one recorded first, newer one with smaller position recorded second
        let mut first = test_video("first");
        first.duration_secs = 100;
        history.record(&first, 80.0, 100.0);

        let mut second = test_video("second");
        second.duration_secs = 100;
        history.record(&second, 12.0, 100.0);

        let mut edge_in_progress = test_video("edge");
        edge_in_progress.duration_secs = 100;
        history.record(&edge_in_progress, 94.99, 100.0);

        let ids: Vec<String> = history
            .continue_watching(10)
            .into_iter()
            .map(|e| e.video.id)
            .collect();
        assert_eq!(ids, vec!["edge", "second", "first"]);
        assert!(history.continue_watching(0).is_empty());

        // Re-recording an in-progress video as completed removes it from continue_watching
        // but keeps it at the top of recent.
        history.record(&second, 96.0, 100.0);
        let ids_after: Vec<String> = history
            .continue_watching(10)
            .into_iter()
            .map(|e| e.video.id)
            .collect();
        assert_eq!(ids_after, vec!["edge", "first"]);
        assert_eq!(history.recent(1)[0].video.id, "second");
    }

    #[test]
    fn remove_missing_and_rerecord_lifts_suppression() {
        let mut history = WatchHistory::default();
        assert!(!history.remove("missing"));

        let generation = history.generation();
        let video = test_video("v1");
        assert!(history.record_guarded(&video, 30.0, 300.0, generation));
        assert!(history.remove("v1"));
        assert!(!history.remove("v1"));
        assert!(history.continue_watching(10).is_empty());
        assert!(history.recent(10).is_empty());
        assert_eq!(history.resume_position("v1"), None);

        // Stale guarded write is still blocked.
        assert!(!history.record_guarded(&video, 35.0, 300.0, generation));

        // Direct record clears removed_ids entry so future writes at the same generation work.
        history.record(&video, 40.0, 300.0);
        assert_eq!(history.resume_position("v1"), Some(40.0));
        assert!(history.record_guarded(&video, 50.0, 300.0, generation));
        assert_eq!(history.resume_position("v1"), Some(50.0));
    }

    #[test]
    fn serde_json_roundtrip_skips_internal_state() {
        let mut history = WatchHistory::default();
        let mut v = test_video("serde-1");
        v.content_warning = Some("nsfw".to_string());
        v.text_tracks = vec![("de".to_string(), "https://example.com/de.vtt".to_string())];
        v.variants = vec![crate::nostr_feed::VideoVariant {
            url: "https://example.com/serde-1.mp4".to_string(),
            mime_type: Some("video/mp4".to_string()),
            dimensions: Some("1920x1080".to_string()),
            quality: Some("1080p".to_string()),
            fallback_urls: vec!["https://example.com/fb.mp4".to_string()],
            is_hls: false,
        }];
        history.record(&v, 123.5, 600.0);
        history.remove("deleted-id");
        history.clear();
        history.record(&v, 123.5, 600.0);

        let json = serde_json::to_string(&history).expect("serialize watch history");
        assert!(!json.contains("clear_generation"));
        assert!(!json.contains("removed_ids"));

        let decoded: WatchHistory = serde_json::from_str(&json).expect("deserialize watch history");
        assert_eq!(decoded.entries.len(), 1);
        assert_eq!(decoded.entries[0].video.id, "serde-1");
        assert_eq!(decoded.entries[0].position, 123.5);
        assert_eq!(decoded.entries[0].duration, 600.0);
        assert_eq!(decoded.entries[0].watched_at, history.entries[0].watched_at);
        assert_eq!(
            decoded.entries[0].video.content_warning.as_deref(),
            Some("nsfw")
        );
        assert_eq!(decoded.entries[0].video.text_tracks.len(), 1);
        assert_eq!(decoded.entries[0].video.variants.len(), 1);
        assert_eq!(decoded.generation(), 0);

        // Missing entries field defaults to empty.
        let empty: WatchHistory = serde_json::from_str("{}").expect("deserialize empty object");
        assert!(empty.entries.is_empty());
    }
}
