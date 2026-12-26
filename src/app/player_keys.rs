//! Keys that move within the playing video. They follow YouTube and the nostube web app.

use crate::*;

const ARROW_SECS: f64 = 5.0;
const JUMP_SECS: f64 = 10.0;
/// A chapter that only just started counts as the current one: "back" goes to the one before.
const CHAPTER_RESTART_SECS: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum PlayerKey {
    SeekBy(f64),
    /// Part of the whole duration, from 0 to 1.
    SeekToPart(f64),
    Speed {
        faster: bool,
    },
    /// A single picture, only while paused.
    Frame {
        forward: bool,
    },
}

/// `<`, `>`, `,` and `.` are on different keys depending on the layout, so the typed
/// character decides.
fn player_key(key: &str, key_char: Option<&str>) -> Option<PlayerKey> {
    Some(match key {
        "left" => PlayerKey::SeekBy(-ARROW_SECS),
        "right" => PlayerKey::SeekBy(ARROW_SECS),
        "j" => PlayerKey::SeekBy(-JUMP_SECS),
        "l" => PlayerKey::SeekBy(JUMP_SECS),
        "home" => PlayerKey::SeekToPart(0.0),
        "end" => PlayerKey::SeekToPart(1.0),
        _ => match key_char.unwrap_or(key) {
            "<" => PlayerKey::Speed { faster: false },
            ">" => PlayerKey::Speed { faster: true },
            "," => PlayerKey::Frame { forward: false },
            "." => PlayerKey::Frame { forward: true },
            typed => {
                let digit: u8 = typed.parse().ok().filter(|digit| *digit <= 9)?;
                PlayerKey::SeekToPart(f64::from(digit) / 10.0)
            }
        },
    })
}

/// The next slower or faster step; at either end the speed stays.
fn stepped_speed(current: f64, faster: bool) -> f64 {
    let steps = SPEED_STEPS.iter().copied();
    if faster {
        steps
            .filter(|step| *step > current + 0.01)
            .min_by(f64::total_cmp)
    } else {
        steps
            .filter(|step| *step < current - 0.01)
            .max_by(f64::total_cmp)
    }
    .unwrap_or(current)
}

/// Where the next or previous chapter starts. Before the first chapter is the video's start.
fn chapter_target(starts: &[f64], position: f64, forward: bool) -> Option<f64> {
    if starts.is_empty() {
        return None;
    }
    if forward {
        starts.iter().copied().find(|start| *start > position + 0.5)
    } else {
        let before = |start: &f64| *start < position - CHAPTER_RESTART_SECS;
        Some(starts.iter().copied().rfind(before).unwrap_or(0.0))
    }
}

/// Option+arrow on macOS and Ctrl+arrow elsewhere. Returns whether it goes forward.
pub(super) fn chapter_key(key: &str, mods: &gpui::Modifiers, mac: bool) -> Option<bool> {
    let held = if mac {
        mods.alt && !mods.control
    } else {
        mods.control && !mods.alt
    };
    if !held || mods.platform || mods.shift {
        return None;
    }
    match key {
        "left" => Some(false),
        "right" => Some(true),
        _ => None,
    }
}

impl NosTubeApp {
    /// Returns whether the key was meant for the playing video.
    pub(super) fn control_video_with_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = player_key(key, key_char) else {
            return false;
        };
        if (self.selected_video.is_none() && self.audio.selected.is_none()) || self.is_live_mode() {
            return true;
        }
        match action {
            PlayerKey::SeekBy(secs) => self.player.seek_relative(secs),
            PlayerKey::SeekToPart(part) => {
                if self.playback.duration > 0.0 {
                    self.seek_to(part * self.playback.duration);
                }
            }
            PlayerKey::Speed { faster } => {
                self.playback.speed = stepped_speed(self.playback.speed, faster);
                self.player.set_speed(self.playback.speed);
            }
            PlayerKey::Frame { forward } => {
                if self.playback.paused {
                    self.player.step_frame(forward);
                }
            }
        }
        self.note_user_activity();
        cx.notify();
        true
    }

    pub(super) fn seek_to_chapter(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(video) = self
            .selected_video
            .as_ref()
            .filter(|_| !self.is_live_mode())
        else {
            return;
        };
        let starts: Vec<f64> =
            parse_video_chapters(&video.description, Some(self.playback.duration))
                .into_iter()
                .map(|(secs, _)| secs as f64)
                .collect();
        if let Some(target) = chapter_target(&starts, self.playback.position, forward) {
            self.seek_to(target);
            self.note_user_activity();
            cx.notify();
        }
    }

    fn seek_to(&mut self, secs: f64) {
        self.player.seek_absolute(secs);
        self.playback.position = secs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_seek_like_on_youtube() {
        assert_eq!(player_key("left", None), Some(PlayerKey::SeekBy(-5.0)));
        assert_eq!(player_key("l", Some("l")), Some(PlayerKey::SeekBy(10.0)));
        assert_eq!(player_key("0", Some("0")), Some(PlayerKey::SeekToPart(0.0)));
        assert_eq!(player_key("9", None), Some(PlayerKey::SeekToPart(0.9)));
        assert_eq!(player_key("end", None), Some(PlayerKey::SeekToPart(1.0)));
        assert_eq!(player_key("x", Some("x")), None);
        assert_eq!(player_key("f11", None), None);
    }

    #[test]
    fn symbols_are_found_on_every_layout() {
        let faster = Some(PlayerKey::Speed { faster: true });
        // US: Shift and the period key. German: Shift and the key next to Y.
        assert_eq!(player_key(".", Some(">")), faster);
        assert_eq!(player_key("<", Some(">")), faster);
        assert_eq!(
            player_key(".", Some(".")),
            Some(PlayerKey::Frame { forward: true })
        );
        // German: Shift and the comma key types a semicolon.
        assert_eq!(player_key(",", Some(";")), None);
    }

    #[test]
    fn speed_moves_one_step_and_stops_at_the_ends() {
        assert_eq!(stepped_speed(1.0, true), 1.25);
        assert_eq!(stepped_speed(1.0, false), 0.5);
        assert_eq!(stepped_speed(2.0, true), 2.0);
        assert_eq!(stepped_speed(0.5, false), 0.5);
        assert_eq!(stepped_speed(1.1, true), 1.25);
    }

    #[test]
    fn chapters_are_reached_in_both_directions() {
        let starts = [0.0, 60.0, 120.0];
        assert_eq!(chapter_target(&starts, 10.0, true), Some(60.0));
        assert_eq!(chapter_target(&starts, 130.0, true), None);
        assert_eq!(chapter_target(&starts, 90.0, false), Some(60.0));
        assert_eq!(chapter_target(&starts, 60.5, false), Some(0.0));
        assert_eq!(chapter_target(&[30.0], 20.0, false), Some(0.0));
        assert_eq!(chapter_target(&[], 20.0, false), None);
    }

    #[test]
    fn chapter_keys_follow_the_platform() {
        let alt = gpui::Modifiers::alt();
        let control = gpui::Modifiers::control();
        assert_eq!(chapter_key("right", &alt, true), Some(true));
        assert_eq!(chapter_key("left", &control, false), Some(false));
        assert_eq!(chapter_key("left", &control, true), None);
        assert_eq!(chapter_key("left", &alt, false), None);
        assert_eq!(chapter_key("up", &alt, true), None);
    }
}
