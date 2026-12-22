mod accent_picker;
mod appearance_section;
mod cache_section;
mod filter_section;
mod general_and_network;
mod playback_section;

use crate::accent;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, FontWeight, KeyDownEvent, ScrollHandle, SharedString,
    Task, Window, div, prelude::*, px, rgb, rgba,
};

use crate::text_edit::{TextEditBuffer, TextInputOptions, TextKey, TextKeyOutcome};

use crate::i18n::tr;
use crate::settings::{AppSettings, BlossomEntry, RelayEntry};
use crate::ui_controls::{
    CARD_BORDER, CONTENT_PANEL_BG, DIVIDER, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
    platform_shortcut, sidebar_bg, sidebar_nav_item,
};
use crate::{CloseWindow, NosTubeApp};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsTab {
    General,
    Appearance,
    Playback,
    ContentFilter,
    Cache,
    Account,
    Relays,
    Blossom,
    LocalRelay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GeneralInputField {
    SearchService,
    ImageProxy,
}

pub(crate) struct SettingsWindow {
    pub(super) main_app: Entity<NosTubeApp>,
    pub(super) focus_handle: FocusHandle,
    pub(super) tab: SettingsTab,
    pub(super) advanced_expanded: bool,
    pub(super) input_active: bool,
    pub(super) general_field: GeneralInputField,
    pub(super) search_service_input: TextEditBuffer,
    pub(super) image_proxy_input: TextEditBuffer,
    pub(super) relay_input: TextEditBuffer,
    pub(super) blossom_input: TextEditBuffer,
    pub(super) preset_input: TextEditBuffer,
    accent_picker: accent_picker::AccentPicker,
    /// Caret blink phase last rendered; the blink task re-renders when it flips.
    caret_phase: bool,
    _caret_task: Option<Task<()>>,
    pub(super) input_error: Option<String>,
    pub(super) scroll_handle: ScrollHandle,
    pub(super) relay_stats: Option<crate::local_relay::RelayStats>,
    pub(super) relay_stats_loading: bool,
    /// Last measured media-cache usage; measured on a background thread because it
    /// walks the whole cache tree.
    pub(super) cache_stats: Option<crate::media_cache::CacheStats>,
    cache_stats_at: Option<std::time::Instant>,
    cache_stats_loading: bool,
    /// A forced refresh arrived while a measurement was running: measure again after it.
    cache_stats_rerun: bool,
}

impl SettingsWindow {
    pub(crate) fn new(
        main_app: Entity<NosTubeApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let mut preset_input = TextEditBuffer::new();
        let mut search_service_input = TextEditBuffer::new();
        let mut image_proxy_input = TextEditBuffer::new();
        {
            let settings = &main_app.read(cx).settings;
            preset_input.set_text(settings.preset_pubkey.as_deref().unwrap_or_default());
            search_service_input.set_text(&settings.search_service_url);
            image_proxy_input.set_text(&settings.image_proxy_url);
        }
        let accent_picker = accent_picker::AccentPicker::new(main_app.read(cx).settings.accent());
        if main_app.read(cx).community.available_presets.is_empty() {
            main_app.update(cx, |app, cx| {
                app.load_moderation_presets(cx);
            });
        }
        cx.observe(&main_app, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            main_app,
            focus_handle,
            tab: SettingsTab::General,
            advanced_expanded: false,
            input_active: false,
            general_field: GeneralInputField::SearchService,
            search_service_input,
            image_proxy_input,
            relay_input: TextEditBuffer::new(),
            blossom_input: TextEditBuffer::new(),
            preset_input,
            accent_picker,
            caret_phase: false,
            _caret_task: None,
            input_error: None,
            scroll_handle: ScrollHandle::new(),
            relay_stats: None,
            relay_stats_loading: false,
            cache_stats: None,
            cache_stats_at: None,
            cache_stats_loading: false,
            cache_stats_rerun: false,
        };
        this.refresh_relay_stats(cx);
        // Re-render while a text input is focused so its caret blinks.
        this._caret_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(40))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    let phase = crate::ui_controls::caret_visible();
                    if this.input_active && phase != this.caret_phase {
                        this.caret_phase = phase;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
        this
    }

    /// The text input on the current tab, if it has one.
    fn tab_input(&mut self) -> Option<&mut TextEditBuffer> {
        match self.tab {
            SettingsTab::General => Some(match self.general_field {
                GeneralInputField::SearchService => &mut self.search_service_input,
                GeneralInputField::ImageProxy => &mut self.image_proxy_input,
            }),
            SettingsTab::Relays => Some(&mut self.relay_input),
            SettingsTab::Blossom => Some(&mut self.blossom_input),
            SettingsTab::ContentFilter => Some(&mut self.preset_input),
            SettingsTab::Appearance => Some(&mut self.accent_picker.input),
            _ => None,
        }
    }

    pub(super) fn save_search_service_url(&mut self, cx: &mut Context<Self>) {
        let lang = self.main_app.read(cx).settings.language;
        let raw = self.search_service_input.text.trim().trim_end_matches('/');
        let normalized = if raw.is_empty() {
            crate::nostr_feed::SEARCH_SERVICE_URL.to_string()
        } else if let Ok(parsed) = url::Url::parse(raw)
            && matches!(parsed.scheme(), "http" | "https")
            && parsed.has_host()
        {
            raw.to_string()
        } else {
            self.input_error = Some(tr(lang, "settings.general.invalid_url").to_string());
            cx.notify();
            return;
        };
        self.input_error = None;
        self.search_service_input.set_text(&normalized);
        self.main_app.update(cx, |app, cx| {
            app.apply_settings_change(false, cx, |s, _, _| {
                s.search_service_url = normalized.clone();
            });
        });
        cx.notify();
    }

    pub(super) fn save_image_proxy_url(&mut self, cx: &mut Context<Self>) {
        let lang = self.main_app.read(cx).settings.language;
        let raw = self.image_proxy_input.text.trim().trim_end_matches('/');
        let normalized = if raw.is_empty() {
            crate::nostr_feed::IMGPROXY_BASE_URL.to_string()
        } else if let Ok(parsed) = url::Url::parse(raw)
            && matches!(parsed.scheme(), "http" | "https")
            && parsed.has_host()
        {
            raw.to_string()
        } else {
            self.input_error = Some(tr(lang, "settings.general.invalid_url").to_string());
            cx.notify();
            return;
        };
        self.input_error = None;
        self.image_proxy_input.set_text(&normalized);
        self.main_app.update(cx, |app, cx| {
            app.apply_settings_change(false, cx, |s, _, _| {
                s.image_proxy_url = normalized.clone();
            });
        });
        cx.notify();
    }

    pub(super) fn refresh_relay_stats(&mut self, cx: &mut Context<Self>) {
        if self.relay_stats_loading {
            return;
        }
        self.relay_stats_loading = true;
        let runtime = self.main_app.read(cx).runtime.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = tx.send(crate::local_relay::stats().await);
        });
        cx.spawn(async move |this, cx| {
            let Ok(stats) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.relay_stats = stats;
                this.relay_stats_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// Re-measures media-cache usage in the background when the last value is older
    /// than a few seconds (or `force`). Safe to call from `render`: it never blocks.
    pub(super) fn refresh_cache_stats(&mut self, force: bool, cx: &mut Context<Self>) {
        const MAX_AGE: std::time::Duration = std::time::Duration::from_secs(3);
        if self.cache_stats_loading {
            self.cache_stats_rerun |= force;
            return;
        }
        let fresh = self.cache_stats_at.is_some_and(|at| at.elapsed() < MAX_AGE);
        if fresh && !force {
            return;
        }
        self.cache_stats_loading = true;
        let task = cx
            .background_executor()
            .spawn(async { crate::media_cache::MediaCache::global().stats() });
        cx.spawn(async move |this, cx| {
            let stats = task.await;
            let _ = this.update(cx, |this, cx| {
                this.cache_stats = Some(stats);
                this.cache_stats_at = Some(std::time::Instant::now());
                this.cache_stats_loading = false;
                if std::mem::take(&mut this.cache_stats_rerun) {
                    this.refresh_cache_stats(true, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn visible_tabs(&self) -> Vec<SettingsTab> {
        let mut tabs = vec![
            SettingsTab::General,
            SettingsTab::Appearance,
            SettingsTab::Playback,
            SettingsTab::ContentFilter,
            SettingsTab::Cache,
            SettingsTab::Account,
        ];
        if self.advanced_expanded {
            tabs.push(SettingsTab::Relays);
            tabs.push(SettingsTab::Blossom);
            tabs.push(SettingsTab::LocalRelay);
        }
        tabs
    }

    fn is_advanced_tab(tab: SettingsTab) -> bool {
        matches!(
            tab,
            SettingsTab::Relays | SettingsTab::Blossom | SettingsTab::LocalRelay
        )
    }

    pub(super) fn save_preset_input(&mut self, cx: &mut Context<Self>) {
        let lang = self.main_app.read(cx).settings.language;
        match AppSettings::parse_preset_pubkey(&self.preset_input.text, lang) {
            Ok(normalized) => {
                self.input_error = None;
                self.preset_input
                    .set_text(normalized.as_deref().unwrap_or_default());
                self.main_app.update(cx, |app, cx| {
                    app.select_moderation_preset(normalized.clone(), cx);
                });
                cx.notify();
            }
            Err(err) => {
                self.input_error = Some(err);
                cx.notify();
            }
        }
    }

    pub(super) fn add_relay_from_input(&mut self, cx: &mut Context<Self>) {
        let lang = self.main_app.read(cx).settings.language;
        let url = self.relay_input.text.trim().to_string();
        if !(url.starts_with("wss://") || url.starts_with("ws://")) {
            self.input_error = Some(tr(lang, "settings.relays.invalid_url").to_string());
            cx.notify();
            return;
        }
        let exists = self
            .main_app
            .read(cx)
            .settings
            .relays
            .iter()
            .any(|r| r.url.eq_ignore_ascii_case(&url));
        if exists {
            self.input_error = Some(tr(lang, "settings.relays.duplicate").to_string());
            cx.notify();
            return;
        }
        self.main_app.update(cx, |app, cx| {
            app.apply_settings_change(true, cx, |settings, _, _| {
                settings.relays.push(RelayEntry { url, enabled: true });
            });
        });
        self.relay_input.set_text("");
        self.input_error = None;
        cx.notify();
    }

    pub(super) fn add_blossom_from_input(&mut self, cx: &mut Context<Self>) {
        let lang = self.main_app.read(cx).settings.language;
        let url = self.blossom_input.text.trim().to_string();
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            self.input_error = Some(tr(lang, "settings.blossom.invalid_url").to_string());
            cx.notify();
            return;
        }
        let exists = self
            .main_app
            .read(cx)
            .settings
            .blossom_servers
            .iter()
            .any(|b| b.url.eq_ignore_ascii_case(&url));
        if exists {
            self.input_error = Some(tr(lang, "settings.blossom.duplicate").to_string());
            cx.notify();
            return;
        }
        self.main_app.update(cx, |app, cx| {
            app.apply_settings_change(true, cx, |settings, _, _| {
                settings
                    .blossom_servers
                    .push(BlossomEntry { url, enabled: true });
            });
        });
        self.blossom_input.set_text("");
        self.input_error = None;
        cx.notify();
    }

    /// Paste button: inserts the clipboard into the current tab's input and focuses it.
    pub(super) fn paste_into_input(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let text_key = TextKey {
            key: "v",
            cmd: true,
            clipboard: Some(text.trim()),
            ..TextKey::default()
        };
        let Some(input) = self.tab_input() else {
            return;
        };
        // The paste button replaces the field (Cmd/Ctrl+V inside it inserts at the caret).
        input.select_all();
        input.handle_key(&text_key, TextInputOptions::default());
        self.input_error = None;
        self.input_active = true;
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let cmd_or_ctrl = mods.platform || mods.control;

        if self.input_active && self.tab_input().is_some() {
            let clipboard = (cmd_or_ctrl && key == "v")
                .then(|| cx.read_from_clipboard().and_then(|item| item.text()))
                .flatten();
            let text_key = TextKey {
                key,
                key_char: event.keystroke.key_char.as_deref(),
                cmd: cmd_or_ctrl,
                shift: mods.shift,
                alt: mods.alt,
                clipboard: clipboard.as_deref(),
            };
            let Some(input) = self.tab_input() else {
                return;
            };
            match input.handle_key(&text_key, TextInputOptions::default()) {
                TextKeyOutcome::Submit => match self.tab {
                    SettingsTab::General => match self.general_field {
                        GeneralInputField::SearchService => self.save_search_service_url(cx),
                        GeneralInputField::ImageProxy => self.save_image_proxy_url(cx),
                    },
                    SettingsTab::Relays => self.add_relay_from_input(cx),
                    SettingsTab::Blossom => self.add_blossom_from_input(cx),
                    SettingsTab::ContentFilter => self.save_preset_input(cx),
                    SettingsTab::Appearance => self.submit_accent_input(cx),
                    _ => {}
                },
                TextKeyOutcome::Cancel => {
                    self.input_active = false;
                    cx.notify();
                }
                TextKeyOutcome::Edited => {
                    self.input_error = None;
                    if self.tab == SettingsTab::Appearance {
                        self.preview_accent_input(cx);
                    }
                    cx.notify();
                }
                TextKeyOutcome::Ignored => {}
            }
            return;
        }
        if key == "escape" && self.tab == SettingsTab::Appearance && self.accent_picker.open {
            self.accent_picker.open = false;
            cx.notify();
            return;
        }
        if key == "escape" {
            window.remove_window();
            return;
        }
        if !self.input_active {
            match key {
                "down" => {
                    let tabs = self.visible_tabs();
                    if let Some(pos) = tabs.iter().position(|&t| t == self.tab) {
                        if pos + 1 < tabs.len() {
                            self.tab = tabs[pos + 1];
                            self.input_error = None;
                            cx.notify();
                        } else if !self.advanced_expanded {
                            self.advanced_expanded = true;
                            self.tab = SettingsTab::Relays;
                            self.input_error = None;
                            cx.notify();
                        }
                    }
                }
                "up" => {
                    let tabs = self.visible_tabs();
                    if let Some(pos) = tabs.iter().position(|&t| t == self.tab)
                        && pos > 0
                    {
                        self.tab = tabs[pos - 1];
                        self.input_error = None;
                        cx.notify();
                    }
                }
                "left" if Self::is_advanced_tab(self.tab) => {
                    self.advanced_expanded = false;
                    self.tab = SettingsTab::Account;
                    self.input_error = None;
                    cx.notify();
                }
                _ => {}
            }
        }
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.main_app.read(cx).settings.clone();
        let lang = settings.language;
        window.set_window_title(tr(lang, "settings.window_title"));

        let active_relays = SharedString::from(settings.active_relays().len().to_string());
        let active_blossom =
            SharedString::from(settings.active_blossom_servers().len().to_string());

        let nav_item = |id: &'static str,
                        icon: &'static str,
                        label: &'static str,
                        badge: Option<SharedString>,
                        tab: SettingsTab,
                        active: bool,
                        cx: &mut Context<Self>| {
            sidebar_nav_item(
                id,
                icon,
                label,
                badge,
                active,
                cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    this.input_active = false;
                    this.input_error = None;
                    cx.notify();
                }),
            )
        };

        let content: AnyElement = match self.tab {
            SettingsTab::General => general_and_network::render_general(self, &settings, cx),
            SettingsTab::Appearance => appearance_section::render_appearance(self, &settings, cx),
            SettingsTab::Playback => playback_section::render_playback(self, &settings, cx),
            SettingsTab::ContentFilter => {
                filter_section::render_content_filter(self, &settings, cx)
            }
            SettingsTab::Cache => cache_section::render_cache(self, &settings, cx),
            SettingsTab::Account => general_and_network::render_account(self, &settings, cx),
            SettingsTab::Relays => general_and_network::render_relays(self, &settings, cx),
            SettingsTab::Blossom => general_and_network::render_blossom(self, &settings, cx),
            SettingsTab::LocalRelay => general_and_network::render_local_relay(self, &settings, cx),
        };

        let advanced_chevron = crate::icons::icon(
            if self.advanced_expanded {
                crate::icons::Icon::ChevronDown
            } else {
                crate::icons::Icon::ChevronRight
            },
            12.0,
        );
        let advanced_toggle = div()
            .id("settings-advanced-toggle")
            .w_full()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(7.0))
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_color(rgb(TEXT_SECONDARY))
            .hover(|s| s.bg(rgba(0xffffff0a)).text_color(rgb(TEXT_PRIMARY)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.advanced_expanded = !this.advanced_expanded;
                if !this.advanced_expanded && Self::is_advanced_tab(this.tab) {
                    this.tab = SettingsTab::Account;
                    this.input_active = false;
                    this.input_error = None;
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .text_color(rgb(TEXT_MUTED))
                    .child(advanced_chevron),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .child(tr(lang, "settings.tab.advanced")),
            );

        let mut nav_list = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(nav_item(
                "settings-tab-general",
                "⚙",
                tr(lang, "settings.tab.general"),
                None,
                SettingsTab::General,
                self.tab == SettingsTab::General,
                cx,
            ))
            .child(nav_item(
                "settings-tab-appearance",
                "◐",
                tr(lang, "settings.tab.appearance"),
                None,
                SettingsTab::Appearance,
                self.tab == SettingsTab::Appearance,
                cx,
            ))
            .child({
                let active = self.tab == SettingsTab::Playback;
                let mut row = div()
                    .id("settings-tab-playback")
                    .w_full()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(7.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tab = SettingsTab::Playback;
                        this.input_active = false;
                        this.input_error = None;
                        cx.notify();
                    }));
                if active {
                    row = row
                        .bg(rgba(accent::tint(0x26)))
                        .text_color(rgb(TEXT_PRIMARY))
                        .font_weight(FontWeight::SEMIBOLD);
                } else {
                    row = row
                        .text_color(rgb(TEXT_SECONDARY))
                        .font_weight(FontWeight::MEDIUM)
                        .hover(|s| s.bg(rgba(0xffffff0a)).text_color(rgb(TEXT_PRIMARY)));
                }
                row.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .text_color(rgb(if active { accent::text() } else { TEXT_MUTED }))
                        .child(crate::icons::icon(crate::icons::Icon::Play, 11.0)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.0))
                        .child(tr(lang, "settings.tab.playback")),
                )
            })
            .child(nav_item(
                "settings-tab-filter",
                "⊘",
                tr(lang, "settings.tab.content_filter"),
                None,
                SettingsTab::ContentFilter,
                self.tab == SettingsTab::ContentFilter,
                cx,
            ))
            .child(nav_item(
                "settings-tab-cache",
                "◫",
                tr(lang, "settings.tab.cache"),
                None,
                SettingsTab::Cache,
                self.tab == SettingsTab::Cache,
                cx,
            ))
            .child(nav_item(
                "settings-tab-account",
                "◉",
                tr(lang, "settings.tab.account"),
                None,
                SettingsTab::Account,
                self.tab == SettingsTab::Account,
                cx,
            ))
            .child(div().h(px(1.0)).mx_2().my_2().bg(rgba(DIVIDER)))
            .child(advanced_toggle);

        if self.advanced_expanded {
            nav_list = nav_list
                .child(div().pl_2().child(nav_item(
                    "settings-tab-relays",
                    "⇄",
                    tr(lang, "settings.tab.relays"),
                    Some(active_relays),
                    SettingsTab::Relays,
                    self.tab == SettingsTab::Relays,
                    cx,
                )))
                .child(div().pl_2().child(nav_item(
                    "settings-tab-blossom",
                    "✿",
                    tr(lang, "settings.tab.blossom"),
                    Some(active_blossom),
                    SettingsTab::Blossom,
                    self.tab == SettingsTab::Blossom,
                    cx,
                )))
                .child(div().pl_2().child(nav_item(
                    "settings-tab-local-relay",
                    "⌘",
                    tr(lang, "settings.tab.local_relay"),
                    None,
                    SettingsTab::LocalRelay,
                    self.tab == SettingsTab::LocalRelay,
                    cx,
                )));
        }

        let sidebar_footer = div()
            .px_2()
            .py_1()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .text_xs()
            .text_color(rgb(TEXT_MUTED))
            .child(tr(lang, "common.close"))
            .child(platform_shortcut("⌘W", "Ctrl+W"));

        let sidebar = div()
            .w(px(210.0))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .justify_between()
            .px_3()
            .pb_3();
        #[cfg(target_os = "macos")]
        let sidebar = sidebar.pt(px(38.0));
        #[cfg(not(target_os = "macos"))]
        let sidebar = sidebar.pt_4();
        let sidebar = sidebar.child(nav_list).child(sidebar_footer);

        let content_panel = div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .rounded(px(12.0))
            .bg(rgb(CONTENT_PANEL_BG))
            .border_1()
            .border_color(rgba(CARD_BORDER))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("settings-content-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .px_6()
                    .py_5()
                    .child(content),
            );

        let right_shell = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .p(px(8.0))
            .flex()
            .flex_col()
            .child(content_panel);

        div()
            .id("settings-window-root")
            .track_focus(&self.focus_handle)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_key_down(cx.listener(Self::handle_key_down))
            .flex()
            .flex_row()
            .size_full()
            .bg(sidebar_bg())
            .text_color(rgb(TEXT_PRIMARY))
            .child(sidebar)
            .child(right_shell)
    }
}
