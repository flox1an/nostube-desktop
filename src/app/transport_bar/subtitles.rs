use crate::*;

pub(crate) fn format_subtitle_label(raw_lang: &str, idx: usize) -> String {
    let trimmed = raw_lang.trim();
    if trimmed.is_empty() {
        return format!("Track {}", idx + 1);
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "de" | "deu" | "ger" => "Deutsch (DE)".to_string(),
        "en" | "eng" => "English (EN)".to_string(),
        "fr" | "fra" | "fre" => "Français (FR)".to_string(),
        "es" | "spa" => "Español (ES)".to_string(),
        "it" | "ita" => "Italiano (IT)".to_string(),
        "pt" | "por" => "Português (PT)".to_string(),
        "nl" | "nld" | "dut" => "Nederlands (NL)".to_string(),
        "ja" | "jpn" => "日本語 (JA)".to_string(),
        "zh" | "zho" | "chi" => "中文 (ZH)".to_string(),
        _ if trimmed.len() <= 3 => trimmed.to_ascii_uppercase(),
        _ => trimmed.to_string(),
    }
}

impl NosTubeApp {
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
            .map(|(idx, (track_lang, _))| (idx, format_subtitle_label(track_lang, idx)))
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
                        cx.listener(|this, _, _, cx| {
                            this.player.select_subtitle(None);
                            this.playback.sub_visible = false;
                            this.playback.selected_sub_index = None;
                            this.subtitle_menu_open = false;
                            this.note_user_activity();
                            cx.notify();
                        }),
                    ));
                    for (idx, label) in tracks {
                        let is_sel = sub_active && selected_idx == Some(idx);
                        items.push(crate::components::popup_menu_item(
                            ("subtitle-opt", idx),
                            label,
                            is_sel,
                            cx.listener(move |this, _, _, cx| {
                                this.player.select_subtitle(Some(idx));
                                this.playback.sub_visible = true;
                                this.playback.selected_sub_index = Some(idx);
                                this.subtitle_menu_open = false;
                                this.note_user_activity();
                                cx.notify();
                            }),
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
                            rgba(0x8b5cf628)
                        } else {
                            rgb(BG_BUTTON)
                        })
                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                        .border_1()
                        .border_color(if sub_active || menu_open {
                            rgba(0x8b5cf666)
                        } else {
                            rgb(BORDER_SUBTLE)
                        })
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if sub_active || menu_open {
                            rgb(ACCENT_VIOLET_TEXT)
                        } else {
                            rgb(TEXT_SECONDARY)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.subtitle_menu_open = !this.subtitle_menu_open;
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
    fn format_subtitle_label_maps_known_codes_and_fallbacks() {
        assert_eq!(format_subtitle_label("de", 0), "Deutsch (DE)");
        assert_eq!(format_subtitle_label("ENG", 1), "English (EN)");
        assert_eq!(format_subtitle_label("sv", 2), "SV");
        assert_eq!(format_subtitle_label("  ", 0), "Track 1");
        assert_eq!(
            format_subtitle_label("Portuguese (Brazil)", 0),
            "Portuguese (Brazil)"
        );
    }
}
