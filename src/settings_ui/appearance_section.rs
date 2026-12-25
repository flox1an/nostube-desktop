use gpui::prelude::*;
use gpui::*;

use crate::i18n::tr;
use crate::settings::{AppSettings, ChatAppearance, ChatImages};
use crate::ui_controls::*;

use super::SettingsWindow;

/// Click handler that changes the chat settings.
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

/// One segment per value of a numeric chat setting.
fn choices(
    id: &'static str,
    values: [u8; 4],
    current: u8,
    label: impl Fn(u8) -> SharedString,
    set: fn(&mut ChatAppearance, u8),
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    segmented_control(
        values
            .into_iter()
            .map(|value| SegmentItem {
                id: SharedString::from(format!("{id}-{value}")).into(),
                label: label(value),
                active: value == current,
                on_click: Box::new(change_chat(cx, move |chat| set(chat, value))),
            })
            .collect(),
    )
}

pub(super) fn render_appearance(
    this: &SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let chat = &settings.chat;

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

    let mut chat_rows = vec![setting_row(
        tr(lang, "settings.appearance.chat_font_size"),
        None::<&str>,
        choices(
            "chat-font-size",
            ChatAppearance::FONT_SIZES,
            chat.font_size,
            |size| format!("{size} px").into(),
            |chat, size| chat.font_size = size,
            cx,
        ),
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
    chat_rows.push(setting_row(
        tr(lang, "settings.appearance.chat_min_trust"),
        Some(tr(lang, "settings.appearance.chat_min_trust_desc")),
        choices(
            "chat-min-trust",
            ChatAppearance::MIN_TRUST_PERCENTS,
            chat.min_trust_percent,
            |percent| match percent {
                0 => tr(lang, "settings.appearance.off").into(),
                _ => format!("{percent} %").into(),
            },
            |chat, percent| chat.min_trust_percent = percent,
            cx,
        ),
    ));

    let images = [
        (
            ChatImages::Trusted,
            "trusted",
            "settings.appearance.chat_images_trusted",
        ),
        (
            ChatImages::All,
            "all",
            "settings.appearance.chat_images_all",
        ),
        (ChatImages::Off, "off", "settings.appearance.off"),
    ];
    chat_rows.push(setting_row(
        tr(lang, "settings.appearance.chat_images"),
        Some(tr(lang, "settings.appearance.chat_images_desc")),
        segmented_control(
            images
                .into_iter()
                .map(|(value, id, label)| SegmentItem {
                    id: SharedString::from(format!("chat-images-{id}")).into(),
                    label: tr(lang, label).into(),
                    active: value == chat.images,
                    on_click: Box::new(change_chat(cx, move |chat| chat.images = value)),
                })
                .collect(),
        ),
    ));

    let mut general_rows = vec![this.render_accent_row(settings, cx)];
    // macOS only for now (see `window_fit`).
    if crate::window_fit::SUPPORTED {
        general_rows.push(lock_window_row);
    }

    div()
        .flex()
        .flex_col()
        .gap_4()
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
