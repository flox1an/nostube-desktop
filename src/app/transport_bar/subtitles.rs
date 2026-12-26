use crate::accent;
use crate::*;

/// Menu label of a `(url, language tag)` track: the language name, else the tag as given.
fn subtitle_label(lang: Language, (_, track_lang): &(String, String), idx: usize) -> String {
    let tag = track_lang.trim();
    if tag.is_empty() {
        return tf(lang, "transport.subtitle_track", &[&(idx + 1).to_string()]);
    }
    i18n::language_name(lang, tag).unwrap_or_else(|| tag.to_string())
}

/// The track to switch to, `None` for off. Turning on returns to the last track.
fn toggled_subtitle(visible: bool, selected: Option<usize>) -> Option<usize> {
    if visible && selected.is_some() {
        None
    } else {
        Some(selected.unwrap_or(0))
    }
}

impl NosTubeApp {
    pub(crate) fn toggle_subtitles(&mut self, cx: &mut Context<Self>) {
        if self.playback.has_subtitles {
            let state = &self.playback;
            let track = toggled_subtitle(state.sub_visible, state.selected_sub_index);
            self.select_subtitle(track, cx);
        } else {
            self.note_user_activity();
            self.set_notice(tr(self.settings.language, "notice.no_subtitles"), cx);
        }
    }

    fn select_subtitle(&mut self, track: Option<usize>, cx: &mut Context<Self>) {
        self.player.select_subtitle(track);
        self.playback.sub_visible = track.is_some();
        // "Off" keeps the track for the next time.
        if track.is_some() {
            self.playback.selected_sub_index = track;
        }
        self.subtitle_menu_open = false;
        self.note_user_activity();
        cx.notify();
    }

    pub(super) fn render_subtitle_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let video = self.selected_video.as_ref()?;
        if video.text_tracks.is_empty() {
            return None;
        }
        let lang = self.settings.language;
        let state = &self.playback;
        let tracks: Vec<(usize, String)> = video
            .text_tracks
            .iter()
            .enumerate()
            .map(|(idx, track)| (idx, subtitle_label(lang, track, idx)))
            .collect();
        let sub_active = state.sub_visible && state.selected_sub_index.is_some();
        let menu_open = self.subtitle_menu_open;
        let selected_idx = state.selected_sub_index;
        let off_active = !sub_active;

        Some(
            div()
                .relative()
                .flex_shrink_0()
                .when(menu_open, |el| {
                    let mut items = Vec::with_capacity(tracks.len() + 1);
                    items.push(crate::components::popup_menu_item(
                        "subtitle-opt-off",
                        tr(lang, "transport.subtitles_off"),
                        off_active,
                        cx.listener(|this, _, _, cx| this.select_subtitle(None, cx)),
                    ));
                    for (idx, label) in tracks {
                        let is_sel = sub_active && selected_idx == Some(idx);
                        items.push(crate::components::popup_menu_item(
                            ("subtitle-opt", idx),
                            label,
                            is_sel,
                            cx.listener(move |this, _, _, cx| this.select_subtitle(Some(idx), cx)),
                        ));
                    }
                    el.child(crate::components::popup_menu(
                        "subtitle-picker-menu",
                        crate::components::MenuPlacement::AboveRight,
                        140.0,
                        None,
                        items,
                    ))
                })
                .child(
                    div()
                        .id("cc-btn")
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(if sub_active || menu_open {
                            rgba(accent::tint(0x28))
                        } else {
                            rgb(BG_BUTTON)
                        })
                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                        .border_1()
                        .border_color(if sub_active || menu_open {
                            rgba(accent::tint(0x66))
                        } else {
                            rgb(BORDER_SUBTLE)
                        })
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if sub_active || menu_open {
                            rgb(accent::text())
                        } else {
                            rgb(TEXT_SECONDARY)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.subtitle_menu_open = !this.subtitle_menu_open;
                            this.quality_menu_open = false;
                            this.audio_menu_open = false;
                            this.note_user_activity();
                            cx.notify();
                        }))
                        .child(tr(lang, "transport.cc")),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitles_return_to_the_last_track() {
        assert_eq!(toggled_subtitle(true, Some(2)), None);
        assert_eq!(toggled_subtitle(false, Some(2)), Some(2));
        assert_eq!(toggled_subtitle(false, None), Some(0));
        assert_eq!(toggled_subtitle(true, None), Some(0));
    }

    #[test]
    fn subtitle_label_shows_the_language_and_never_the_url() {
        let label = |lang, tag: &str| {
            let track = ("https://cdn.example/subs.vtt".to_string(), tag.to_string());
            subtitle_label(lang, &track, 1)
        };
        assert_eq!(label(Language::De, "en"), "Englisch");
        assert_eq!(label(Language::En, "de-AT"), "German (Austria)");
        assert_eq!(label(Language::En, "Director's cut"), "Director's cut");
        assert_eq!(label(Language::De, "  "), "Untertitel 2");
    }
}
