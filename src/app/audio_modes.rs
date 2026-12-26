//! Shuffle and repeat: what they do to the queue, and their buttons.

use super::audio_view::AudioUiState;
use crate::audio::AudioTrack;
use crate::audio::queue::{Repeat, shuffle_after, step_index};
use crate::*;

fn random_below(n: usize) -> usize {
    let mut bytes = [0u8; 8];
    // Without randomness the order just stays as it is.
    if getrandom::fill(&mut bytes).is_err() {
        return n - 1;
    }
    (u64::from_le_bytes(bytes) % n as u64) as usize
}

impl AudioUiState {
    fn current_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.queue.iter().position(|t| t.id == selected.id)
    }

    /// Returns `(current_1_based, total)` inside the active audio queue, if present.
    pub(crate) fn queue_position(&self) -> Option<(usize, usize)> {
        Some((self.current_index()? + 1, self.queue.len()))
    }

    pub(crate) fn adjacent_track(&self, delta: isize) -> Option<AudioTrack> {
        let next = step_index(
            self.current_index()?,
            self.queue.len(),
            delta,
            self.repeat != Repeat::Off,
        )?;
        self.queue.get(next).cloned()
    }

    /// Whether the ended track plays again instead of another one.
    pub(crate) fn restarts_at_end(&self) -> bool {
        match self.repeat {
            Repeat::One => true,
            Repeat::All => self.queue.len() <= 1,
            Repeat::Off => false,
        }
    }

    /// Brings a newly chosen queue into the order the shuffle mode asks for.
    pub(crate) fn order_new_queue(&mut self) {
        self.unshuffled.clear();
        if let Some(current) = self.current_index().filter(|_| self.shuffle) {
            self.unshuffled = self.queue.clone();
            shuffle_after(&mut self.queue, current, random_below);
        }
    }

    pub(crate) fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        if self.shuffle {
            self.order_new_queue();
        } else if !self.unshuffled.is_empty() {
            self.queue = std::mem::take(&mut self.unshuffled);
        }
    }
}

impl NosTubeApp {
    pub(crate) fn audio_shuffle_button(&self, active: u32, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let on = self.audio.shuffle;
        let tip = if on {
            "audio.shuffle_off"
        } else {
            "audio.shuffle_on"
        };
        mode_button(
            "audio-shuffle-btn",
            icons::Icon::Shuffle,
            on.then_some(active),
            tr(lang, tip).into(),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.audio.toggle_shuffle();
            cx.notify();
        }))
        .into_any_element()
    }

    pub(crate) fn audio_repeat_button(&self, active: u32, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let repeat = self.audio.repeat;
        let (icon, tip) = match repeat {
            Repeat::Off => (icons::Icon::Repeat, "audio.repeat_all"),
            Repeat::All => (icons::Icon::Repeat, "audio.repeat_one"),
            Repeat::One => (icons::Icon::Repeat1, "audio.repeat_off"),
        };
        mode_button(
            "audio-repeat-btn",
            icon,
            (repeat != Repeat::Off).then_some(active),
            tr(lang, tip).into(),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.audio.repeat = this.audio.repeat.cycle();
            cx.notify();
        }))
        .into_any_element()
    }
}

/// Coloured and with a dot below while the mode is on.
fn mode_button(
    id: &'static str,
    icon: icons::Icon,
    active: Option<u32>,
    tip: SharedString,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .size(px(32.0))
        .flex_shrink_0()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(active.map_or(rgba(0xffffffaa), rgb))
        .hover(|s| s.bg(rgba(0xffffff1a)))
        .tooltip(move |_, cx| NosTubeApp::tooltip_view(tip.clone(), cx))
        .child(icons::icon(icon, 16.0))
        .children(active.map(|color| {
            div()
                .absolute()
                .bottom(px(1.0))
                .left(px(14.0))
                .size(px(4.0))
                .rounded_full()
                .bg(rgb(color))
        }))
}
