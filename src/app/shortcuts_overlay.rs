//! Overview of all keyboard shortcuts, opened with `?`.

use crate::accent;
use crate::i18n::shortcuts::tr;
use crate::*;

/// Keys separated by spaces, and the text that explains them.
type Shortcut = (&'static str, &'static str);

const FULLSCREEN: &str = if cfg!(target_os = "macos") {
    "f f11 ctrl+cmd+f"
} else {
    "f f11"
};

const CHAPTER: &str = if cfg!(target_os = "macos") {
    "alt+← alt+→"
} else {
    "mod+← mod+→"
};

/// Must match `handle_key_down` and the key bindings in `main`.
const GROUPS: [(&str, &[Shortcut]); 4] = [
    (
        "group.playback",
        &[
            ("space k", "play_pause"),
            ("← →", "seek"),
            ("j l", "seek_long"),
            ("0–9", "seek_part"),
            ("home end", "start_end"),
            (CHAPTER, "chapter"),
            ("< >", "speed"),
            (", .", "frame"),
            ("↑ ↓", "volume"),
            ("↑ ↓", "short"),
            ("n p", "next_previous"),
            ("m", "mute"),
            ("c", "subtitles"),
        ],
    ),
    (
        "group.view",
        &[
            (FULLSCREEN, "fullscreen"),
            ("mod+shift+m", "mini_player"),
            ("t", "keep_on_top"),
            ("i mod+i", "info"),
            ("d", "discussion"),
        ],
    ),
    (
        "group.navigation",
        &[
            ("← → ↑ ↓", "select_card"),
            ("enter", "open_card"),
            ("pageup pagedown", "page"),
            ("home end", "start_end"),
            ("/ mod+f", "search"),
            ("g mod+g", "gallery"),
            ("esc", "back"),
        ],
    ),
    (
        "group.app",
        &[
            ("mod+v", "paste"),
            ("mod+r", "refresh"),
            ("mod+enter", "send"),
            ("s mod+,", "settings"),
            ("mod+w", "close_window"),
            ("mod+q", "quit"),
            ("?", "help"),
        ],
    ),
];

/// What is printed on the key: `mod+f` becomes `⌘F` on macOS and `Ctrl+F` elsewhere.
fn key_label(keys: &str, mac: bool, lang: Language) -> String {
    let parts: Vec<String> = keys
        .split('+')
        .map(|key| match key {
            "mod" | "cmd" if mac => "⌘".to_string(),
            "shift" if mac => "⇧".to_string(),
            "shift" => "Shift".to_string(),
            "ctrl" if mac => "⌃".to_string(),
            "alt" if mac => "⌥".to_string(),
            "esc" => "Esc".to_string(),
            "mod" | "space" | "enter" | "pageup" | "pagedown" | "home" | "end" => {
                let name = match key {
                    "mod" => "key.mod",
                    "space" => "key.space",
                    "enter" => "key.enter",
                    "pageup" => "key.pageup",
                    "pagedown" => "key.pagedown",
                    "home" => "key.home",
                    _ => "key.end",
                };
                tr(lang, name).to_string()
            }
            key => key.to_uppercase(),
        })
        .collect();
    parts.join(if mac { "" } else { "+" })
}

/// Whether the key types a question mark. Where that key is depends on the layout.
pub(super) fn is_question_mark(key: &str, key_char: Option<&str>) -> bool {
    key_char.unwrap_or(key) == "?"
}

impl NosTubeApp {
    pub(crate) fn toggle_shortcuts_overlay(&mut self, cx: &mut Context<Self>) {
        self.shortcuts_open = !self.shortcuts_open;
        cx.notify();
    }

    pub(crate) fn render_shortcuts_overlay(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let key_cap = |keys: &str| {
            div()
                .flex_shrink_0()
                .px_1p5()
                .py_0p5()
                .rounded_md()
                .bg(rgb(BG_BUTTON))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(TEXT_PRIMARY))
                .child(key_label(keys, cfg!(target_os = "macos"), lang))
        };
        let group = |(title, shortcuts): &(&'static str, &'static [Shortcut])| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(accent::text()))
                        .child(tr(lang, title)),
                )
                .children(shortcuts.iter().map(|(keys, text)| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr(lang, text)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .gap_1()
                                .children(keys.split(' ').map(key_cap)),
                        )
                }))
        };
        let columns = GROUPS.chunks(2).map(|groups| {
            div()
                .flex()
                .flex_col()
                .gap_5()
                .w(px(340.0))
                .children(groups.iter().map(group))
        });

        div()
            .id("shortcuts-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_5()
            .bg(rgba(0x000000c4))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.shortcuts_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("shortcuts-card")
                    .max_w_full()
                    .max_h_full()
                    .overflow_y_scroll()
                    .p_5()
                    .rounded_2xl()
                    .bg(rgb(BG_ELEVATED))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(tr(lang, "title")),
                            )
                            .child(
                                div()
                                    .id("shortcuts-close-btn")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                    .cursor_pointer()
                                    .text_color(rgb(TEXT_MUTED))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_shortcuts_overlay(cx);
                                    }))
                                    .child(icons::icon(icons::Icon::X, 14.0)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .flex_wrap()
                            .items_start()
                            .gap_8()
                            .children(columns),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::shortcuts::keys;

    #[test]
    fn question_mark_is_found_on_every_layout() {
        // US on Linux, German on macOS, and platforms that name the typed key.
        assert!(is_question_mark("/", Some("?")));
        assert!(is_question_mark("ß", Some("?")));
        assert!(is_question_mark("?", None));
        assert!(!is_question_mark("/", Some("/")));
        assert!(!is_question_mark("ß", Some("ß")));
    }

    #[test]
    fn keys_are_named_like_on_the_keyboard() {
        assert_eq!(key_label("mod+f", true, Language::De), "⌘F");
        assert_eq!(key_label("mod+shift+m", true, Language::De), "⌘⇧M");
        assert_eq!(
            key_label("mod+shift+m", false, Language::En),
            "Ctrl+Shift+M"
        );
        assert_eq!(key_label("mod+f", false, Language::De), "Strg+F");
        assert_eq!(key_label("mod+enter", false, Language::En), "Ctrl+Enter");
        assert_eq!(key_label("ctrl+cmd+f", true, Language::En), "⌃⌘F");
        assert_eq!(key_label("space", true, Language::De), "Leertaste");
        assert_eq!(key_label("alt+←", true, Language::De), "⌥←");
        assert_eq!(key_label("mod+←", false, Language::De), "Strg+←");
        assert_eq!(key_label("f11", false, Language::En), "F11");
    }

    #[test]
    fn every_text_is_translated() {
        for (title, shortcuts) in GROUPS {
            assert!(keys().contains(&title), "{title}");
            for (_, text) in shortcuts {
                assert!(keys().contains(text), "{text}");
            }
        }
    }
}
