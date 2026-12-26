//! NIP-65 Inbox/Outbox (`kind 10002`) and Private Relays sections inside Settings → Relays.
//! Keeps all three relay roles strictly separated:
//! 1. Video Feed Relays (`settings.relays`)
//! 2. Personal Inbox & Outbox (`kind 10002`, `session_state.nip65_relays`)
//! 3. Private Relays (`settings.private_relays`, local only)

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px, rgb, rgba};

use crate::accent;
use crate::community::outbox;
use crate::community::session::RelayTarget;
use crate::i18n::{tf, tr};
use crate::settings::{AppSettings, RelayEntry};
use crate::ui_controls::{
    ButtonVariant, DANGER_TEXT, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, action_button,
    setting_row, setting_section, text_input, toggle_switch,
};

use super::{RelayInputField, SettingsWindow};

/// Returns `true` when `draft` differs from `synced` after normalization.
pub(super) fn nip65_draft_differs(draft: &[RelayTarget], synced: &[RelayTarget]) -> bool {
    outbox::build_nip65_tags(draft) != outbox::build_nip65_tags(synced)
}

impl SettingsWindow {
    pub(super) fn sync_nip65_draft_from_app(&mut self, cx: &mut Context<Self>) {
        if self.nip65_draft_dirty {
            return;
        }
        self.nip65_draft = self.main_app.read(cx).session_state.nip65_relays.clone();
    }

    pub(super) fn add_nip65_relay_from_input(&mut self, cx: &mut Context<Self>) {
        let lang = self.main_app.read(cx).settings.language;
        let Some(url) = outbox::normalize_relay_url(&self.nip65_input.text, false) else {
            self.nip65_error = Some(tr(lang, "settings.nip65.invalid_url").to_string());
            cx.notify();
            return;
        };
        if self
            .nip65_draft
            .iter()
            .any(|r| r.url.eq_ignore_ascii_case(&url))
        {
            self.nip65_error = Some(tr(lang, "settings.relays.duplicate").to_string());
            cx.notify();
            return;
        }
        self.nip65_draft.push(RelayTarget {
            url,
            read: true,
            write: true,
        });
        self.nip65_draft_dirty = true;
        self.nip65_status = None;
        self.nip65_error = None;
        self.nip65_input.set_text("");
        cx.notify();
    }

    pub(super) fn save_nip65_draft(&mut self, cx: &mut Context<Self>) {
        let lang = self.main_app.read(cx).settings.language;
        if self.nip65_saving || self.nip65_draft.is_empty() {
            return;
        }
        let synced = self.main_app.read(cx).session_state.nip65_relays.clone();
        if !nip65_draft_differs(&self.nip65_draft, &synced) {
            return;
        }
        self.nip65_saving = true;
        self.nip65_status = None;
        self.nip65_error = None;
        let draft = self.nip65_draft.clone();
        let pane = cx.weak_entity();
        self.main_app.update(cx, |app, cx| {
            app.publish_nip65_relay_list(
                draft,
                move |res, cx| {
                    let _ = pane.update(cx, |this, cx| {
                        this.nip65_saving = false;
                        match res {
                            Ok(()) => {
                                this.nip65_draft_dirty = false;
                                this.nip65_draft =
                                    this.main_app.read(cx).session_state.nip65_relays.clone();
                                this.nip65_status =
                                    Some(Ok(tr(lang, "settings.nip65.saved").to_string()));
                            }
                            Err(err) => {
                                this.nip65_status = Some(Err(err));
                            }
                        }
                        cx.notify();
                    });
                },
                cx,
            );
        });
        cx.notify();
    }

    pub(super) fn add_private_relay_from_input(&mut self, cx: &mut Context<Self>) {
        let lang = self.main_app.read(cx).settings.language;
        let Some(url) = outbox::normalize_relay_url(&self.private_relay_input.text, true) else {
            self.private_relay_error =
                Some(tr(lang, "settings.private_relays.invalid_url").to_string());
            cx.notify();
            return;
        };
        let exists = self
            .main_app
            .read(cx)
            .settings
            .private_relays
            .iter()
            .any(|r| r.url.eq_ignore_ascii_case(&url));
        if exists {
            self.private_relay_error = Some(tr(lang, "settings.relays.duplicate").to_string());
            cx.notify();
            return;
        }
        self.main_app.update(cx, |app, cx| {
            app.apply_settings_change(false, cx, |settings, _, _| {
                settings
                    .private_relays
                    .push(RelayEntry { url, enabled: true });
            });
            // Immediately sync private mute list against the newly added Private Relay.
            app.sync_private_mute_list(cx);
        });
        self.private_relay_input.set_text("");
        self.private_relay_error = None;
        cx.notify();
    }
}

fn role_chip(
    id: SharedString,
    label: &'static str,
    active: bool,
    on_click: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div()
        .id(id)
        .px_2()
        .py(px(4.0))
        .rounded(px(6.0))
        .border_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .bg(if active {
            rgba(accent::tint(0x2e))
        } else {
            rgba(0x00000000)
        })
        .border_color(if active {
            rgb(accent::border())
        } else {
            rgba(0xffffff1f)
        })
        .text_color(if active {
            rgb(accent::text())
        } else {
            rgb(TEXT_MUTED)
        })
        .hover(|s| s.bg(rgba(0xffffff12)))
        .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)))
        .child(label)
        .into_any_element()
}

pub(super) fn render_nip65_section(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let (signed_in, synced) = {
        let app = this.main_app.read(cx);
        (
            app.account_session.is_some(),
            app.session_state.nip65_relays.clone(),
        )
    };

    let heading = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_PRIMARY))
                .child(tr(lang, "settings.nip65.title")),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "settings.nip65.purpose")),
        );

    if !signed_in {
        return div()
            .flex()
            .flex_col()
            .gap_3()
            .child(heading)
            .child(setting_section(
                None::<&str>,
                vec![setting_row(
                    tr(lang, "settings.nip65.sign_in_prompt"),
                    None::<&str>,
                    action_button(
                        "nip65-sign-in-btn",
                        tr(lang, "common.sign_in"),
                        ButtonVariant::Primary,
                        cx.listener(|this, _, window, cx| {
                            this.main_app.update(cx, |app, cx| {
                                app.open_account_panel(window, cx);
                            });
                        }),
                    ),
                )],
            ))
            .into_any_element();
    }

    if !this.nip65_draft_dirty {
        this.nip65_draft = synced.clone();
    }

    let mut rows = Vec::with_capacity(this.nip65_draft.len());
    for (idx, relay) in this.nip65_draft.iter().enumerate() {
        let url = relay.url.clone();
        let read = relay.read;
        let write = relay.write;
        rows.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_4()
                .py(px(10.0))
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb(SUCCESS)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(url),
                )
                .child(role_chip(
                    SharedString::from(format!("nip65-inbox-{idx}")),
                    tr(lang, "settings.nip65.inbox"),
                    read,
                    move |this, cx| {
                        if let Some(entry) = this.nip65_draft.get_mut(idx)
                            && (!entry.read || entry.write)
                        {
                            entry.read = !entry.read;
                            this.nip65_draft_dirty = true;
                            this.nip65_status = None;
                            cx.notify();
                        }
                    },
                    cx,
                ))
                .child(role_chip(
                    SharedString::from(format!("nip65-outbox-{idx}")),
                    tr(lang, "settings.nip65.outbox"),
                    write,
                    move |this, cx| {
                        if let Some(entry) = this.nip65_draft.get_mut(idx)
                            && (!entry.write || entry.read)
                        {
                            entry.write = !entry.write;
                            this.nip65_draft_dirty = true;
                            this.nip65_status = None;
                            cx.notify();
                        }
                    },
                    cx,
                ))
                .child(
                    div()
                        .id(SharedString::from(format!("nip65-remove-{idx}")))
                        .flex()
                        .items_center()
                        .justify_center()
                        .px_2()
                        .py(px(6.0))
                        .rounded(px(7.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .hover(|s| s.bg(rgba(0xffffff0a)).text_color(rgb(TEXT_PRIMARY)))
                        .cursor_pointer()
                        .child(crate::icons::icon(crate::icons::Icon::X, 12.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if idx < this.nip65_draft.len() {
                                this.nip65_draft.remove(idx);
                                this.nip65_draft_dirty = true;
                                this.nip65_status = None;
                                cx.notify();
                            }
                        })),
                )
                .into_any_element(),
        );
    }

    let focused = this.input_active && this.relay_field == RelayInputField::Nip65;
    let add_bar = div()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_3()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        text_input(
                            "nip65-input-box",
                            &this.nip65_input,
                            tr(lang, "settings.relays.placeholder"),
                            focused,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.relay_field = RelayInputField::Nip65;
                            this.input_active = true;
                            this.nip65_error = None;
                            cx.notify();
                        })),
                    ),
                )
                .child(action_button(
                    "nip65-paste-btn",
                    tr(lang, "common.paste"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.relay_field = RelayInputField::Nip65;
                        this.paste_into_input(cx);
                    }),
                ))
                .child(action_button(
                    "nip65-add-btn",
                    tr(lang, "settings.add"),
                    ButtonVariant::Primary,
                    cx.listener(|this, _, _, cx| {
                        this.add_nip65_relay_from_input(cx);
                    }),
                )),
        )
        .when_some(this.nip65_error.clone(), |el, err| {
            el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(err))
        })
        .into_any_element();

    let can_save = !this.nip65_saving
        && !this.nip65_draft.is_empty()
        && nip65_draft_differs(&this.nip65_draft, &synced);

    let save_label = if this.nip65_saving {
        tr(lang, "settings.nip65.saving")
    } else {
        tr(lang, "settings.nip65.save_publish")
    };

    let mut section = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(heading)
        .child(setting_section(None::<&str>, vec![add_bar]));

    if !rows.is_empty() {
        section = section.child(setting_section(None::<&str>, rows));
    }

    section
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(match &this.nip65_status {
                    Some(Ok(msg)) => div()
                        .text_xs()
                        .text_color(rgb(SUCCESS))
                        .child(msg.clone())
                        .into_any_element(),
                    Some(Err(err)) => div()
                        .text_xs()
                        .text_color(rgb(DANGER_TEXT))
                        .child(err.clone())
                        .into_any_element(),
                    None => div().into_any_element(),
                })
                .child(
                    div()
                        .opacity(if can_save { 1.0 } else { 0.45 })
                        .child(action_button(
                            "nip65-save-btn",
                            save_label,
                            ButtonVariant::Primary,
                            cx.listener(move |this, _, _, cx| {
                                if can_save {
                                    this.save_nip65_draft(cx);
                                }
                            }),
                        )),
                ),
        )
        .into_any_element()
}

pub(super) fn render_private_relays_section(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let active_count = settings.active_private_relays().len();

    let heading = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_PRIMARY))
                .child(tf(
                    lang,
                    "settings.private_relays.heading",
                    &[&active_count.to_string()],
                )),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "settings.private_relays.purpose")),
        );

    let mut rows = Vec::with_capacity(settings.private_relays.len());
    for (idx, relay) in settings.private_relays.iter().enumerate() {
        let enabled = relay.enabled;
        let url_text = relay.url.clone();
        rows.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .px_4()
                .py(px(10.0))
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb(if enabled { SUCCESS } else { TEXT_MUTED })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if enabled { TEXT_PRIMARY } else { TEXT_MUTED }))
                        .child(url_text),
                )
                .child(toggle_switch(
                    SharedString::from(format!("private-relay-toggle-{idx}")),
                    enabled,
                    cx.listener(move |this, _, _, cx| {
                        this.main_app.update(cx, |app, cx| {
                            app.apply_settings_change(false, cx, |s, _, _| {
                                if let Some(entry) = s.private_relays.get_mut(idx) {
                                    entry.enabled = !entry.enabled;
                                }
                            });
                            if app
                                .settings
                                .private_relays
                                .get(idx)
                                .is_some_and(|e| e.enabled)
                            {
                                app.sync_private_mute_list(cx);
                            }
                        });
                        cx.notify();
                    }),
                ))
                .child(
                    div()
                        .id(SharedString::from(format!("private-relay-remove-{idx}")))
                        .flex()
                        .items_center()
                        .justify_center()
                        .px_2()
                        .py(px(6.0))
                        .rounded(px(7.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .hover(|s| s.bg(rgba(0xffffff0a)).text_color(rgb(TEXT_PRIMARY)))
                        .cursor_pointer()
                        .child(crate::icons::icon(crate::icons::Icon::X, 12.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.main_app.update(cx, |app, cx| {
                                app.apply_settings_change(false, cx, |s, _, _| {
                                    if idx < s.private_relays.len() {
                                        s.private_relays.remove(idx);
                                    }
                                });
                            });
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );
    }

    let focused = this.input_active && this.relay_field == RelayInputField::Private;
    let add_bar = div()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_3()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        text_input(
                            "private-relay-input-box",
                            &this.private_relay_input,
                            tr(lang, "settings.private_relays.placeholder"),
                            focused,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.relay_field = RelayInputField::Private;
                            this.input_active = true;
                            this.private_relay_error = None;
                            cx.notify();
                        })),
                    ),
                )
                .child(action_button(
                    "private-relay-paste-btn",
                    tr(lang, "common.paste"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.relay_field = RelayInputField::Private;
                        this.paste_into_input(cx);
                    }),
                ))
                .child(action_button(
                    "private-relay-add-btn",
                    tr(lang, "settings.add"),
                    ButtonVariant::Primary,
                    cx.listener(|this, _, _, cx| {
                        this.add_private_relay_from_input(cx);
                    }),
                )),
        )
        .when_some(this.private_relay_error.clone(), |el, err| {
            el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(err))
        })
        .into_any_element();

    let mut section = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(heading)
        .child(setting_section(None::<&str>, vec![add_bar]));

    if !rows.is_empty() {
        section = section.child(setting_section(None::<&str>, rows));
    }

    section.into_any_element()
}
