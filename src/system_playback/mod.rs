//! What the operating system learns about playback: whether the screen has to stay on, and
//! what media keys, lock screen and desktop panels show and control.
//!
//! The decisions here are pure. Each platform implements two small types on top of them:
//! `ScreenAwake`, which holds or releases the screen, and `MediaSession`, which shows a
//! [`NowPlaying`] and sends back [`MediaCommand`]s. `app::system_playback` connects both to
//! the player.

use std::path::PathBuf;
use std::time::Duration;

#[cfg_attr(target_os = "macos", path = "awake_macos.rs")]
#[cfg_attr(target_os = "windows", path = "awake_windows.rs")]
#[cfg_attr(target_os = "linux", path = "awake_linux.rs")]
mod awake;
#[cfg_attr(target_os = "macos", path = "media_macos.rs")]
#[cfg_attr(target_os = "windows", path = "media_windows.rs")]
#[cfg_attr(target_os = "linux", path = "media_linux.rs")]
mod media;
#[cfg(target_os = "linux")]
mod wayland_idle;

pub(crate) use awake::ScreenAwake;
pub(crate) use media::MediaSession;

/// Shown by the system next to the inhibitor, for example in `pmset -g assertions`.
#[cfg(any(target_os = "macos", target_os = "linux"))]
const AWAKE_REASON: &str = "Playing a video";

/// How long loading or buffering may last before the screen is released again. Shorter gaps
/// (the next video of a playlist, a network hiccup) must not let an overdue screensaver in.
const STALL_GRACE: Duration = Duration::from_secs(30);

/// A position further off than this was a seek, not normal playback.
const JUMP_SECS: f64 = 1.0;

/// Receives commands on any thread.
pub(crate) type CommandSender = tokio::sync::mpsc::UnboundedSender<MediaCommand>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Activity {
    /// A video or live stream is open.
    pub(crate) open: bool,
    pub(crate) paused: bool,
    pub(crate) ended: bool,
    pub(crate) failed: bool,
    /// Loading, or waiting for the network.
    pub(crate) buffering: bool,
    /// There is a picture, not just sound.
    pub(crate) picture: bool,
}

impl Activity {
    /// Whether moving pictures are on screen right now.
    pub(crate) fn running(self) -> bool {
        self.wants_to_play() && self.picture && !self.buffering
    }

    pub(crate) fn wants_to_play(self) -> bool {
        self.open && !self.paused && !self.ended && !self.failed
    }
}

/// Whether the screen has to stay on. `held` is the current answer and `stalled` the time
/// since the video last ran.
pub(crate) fn keep_awake(activity: Activity, held: bool, stalled: Duration) -> bool {
    activity.running() || (activity.wants_to_play() && held && stalled < STALL_GRACE)
}

/// The playing item as the system shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NowPlaying {
    /// Tells items with the same title apart.
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) channel: String,
    /// PNG file with the thumbnail.
    pub(crate) art: Option<PathBuf>,
    /// `None` for live streams, which cannot be sought either.
    pub(crate) duration: Option<f64>,
    pub(crate) position: f64,
    pub(crate) playing: bool,
    /// Set to play, but loading or waiting for the network.
    pub(crate) stalled: bool,
    pub(crate) speed: f64,
    /// Whether there is a queue to step through.
    pub(crate) can_skip: bool,
}

impl NowPlaying {
    /// Seconds of video per second of real time.
    pub(crate) fn rate(&self) -> f64 {
        if self.playing && !self.stalled {
            self.speed
        } else {
            0.0
        }
    }

    /// Where playback is `elapsed` after this was reported.
    pub(crate) fn position_after(&self, elapsed: Duration) -> f64 {
        let position = self.position + elapsed.as_secs_f64() * self.rate();
        self.duration
            .map_or(position, |duration| position.min(duration))
            .max(0.0)
    }
}

/// What the system has to be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// Nothing: the system counts the seconds itself.
    None,
    /// Only the position, after a seek.
    Position,
    Details,
}

/// Compares `new` with what was reported `elapsed` ago.
pub(crate) fn change(old: Option<&NowPlaying>, elapsed: Duration, new: &NowPlaying) -> Change {
    let Some(old) = old else {
        return Change::Details;
    };
    let same_duration = match (old.duration, new.duration) {
        (Some(a), Some(b)) => (a - b).abs() < 0.5,
        (a, b) => a == b,
    };
    let rest_of_old = NowPlaying {
        duration: new.duration,
        position: new.position,
        ..old.clone()
    };
    if !same_duration || rest_of_old != *new {
        Change::Details
    } else if (old.position_after(elapsed) - new.position).abs() > JUMP_SECS {
        Change::Position
    } else {
        Change::None
    }
}

/// A request from a media key, the lock screen or a desktop panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MediaCommand {
    Play,
    Pause,
    /// Windows sends the button that applies instead.
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    Toggle,
    Next,
    Previous,
    /// Seconds from the start.
    SeekTo(f64),
    /// Seconds from here; only MPRIS asks for this.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    SeekBy(f64),
}

impl MediaCommand {
    /// Whether it starts a stopped video or stops a running one.
    pub(crate) fn toggles(self, playing: bool) -> bool {
        match self {
            Self::Play => !playing,
            Self::Pause => playing,
            Self::Toggle => true,
            _ => false,
        }
    }

    /// Where it seeks to, if it does.
    pub(crate) fn seek_target(self, position: f64, duration: Option<f64>) -> Option<f64> {
        let target = match self {
            Self::SeekTo(secs) => secs,
            Self::SeekBy(secs) => position + secs,
            _ => return None,
        };
        let duration = duration?;
        target.is_finite().then(|| target.min(duration).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNING: Activity = Activity {
        open: true,
        paused: false,
        ended: false,
        failed: false,
        buffering: false,
        picture: true,
    };

    #[test]
    fn a_running_picture_keeps_the_screen_on() {
        assert!(keep_awake(RUNNING, false, Duration::ZERO));
        assert!(keep_awake(RUNNING, true, Duration::ZERO));
    }

    #[test]
    fn pause_end_error_and_closing_release_at_once() {
        let stopped = [
            Activity {
                paused: true,
                ..RUNNING
            },
            Activity {
                ended: true,
                ..RUNNING
            },
            Activity {
                failed: true,
                ..RUNNING
            },
            Activity {
                open: false,
                ..RUNNING
            },
        ];
        for activity in stopped {
            assert!(!keep_awake(activity, true, Duration::ZERO), "{activity:?}");
        }
    }

    #[test]
    fn loading_and_sound_alone_do_not_start_it() {
        for activity in [
            Activity {
                buffering: true,
                ..RUNNING
            },
            Activity {
                picture: false,
                ..RUNNING
            },
        ] {
            assert!(!keep_awake(activity, false, Duration::ZERO));
        }
    }

    #[test]
    fn short_gaps_keep_it_and_long_ones_end_it() {
        let next_video_loads = Activity {
            buffering: true,
            picture: false,
            ..RUNNING
        };
        assert!(keep_awake(next_video_loads, true, Duration::from_secs(5)));
        assert!(!keep_awake(next_video_loads, true, STALL_GRACE));
    }

    fn video() -> NowPlaying {
        NowPlaying {
            id: "a".into(),
            title: "Title".into(),
            channel: "Channel".into(),
            art: None,
            duration: Some(100.0),
            position: 10.0,
            playing: true,
            stalled: false,
            speed: 1.0,
            can_skip: true,
        }
    }

    #[test]
    fn normal_playback_reports_nothing() {
        let old = video();
        let new = NowPlaying {
            position: 15.2,
            duration: Some(100.2),
            ..video()
        };
        assert_eq!(
            change(Some(&old), Duration::from_secs(5), &new),
            Change::None
        );
    }

    #[test]
    fn the_playback_speed_counts() {
        let old = NowPlaying {
            speed: 2.0,
            ..video()
        };
        let new = NowPlaying {
            position: 20.0,
            ..old.clone()
        };
        let elapsed = Duration::from_secs(5);
        assert_eq!(change(Some(&old), elapsed, &new), Change::None);
    }

    #[test]
    fn seeks_report_the_position() {
        let new = NowPlaying {
            position: 50.0,
            ..video()
        };
        assert_eq!(
            change(Some(&video()), Duration::ZERO, &new),
            Change::Position
        );
        // Time does not pass while paused.
        let paused = NowPlaying {
            playing: false,
            ..video()
        };
        let minute = Duration::from_secs(60);
        assert_eq!(change(Some(&paused), minute, &paused), Change::None);
    }

    #[test]
    fn everything_else_reports_the_details() {
        assert_eq!(change(None, Duration::ZERO, &video()), Change::Details);
        let changed = [
            NowPlaying {
                id: "b".into(),
                ..video()
            },
            NowPlaying {
                art: Some("a.png".into()),
                ..video()
            },
            NowPlaying {
                playing: false,
                ..video()
            },
            NowPlaying {
                stalled: true,
                ..video()
            },
            NowPlaying {
                duration: None,
                ..video()
            },
            NowPlaying {
                can_skip: false,
                ..video()
            },
        ];
        for new in changed {
            let result = change(Some(&video()), Duration::ZERO, &new);
            assert_eq!(result, Change::Details, "{new:?}");
        }
    }

    #[test]
    fn the_position_stops_at_the_end() {
        assert_eq!(video().position_after(Duration::from_secs(500)), 100.0);
        let live = NowPlaying {
            duration: None,
            ..video()
        };
        assert_eq!(live.position_after(Duration::from_secs(500)), 510.0);
    }

    #[test]
    fn play_and_pause_do_nothing_when_already_done() {
        assert!(MediaCommand::Play.toggles(false));
        assert!(!MediaCommand::Play.toggles(true));
        assert!(MediaCommand::Pause.toggles(true));
        assert!(!MediaCommand::Pause.toggles(false));
        assert!(MediaCommand::Toggle.toggles(true));
        assert!(!MediaCommand::Next.toggles(true));
    }

    #[test]
    fn seeks_stay_within_the_video() {
        let end = Some(100.0);
        assert_eq!(
            MediaCommand::SeekTo(40.0).seek_target(10.0, end),
            Some(40.0)
        );
        assert_eq!(
            MediaCommand::SeekBy(-20.0).seek_target(10.0, end),
            Some(0.0)
        );
        assert_eq!(
            MediaCommand::SeekBy(95.0).seek_target(10.0, end),
            Some(100.0)
        );
        assert_eq!(MediaCommand::SeekTo(f64::NAN).seek_target(10.0, end), None);
        assert_eq!(MediaCommand::SeekTo(40.0).seek_target(10.0, None), None);
        assert_eq!(MediaCommand::Next.seek_target(10.0, end), None);
    }
}
