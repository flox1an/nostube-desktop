//! The Appearance tab: accent color, feed/window layout, and live chat visuals.

use gpui::prelude::*;
use gpui::*;

use crate::i18n::tr;
use crate::settings::{AppSettings, ChatAppearance};
use crate::ui_controls::*;

use super::SettingsWindow;

/// Click handler that changes the chat appearance settings.
fn change_chat(
    cx: &mut Context<SettingsWindow>,
    change: impl Fn(&mut ChatAppearance) + Copy + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, _, _, cx| {
        this.main_app.update(cx, |app, cx| {
            app.apply_settings_change(false, cx, |s, _, _| change(&mut s.chat));
        });
        cx.notify();
    })
}

pub(super) fn render_appearance(
    this: &SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let chat = &settings.chat;

    let daily_row = setting_row(
        tr(lang, "settings.filter.daily_title"),
        Some(tr(lang, "settings.filter.daily_desc")),
        toggle_switch(
            "daily-grouping-toggle",
            settings.daily_grouping,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(true, cx, |s, _, _| {
                        s.daily_grouping = !s.daily_grouping;
                    });
                });
                cx.notify();
            }),
        ),
    );

    let lock_window_row = setting_row(
        tr(lang, "settings.appearance.lock_window_title"),
        Some(tr(lang, "settings.appearance.lock_window_desc")),
        toggle_switch(
            "lock-player-size-toggle",
            settings.lock_player_size_to_video,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, _, _| {
                        s.lock_player_size_to_video = !s.lock_player_size_to_video;
                    });
                });
                cx.notify();
            }),
        ),
    );

    let font_size_control = segmented_control(
        ChatAppearance::FONT_SIZES
            .into_iter()
            .map(|size| SegmentItem {
                id: SharedString::from(format!("chat-font-size-{size}")).into(),
                label: format!("{size} px").into(),
                active: size == chat.font_size,
                on_click: Box::new(change_chat(cx, move |chat| chat.font_size = size)),
            })
            .collect(),
    );

    let mut chat_rows = vec![setting_row(
        tr(lang, "settings.appearance.chat_font_size"),
        None::<&str>,
        font_size_control,
    )];
    let mut toggle = |id, title, description: Option<&str>, on, change: fn(&mut ChatAppearance)| {
        chat_rows.push(setting_row(
            tr(lang, title),
            description.map(|key| tr(lang, key)),
            toggle_switch(id, on, change_chat(cx, change)),
        ));
    };
    toggle(
        "chat-avatars-toggle",
        "settings.appearance.chat_avatars",
        None,
        chat.avatars,
        |chat| chat.avatars = !chat.avatars,
    );
    toggle(
        "chat-colored-names-toggle",
        "settings.appearance.chat_colored_names",
        None,
        chat.colored_names,
        |chat| chat.colored_names = !chat.colored_names,
    );
    toggle(
        "chat-timestamps-toggle",
        "settings.appearance.chat_timestamps",
        None,
        chat.timestamps,
        |chat| chat.timestamps = !chat.timestamps,
    );
    toggle(
        "chat-trust-toggle",
        "settings.appearance.chat_trust",
        Some("settings.appearance.chat_trust_desc"),
        chat.trust_badges,
        |chat| chat.trust_badges = !chat.trust_badges,
    );

    let mut general_rows = vec![this.render_accent_row(settings, cx), daily_row];
    // macOS only for now (see `window_fit`).
    if crate::window_fit::SUPPORTED {
        general_rows.push(lock_window_row);
    }

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(
            tr(lang, "settings.tab.appearance"),
            None::<&str>,
        ))
        .child(setting_section(None::<&str>, general_rows))
        .child(setting_section(
            Some(tr(lang, "settings.appearance.chat")),
            chat_rows,
        ))
        .into_any_element()
}
