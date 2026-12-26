//! Audio track picker in the transport bar when a stream or local file offers multiple audio
//! tracks (e.g. multilingual MKVs or HLS streams).

use crate::accent;
use crate::mpv_player::TrackInfo;
use crate::*;

/// Menu label for an mpv audio track: localized language name, track title, or numbered fallback.
fn audio_track_label(lang: Language, track: &TrackInfo, idx: usize) -> String {
    let language = track
        .lang
        .as_deref()
        .map(|code| i18n::language_name(lang, code).unwrap_or_else(|| code.to_owned()));
    match (language, track.title.as_deref()) {
        (Some(l), Some(t)) if !t.eq_ignore_ascii_case(&l) => format!("{l} · {t}"),
        (Some(l), _) => l,
        (None, Some(t)) => t.to_owned(),
        (None, None) => tf(lang, "transport.audio_track", &[&(idx + 1).to_string()]),
    }
}

impl NosTubeApp {
    fn select_audio_track(&mut self, track_id: i64, cx: &mut Context<Self>) {
        self.audio_menu_open = false;
        self.player.select_audio_track(track_id);
        self.note_user_activity();
        cx.notify();
    }

    pub(super) fn render_audio_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tracks = &self.playback.audio_tracks;
        if tracks.len() < 2 {
            return None;
        }
        let lang = self.settings.language;
        let menu_open = self.audio_menu_open;
        let tip: SharedString = tr(lang, "transport.audio").into();

        let items: Vec<AnyElement> = tracks
            .iter()
            .enumerate()
            .map(|(idx, track)| {
                let id = track.id;
                let label = audio_track_label(lang, track, idx);
                crate::components::popup_menu_item(
                    ("audio-track-opt", idx),
                    label,
                    track.selected,
                    cx.listener(move |this, _, _, cx| {
                        this.select_audio_track(id, cx);
                    }),
                )
            })
            .collect();

        Some(
            div()
                .relative()
                .flex_shrink_0()
                .when(menu_open, |el| {
                    el.child(crate::components::popup_menu(
                        "audio-picker-menu",
                        crate::components::MenuPlacement::AboveRight,
                        160.0,
                        None,
                        items,
                    ))
                })
                .child(
                    div()
                        .id("audio-track-btn")
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(if menu_open {
                            rgba(accent::tint(0x28))
                        } else {
                            rgb(BG_BUTTON)
                        })
                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                        .border_1()
                        .border_color(if menu_open {
                            rgba(accent::tint(0x66))
                        } else {
                            rgb(BORDER_SUBTLE)
                        })
                        .cursor_pointer()
                        .text_xs()
                        .text_color(if menu_open {
                            rgb(accent::text())
                        } else {
                            rgb(TEXT_SECONDARY)
                        })
                        .tooltip(move |_, cx| Self::tooltip_view(tip.clone(), cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.audio_menu_open = !this.audio_menu_open;
                            this.subtitle_menu_open = false;
                            this.quality_menu_open = false;
                            this.note_user_activity();
                            cx.notify();
                        }))
                        .child(icons::icon(icons::Icon::Volume2, 13.0)),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(lang: Option<&str>, title: Option<&str>) -> TrackInfo {
        TrackInfo {
            id: 1,
            lang: lang.map(str::to_owned),
            title: title.map(str::to_owned),
            codec: Some("aac".to_owned()),
            selected: false,
            width: None,
            height: None,
        }
    }

    #[test]
    fn audio_track_label_formats_language_title_and_fallback() {
        let labeled = audio_track_label(Language::En, &track(Some("en"), Some("Stereo")), 0);
        assert!(labeled.contains("Stereo"));
        assert_eq!(
            audio_track_label(Language::En, &track(None, Some("Commentary")), 1),
            "Commentary"
        );
        assert_eq!(
            audio_track_label(Language::En, &track(None, None), 2),
            "Audio 3"
        );
    }
}
