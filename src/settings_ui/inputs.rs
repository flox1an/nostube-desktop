//! The text inputs of the settings window: which one has the caret, and what their values do.

use gpui::{Context, KeyDownEvent};

use super::{GeneralInputField, RelayInputField, SettingsTab, SettingsWindow, WalletInputField};
use crate::components::primitives::system_input::TextInputHost;
use crate::components::primitives::text_input::apply_key;
use crate::i18n::tr;
use crate::settings::{AppSettings, BlossomEntry, RelayEntry};
use crate::text_edit::{TextEditBuffer, TextInputOptions, TextKey, TextKeyOutcome};

impl TextInputHost for SettingsWindow {
    fn with_text_input<R>(
        &mut self,
        edit: impl FnOnce(&mut TextEditBuffer, TextInputOptions) -> R,
    ) -> Option<R> {
        if !self.input_active {
            return None;
        }
        Some(edit(self.tab_input()?, TextInputOptions::default()))
    }

    fn text_input_changed(&mut self, cx: &mut Context<Self>) {
        self.input_error = None;
        if self.tab == SettingsTab::Appearance {
            self.preview_accent_input(cx);
        }
        cx.notify();
    }
}

/// Normalizes an optional HTTP(S) service URL, falling back to `default` when empty.
/// Returns `None` for non-HTTP schemes or URLs without a host.
fn normalize_http_url(raw: &str, default: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Some(default.to_string());
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    if matches!(parsed.scheme(), "http" | "https") && parsed.has_host() {
        Some(trimmed.to_string())
    } else {
        None
    }
}

impl SettingsWindow {
    /// The text input on the current tab, if it has one.
    pub(super) fn tab_input(&mut self) -> Option<&mut TextEditBuffer> {
        match self.tab {
            SettingsTab::General => Some(match self.general_field {
                GeneralInputField::SearchService => &mut self.search_service_input,
                GeneralInputField::ImageProxy => &mut self.image_proxy_input,
            }),
            SettingsTab::Relays => Some(match self.relay_field {
                RelayInputField::Feed => &mut self.relay_input,
                RelayInputField::Nip65 => &mut self.nip65_input,
                RelayInputField::Private => &mut self.private_relay_input,
            }),
            SettingsTab::Blossom => Some(&mut self.blossom_input),
            SettingsTab::ContentFilter => Some(&mut self.preset_input),
            SettingsTab::Appearance => Some(&mut self.accent_picker.input),
            SettingsTab::Wallet => Some(match self.wallet_field {
                WalletInputField::Amount => &mut self.zap_amount_input,
                WalletInputField::Connection => &mut self.wallet_input,
            }),
            _ => None,
        }
    }

    pub(super) fn save_search_service_url(&mut self, cx: &mut Context<Self>) {
        let lang = self.main_app.read(cx).settings.language;
        let Some(normalized) = normalize_http_url(
            &self.search_service_input.text,
            crate::nostr_feed::SEARCH_SERVICE_URL,
        ) else {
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
        let Some(normalized) = normalize_http_url(
            &self.image_proxy_input.text,
            crate::nostr_feed::IMGPROXY_BASE_URL,
        ) else {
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

    /// A key press while the text input of the current tab has the caret.
    pub(super) fn handle_input_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(input) = self.tab_input() else {
            return;
        };
        match apply_key(input, event, TextInputOptions::default(), cx) {
            TextKeyOutcome::Submit => match self.tab {
                SettingsTab::General => match self.general_field {
                    GeneralInputField::SearchService => self.save_search_service_url(cx),
                    GeneralInputField::ImageProxy => self.save_image_proxy_url(cx),
                },
                SettingsTab::Relays => match self.relay_field {
                    RelayInputField::Feed => self.add_relay_from_input(cx),
                    RelayInputField::Nip65 => self.add_nip65_relay_from_input(cx),
                    RelayInputField::Private => self.add_private_relay_from_input(cx),
                },
                SettingsTab::Blossom => self.add_blossom_from_input(cx),
                SettingsTab::ContentFilter => self.save_preset_input(cx),
                SettingsTab::Appearance => self.submit_accent_input(cx),
                SettingsTab::Wallet => match self.wallet_field {
                    WalletInputField::Amount => self.save_default_zap(cx),
                    WalletInputField::Connection => self.connect_wallet_from_input(cx),
                },
                _ => {}
            },
            TextKeyOutcome::Cancel => {
                self.input_active = false;
                cx.notify();
            }
            TextKeyOutcome::Edited => self.text_input_changed(cx),
            TextKeyOutcome::Typed | TextKeyOutcome::Ignored => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_http_url;

    #[test]
    fn normalize_http_url_uses_default_when_blank() {
        assert_eq!(
            normalize_http_url("   ", "https://example.com").as_deref(),
            Some("https://example.com")
        );
    }

    #[test]
    fn normalize_http_url_strips_trailing_slashes_and_accepts_http_and_https() {
        assert_eq!(
            normalize_http_url(" https://search.example.com/// ", "https://default.test")
                .as_deref(),
            Some("https://search.example.com")
        );
        assert_eq!(
            normalize_http_url("http://127.0.0.1:8080/", "https://default.test").as_deref(),
            Some("http://127.0.0.1:8080")
        );
    }

    #[test]
    fn normalize_http_url_rejects_non_http_and_hostless_urls() {
        assert_eq!(
            normalize_http_url("wss://relay.example.com", "https://default.test"),
            None
        );
        assert_eq!(
            normalize_http_url("not a url", "https://default.test"),
            None
        );
        assert_eq!(normalize_http_url("https://", "https://default.test"), None);
    }
}
