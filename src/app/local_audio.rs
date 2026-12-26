//! Playing audio files from disk and scanning configured local music folders into SQLite.

use std::path::PathBuf;
use std::sync::Arc;

use crate::audio::catalog_db::AudioCatalogSnapshot;
use crate::audio::local::{read_track, sort_tracks};
use crate::audio::scanner::{
    ScanPhase, ScanProgress, ScanUpdate, normalize_folder_path, scan_default_catalog_with_updates,
};
use crate::*;

#[derive(Clone, Default)]
struct ScanLiveState {
    progress: ScanProgress,
    snapshot_seq: u64,
    snapshot: Option<Arc<AudioCatalogSnapshot>>,
}

/// Human-readable status text for an in-progress local music scan (shared by Settings and
/// the Audio Hub).
pub(crate) fn format_scan_progress(lang: Language, progress: Option<ScanProgress>) -> String {
    let Some(p) = progress else {
        return tr(lang, "settings.cache.music_scanning").to_string();
    };
    match p.phase {
        ScanPhase::Discovering => {
            if p.dirs_visited == 0 && p.files_found == 0 {
                tr(lang, "settings.cache.music_scanning").to_string()
            } else {
                tf(
                    lang,
                    "audio.scan_discovering",
                    &[&p.dirs_visited.to_string(), &p.files_found.to_string()],
                )
            }
        }
        ScanPhase::Indexing => {
            if p.to_process == 0 {
                tr(lang, "audio.scan_finalizing").to_string()
            } else {
                let pct = ((p.processed as f32 / p.to_process as f32) * 100.0)
                    .round()
                    .clamp(0.0, 100.0) as u32;
                tf(
                    lang,
                    "audio.scan_indexing",
                    &[
                        &p.processed.to_string(),
                        &p.to_process.to_string(),
                        &pct.to_string(),
                    ],
                )
            }
        }
    }
}

/// Compact 4px progress bar shared by Settings and the Audio Hub during folder scans.
pub(crate) fn scan_progress_bar(progress: Option<ScanProgress>) -> AnyElement {
    let fraction = progress.and_then(ScanProgress::fraction);
    let mut track = div()
        .w_full()
        .h(px(4.0))
        .rounded_full()
        .bg(rgb(crate::ui_controls::CONTROL_TRACK_BG))
        .border_1()
        .border_color(rgba(crate::ui_controls::CARD_BORDER))
        .overflow_hidden();

    match fraction {
        Some(ratio) => {
            track = track.child(
                div()
                    .h_full()
                    .w(relative(ratio.clamp(0.02, 1.0)))
                    .bg(rgb(crate::accent::fill())),
            );
        }
        None => {
            // Discovery phase: subtle partial accent fill until the total file count is known.
            track = track.child(
                div()
                    .h_full()
                    .w(relative(0.28))
                    .bg(rgba(crate::accent::tint(0x88))),
            );
        }
    }

    track.into_any_element()
}

impl NosTubeApp {
    /// Opens files that were dropped or handed over by the system. Audio files become one
    /// queue; otherwise the first video plays.
    pub(crate) fn open_local_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let first = paths
            .iter()
            .find(|p| file_associations::is_playable_path(p));
        match first {
            Some(path) if file_associations::is_audio_path(path) => {
                let audio = paths
                    .into_iter()
                    .filter(|p| file_associations::is_audio_path(p) && p.is_file())
                    .collect();
                self.open_local_audio(audio, cx);
            }
            Some(path) => self.open_local_file(path.clone(), cx),
            None => {}
        }
    }

    fn open_local_audio(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        // Tags and covers are read off the main thread.
        let read = cx.background_executor().spawn(async move {
            let mut tracks: Vec<_> = paths.iter().map(|path| read_track(path)).collect();
            sort_tracks(&mut tracks);
            tracks
        });
        self._local_audio_task = Some(cx.spawn(async move |this, cx| {
            let tracks = read.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(first) = tracks.first().cloned() {
                    this.open_audio_track(first, tracks, cx);
                }
            });
        }));
    }

    /// Opens the native folder picker and adds any chosen directories to `settings.music_folders`.
    pub(crate) fn pick_and_add_music_folders(&mut self, cx: &mut Context<Self>) {
        let lang = self.settings.language;
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(tr(lang, "settings.cache.music_pick_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = prompt.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                let mut added = false;
                app.apply_settings_change(false, cx, |s, _, _| {
                    for path in paths {
                        if !path.is_dir() {
                            continue;
                        }
                        let normalized = normalize_folder_path(&path);
                        if !s
                            .music_folders
                            .iter()
                            .any(|existing| existing == &normalized)
                        {
                            s.music_folders.push(normalized);
                            added = true;
                        }
                    }
                });
                if added {
                    app.scan_local_music_folders(true, cx);
                }
            });
        })
        .detach();
    }

    /// Removes a configured music folder and prunes its tracks from the local SQLite index.
    pub(crate) fn remove_music_folder(&mut self, idx: usize, cx: &mut Context<Self>) {
        let mut removed = false;
        self.apply_settings_change(false, cx, |s, _, _| {
            if idx < s.music_folders.len() {
                s.music_folders.remove(idx);
                removed = true;
            }
        });
        if removed {
            self.scan_local_music_folders(true, cx);
        }
    }

    /// Incrementally scans all configured `settings.music_folders` on a background thread,
    /// streaming throttled progress updates to the UI.
    pub(crate) fn scan_local_music_folders(&mut self, notify_user: bool, cx: &mut Context<Self>) {
        self.ensure_audio_db_loaded();
        self.audio.local_scan_started = true;
        self.audio.local_scanning = true;
        self.audio.scan_progress = Some(ScanProgress::default());
        let folders = self.settings.music_folders.clone();
        cx.notify();

        let (live_tx, mut live_rx) = tokio::sync::watch::channel(ScanLiveState::default());
        let (done_tx, done_rx) = oneshot::channel();
        self.runtime.spawn_blocking(move || {
            let result = scan_default_catalog_with_updates(&folders, |update| match update {
                ScanUpdate::Progress(p) => {
                    live_tx.send_modify(|s| s.progress = p);
                }
                ScanUpdate::Snapshot(snap) => {
                    let snap = Arc::new(snap);
                    live_tx.send_modify(|s| {
                        s.snapshot_seq = s.snapshot_seq.wrapping_add(1);
                        s.snapshot = Some(snap);
                    });
                }
            });
            let _ = done_tx.send(result);
        });

        self.audio._scan_task = Some(cx.spawn(async move |this, cx| {
            let mut applied_seq = 0u64;
            // Stream live progress and intermediate catalog snapshots until the scanner drops `live_tx`.
            while live_rx.changed().await.is_ok() {
                let state = live_rx.borrow_and_update().clone();
                let new_snapshot = (state.snapshot_seq != applied_seq)
                    .then(|| state.snapshot.as_ref().map(|arc| (**arc).clone()))
                    .flatten();
                if new_snapshot.is_some() {
                    applied_seq = state.snapshot_seq;
                }
                let alive = this.update(cx, |app, cx| {
                    app.audio.scan_progress = Some(state.progress);
                    if let Some(snapshot) = new_snapshot {
                        app.audio.catalog = snapshot;
                        app.refresh_audio_search(cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }

            let Ok(result) = done_rx.await else {
                let _ = this.update(cx, |app, cx| {
                    app.audio.local_scanning = false;
                    app.audio.scan_progress = None;
                    cx.notify();
                });
                return;
            };

            let _ = this.update(cx, |app, cx| {
                app.audio.local_scanning = false;
                app.audio.scan_progress = None;
                match result {
                    Ok((summary, maybe_snapshot)) => {
                        if let Some(snapshot) = maybe_snapshot {
                            app.audio.catalog = snapshot;
                            if !app.audio.catalog.has_local_tracks()
                                && app.audio.source_filter
                                    == crate::audio::catalog_db::AudioSourceFilter::Local
                            {
                                app.audio.source_filter =
                                    crate::audio::catalog_db::AudioSourceFilter::All;
                            }
                            app.refresh_audio_search(cx);
                        }
                        if notify_user {
                            let lang = app.settings.language;
                            let total = summary.total_files.to_string();
                            app.set_notice(tf(lang, "audio.scan_done", &[&total]), cx);
                        }
                    }
                    Err(err) => {
                        if notify_user {
                            let lang = app.settings.language;
                            let detail = truncate_chars(&err.to_string(), 64);
                            app.set_notice(tf(lang, "audio.scan_error", &[&detail]), cx);
                        }
                    }
                }
                cx.notify();
            });
        }));
    }
}
