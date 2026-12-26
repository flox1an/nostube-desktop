//! Tells the operating system what is playing and carries out its media commands; see
//! [`crate::system_playback`] for the rules.

use std::path::{Path, PathBuf};

use crate::system_playback::*;
use crate::*;

/// Media panels may lag a little; the screen is checked with every poll.
const REPORT_INTERVAL: Duration = Duration::from_millis(200);

/// Right after a (re)start the player still reports the end of the previous run.
const STALE_END: Duration = Duration::from_millis(1500);

pub(crate) struct SystemPlayback {
    /// `None` once the app quits.
    platform: Option<(ScreenAwake, MediaSession)>,
    awake: bool,
    last_running: Instant,
    reported: Option<(NowPlaying, Instant)>,
    last_check: Instant,
    /// Item and image that `art` shows or will show.
    art_source: Option<(String, gpui::ImageId)>,
    art: Option<PathBuf>,
    _art_task: Option<Task<()>>,
    _commands: Task<()>,
    _quit: gpui::Subscription,
}

impl SystemPlayback {
    pub(crate) fn new(window: &Window, cx: &mut Context<NosTubeApp>) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let commands = cx.spawn(async move |this, cx| {
            while let Some(command) = rx.recv().await {
                let applied = this.update(cx, |this, cx| this.apply_media_command(command, cx));
                if applied.is_err() {
                    break;
                }
            }
        });
        let quit = cx.on_app_quit(|this, _| {
            this.system.shut_down();
            async {}
        });
        Self {
            platform: Some((ScreenAwake::new(window), MediaSession::new(window, tx))),
            awake: false,
            last_running: Instant::now(),
            reported: None,
            last_check: Instant::now(),
            art_source: None,
            art: None,
            _art_task: None,
            _commands: commands,
            _quit: quit,
        }
    }

    fn shut_down(&mut self) {
        self.platform = None;
        self._art_task = None;
        if let Some(path) = self.art.take() {
            let _ = std::fs::remove_file(path);
        }
    }

    fn update_awake(&mut self, activity: Activity) {
        if activity.running() {
            self.last_running = Instant::now();
        }
        self.awake = keep_awake(activity, self.awake, self.last_running.elapsed());
        if let Some((screen, _)) = &mut self.platform {
            screen.set(self.awake);
        }
    }

    fn report(&mut self, now: Option<NowPlaying>) {
        let Some((_, media)) = &mut self.platform else {
            return;
        };
        let Some(now) = now else {
            if self.reported.take().is_some() {
                media.update(None, Change::Details);
            }
            return;
        };
        let old = self.reported.as_ref();
        let elapsed = old.map_or(Duration::ZERO, |(_, at)| at.elapsed());
        let change = change(old.map(|(old, _)| old), elapsed, &now);
        if change != Change::None {
            media.update(Some(&now), change);
            self.reported = Some((now, Instant::now()));
        }
    }
}

impl NosTubeApp {
    /// Called by the poll loop after it has updated the playback state.
    pub(crate) fn sync_system_playback(&mut self, cx: &mut Context<Self>) {
        let activity = self.playback_activity();
        self.system.update_awake(activity);
        if self.system.last_check.elapsed() >= REPORT_INTERVAL {
            self.system.last_check = Instant::now();
            self.sync_art(cx);
            let now = self.now_playing(activity);
            self.system.report(now);
        }
    }

    fn playback_activity(&self) -> Activity {
        let state = &self.playback;
        // mpv pauses at the end, so both belong together.
        let restarting = state.eof && self.last_video_load.elapsed() < STALE_END;
        Activity {
            open: self.selected_video.is_some()
                || self.audio.selected.is_some()
                || self.is_live_mode(),
            paused: state.paused && !restarting,
            ended: state.eof && !restarting,
            failed: is_playback_error(&state.status_text),
            buffering: state.buffering,
            picture: self.has_video_frame && state.video_width > 0 && state.video_height > 0,
        }
    }

    fn active_stream(&self) -> Option<&live::model::LiveStream> {
        self.community
            .active_live_stream
            .as_ref()
            .filter(|_| self.is_live_mode())
    }

    fn now_playing(&self, activity: Activity) -> Option<NowPlaying> {
        let state = &self.playback;
        let (id, title, channel, seekable) = if let Some(stream) = self.active_stream() {
            let title = if stream.title.trim().is_empty() {
                tr(self.settings.language, "live.untitled").to_string()
            } else {
                single_line(&stream.title)
            };
            let plan = self.community.live_playback.active_plan.as_ref();
            (
                stream.address.clone(),
                title,
                self.profile_labels(&stream.host_pubkey, None).0,
                plan.is_some_and(|plan| plan.show_progress_bar),
            )
        } else if let Some(track) = self.audio.selected.as_ref() {
            (
                track.id.clone(),
                single_line(&track.title),
                single_line(&track.artist),
                true,
            )
        } else {
            let video = self.selected_video.as_ref()?;
            (
                video.id.clone(),
                single_line(&video.title),
                self.author_label(video),
                true,
            )
        };
        Some(NowPlaying {
            id,
            title,
            channel,
            art: self.system.art.clone(),
            duration: (seekable && state.duration > 0.0).then_some(state.duration),
            position: state.position,
            playing: activity.wants_to_play(),
            stalled: activity.buffering,
            speed: state.speed,
            can_skip: if self.audio.selected.is_some() {
                self.audio.queue.len() > 1
            } else {
                !self.is_live_mode() && self.active_queue_videos().nth(1).is_some()
            },
        })
    }

    /// Writes the thumbnail the app shows to a file for the system. That way nobody else
    /// loads it past the image proxy, and a blurred thumbnail stays blurred.
    fn sync_art(&mut self, cx: &mut Context<Self>) {
        let current = if let Some(stream) = self.active_stream() {
            let url = stream.image_url.as_deref();
            let url = url.filter(|_| stream.content_warning.is_none());
            let image = self.image(ImageKind::Poster, url, &stream.host_pubkey);
            Some((stream.address.clone(), image.loaded))
        } else if let Some(track) = self.audio.selected.as_ref() {
            let image = self.image(ImageKind::Poster, track.cover_url.as_deref(), &track.pubkey);
            Some((track.id.clone(), image.loaded))
        } else {
            let video = self.selected_video.as_ref();
            video.map(|video| (video.id.clone(), self.video_thumbnail_image(video).loaded))
        };
        let (item, image) = current.unzip();
        let system = &mut self.system;
        if system.art_source.as_ref().map(|(item, _)| item) != item.as_ref() {
            system.art_source = None;
            system.art = None;
            system._art_task = None;
        }
        // An image dropped from memory meanwhile is still good on disk.
        let (Some(item), Some(image)) = (item, image.flatten()) else {
            return;
        };
        let source = (item, image.id);
        if system.platform.is_none() || system.art_source.as_ref() == Some(&source) {
            return;
        }
        let name = format!("{}-{}.png", std::process::id(), image.id.0);
        system.art_source = Some(source);
        let written = cx.background_executor().spawn(async move {
            write_art(&image, &paths::cache_dir()?.join("now-playing"), &name)
        });
        system._art_task = Some(cx.spawn(async move |this, cx| {
            let art = written.await;
            let _ = this.update(cx, |this, _| this.system.art = art);
        }));
    }

    fn apply_media_command(&mut self, command: MediaCommand, cx: &mut Context<Self>) {
        let live = self.is_live_mode();
        if self.selected_video.is_none() && self.audio.selected.is_none() && !live {
            return;
        }
        let offset = match command {
            MediaCommand::Next => 1,
            MediaCommand::Previous => -1,
            _ => {
                let state = &self.playback;
                let duration = self
                    .system
                    .reported
                    .as_ref()
                    .and_then(|(now, _)| now.duration);
                if command.toggles(!state.paused && !state.eof) {
                    self.toggle_playback(cx);
                } else if let Some(target) = command.seek_target(state.position, duration) {
                    self.player.seek_absolute(target);
                    self.playback.position = target;
                    cx.notify();
                }
                return;
            }
        };
        if live {
            return;
        }
        if self.audio.selected.is_some() {
            self.step_audio_track(offset, cx);
        } else if matches!(self.main_view_mode, MainViewMode::Shorts) {
            self.short_adjacent_video(offset, None, cx);
        } else {
            self.play_adjacent_video(offset, None, cx);
        }
    }
}

/// Saves `image` as the only file in `dir`. A new name for every image makes desktops that
/// remember pictures by their address notice the change.
fn write_art(image: &RenderImage, dir: &Path, name: &str) -> Option<PathBuf> {
    let size = image.size(0);
    let (width, height) = (size.width.0 as u32, size.height.0 as u32);
    let mut pixels = image.as_bytes(0)?.to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2); // GPUI keeps BGRA.
    }
    let picture = image::RgbaImage::from_raw(width, height, pixels)?;
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).ok()?;
    let path = dir.join(name);
    picture.save(&path).ok()?;
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn art_is_written_as_png_and_replaces_the_previous_file() {
        let base = std::env::temp_dir().join(format!("nostube-art-{}", std::process::id()));
        let dir = base.join("now-playing");
        let bgra = vec![255, 0, 0, 255, 0, 0, 255, 255];
        let image = bgra_to_render_image(2, 1, bgra).unwrap();
        let first = write_art(&image, &dir, "1.png").unwrap();
        let second = write_art(&image, &dir, "2.png").unwrap();
        assert!(!first.exists());
        let png = image::open(second).unwrap().into_rgba8();
        assert_eq!(png.get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(png.get_pixel(1, 0).0, [255, 0, 0, 255]);
        let _ = std::fs::remove_dir_all(base);
    }
}
