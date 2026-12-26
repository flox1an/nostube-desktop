//! Which files open with nostube: one switch for videos and one for audio, and each format
//! on its own for those who want that.

use gpui::{AnyElement, Context, IntoElement, SharedString};

use super::SettingsWindow;
use super::widgets::card_disclosure_row;
use crate::NosTubeApp;
use crate::file_associations::{self, AssociationStatus, BUNDLE_ID, MediaFormat};
use crate::i18n::{Language, tf, tr};
use crate::ui_controls::{
    ButtonVariant, action_button, setting_row, setting_section, toggle_switch,
};

fn group(audio: bool) -> Vec<MediaFormat> {
    MediaFormat::ALL
        .iter()
        .copied()
        .filter(|format| format.is_audio() == audio)
        .collect()
}

fn labels(formats: &[MediaFormat]) -> String {
    let labels: Vec<&str> = formats.iter().map(|format| format.label()).collect();
    labels.join(", ")
}

/// Makes nostube the default app for `format`, or gives the previous one back.
fn apply_default(
    app: &mut NosTubeApp,
    format: MediaFormat,
    on: bool,
    cx: &mut Context<NosTubeApp>,
) -> anyhow::Result<()> {
    if !on {
        let previous = app
            .settings
            .previous_file_handlers
            .get(format.ext())
            .cloned();
        return file_associations::restore_default(format, previous.as_deref());
    }
    if let Some(current) = file_associations::current_default_handler(format)
        && !current.eq_ignore_ascii_case(BUNDLE_ID)
    {
        app.apply_settings_change(false, cx, |s, _, _| {
            s.previous_file_handlers
                .insert(format.ext().to_string(), current);
        });
    }
    file_associations::set_as_default(format)
}

fn set_defaults(
    app: &mut NosTubeApp,
    formats: &[MediaFormat],
    on: bool,
    cx: &mut Context<NosTubeApp>,
) {
    let lang = app.settings.language;
    let mut result = Ok(());
    if on && !file_associations::status().registered {
        result = file_associations::register_app().map(drop);
    }
    if result.is_ok() {
        // One format that fails does not hold back the others.
        for &format in formats {
            result = result.and(apply_default(app, format, on, cx));
        }
    }
    match result {
        Ok(()) => {
            let key = if on {
                "notice.file_assoc_default_set"
            } else {
                "notice.file_assoc_default_restored"
            };
            app.set_notice(tf(lang, key, &[&labels(formats)]), cx);
        }
        Err(err) => report_error(app, &err, cx),
    }
}

fn report_error(app: &mut NosTubeApp, err: &anyhow::Error, cx: &mut Context<NosTubeApp>) {
    let detail = crate::truncate_chars(&err.to_string(), 48);
    let text = tf(app.settings.language, "notice.file_assoc_error", &[&detail]);
    app.set_notice(text, cx);
}

fn register(app: &mut NosTubeApp, cx: &mut Context<NosTubeApp>) {
    match file_associations::register_app() {
        Ok(path) => {
            let text = tf(
                app.settings.language,
                "notice.file_assoc_registered",
                &[&path.display().to_string()],
            );
            app.set_notice(text, cx);
        }
        Err(err) => report_error(app, &err, cx),
    }
}

/// Restores every format nostube opens and removes the launcher bundle.
fn unregister(app: &mut NosTubeApp, cx: &mut Context<NosTubeApp>) {
    let status = file_associations::status();
    for &format in MediaFormat::ALL {
        if status.is_default(format) {
            let _ = apply_default(app, format, false, cx);
        }
    }
    match file_associations::unregister_app() {
        Ok(()) => app.set_notice(tr(app.settings.language, "notice.file_assoc_removed"), cx),
        Err(err) => report_error(app, &err, cx),
    }
}

fn register_row(
    lang: Language,
    status: &AssociationStatus,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let description = if status.registered {
        let path = status
            .bundle_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "nostube.app".to_string());
        tf(lang, "settings.playback.file_assoc_registered_at", &[&path])
    } else {
        tr(lang, "settings.playback.file_assoc_register_desc").to_string()
    };
    let (id, label, variant, action): (_, _, _, fn(&mut NosTubeApp, &mut Context<NosTubeApp>)) =
        if !status.registered {
            (
                "file-assoc-register-btn",
                "settings.playback.file_assoc_create_btn",
                ButtonVariant::Primary,
                register,
            )
        } else if status.managed_bundle {
            (
                "file-assoc-remove-btn",
                "settings.playback.file_assoc_remove_btn",
                ButtonVariant::Secondary,
                unregister,
            )
        } else {
            (
                "file-assoc-refresh-btn",
                "settings.playback.file_assoc_refresh_btn",
                ButtonVariant::Secondary,
                register,
            )
        };
    setting_row(
        tr(lang, "settings.playback.file_assoc_register_title"),
        Some(description),
        action_button(
            id,
            tr(lang, label),
            variant,
            cx.listener(move |this, _, _, cx| {
                this.main_app.update(cx, action);
                cx.notify();
            }),
        ),
    )
}

fn default_row(
    lang: Language,
    id: &'static str,
    title: String,
    formats: Vec<MediaFormat>,
    status: &AssociationStatus,
    description: String,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let is_default = formats.iter().all(|&format| status.is_default(format));
    let description = tf(
        lang,
        "settings.playback.file_assoc_default_desc",
        &[&description],
    );
    let toggle = toggle_switch(
        SharedString::from(format!("{id}-{}", formats[0].ext())),
        is_default,
        cx.listener(move |this, _, _, cx| {
            this.main_app
                .update(cx, |app, cx| set_defaults(app, &formats, !is_default, cx));
            cx.notify();
        }),
    );
    setting_row(title, Some(description), toggle)
}

pub(super) fn render_file_types(
    this: &SettingsWindow,
    lang: Language,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let status = file_associations::status();
    let mut rows = vec![register_row(lang, &status, cx)];
    for (audio, key) in [
        (false, "settings.playback.file_assoc_videos"),
        (true, "settings.playback.file_assoc_audio"),
    ] {
        let formats = group(audio);
        let list = labels(&formats);
        rows.push(default_row(
            lang,
            "file-assoc-group",
            tr(lang, key).to_string(),
            formats,
            &status,
            list,
            cx,
        ));
    }
    rows.push(card_disclosure_row(
        "file-assoc-formats",
        this.file_formats_expanded,
        tr(lang, "settings.playback.file_assoc_single"),
        cx.listener(|this, _, _, cx| {
            this.file_formats_expanded = !this.file_formats_expanded;
            cx.notify();
        }),
    ));
    if this.file_formats_expanded {
        for &format in MediaFormat::ALL {
            rows.push(default_row(
                lang,
                "file-assoc-default",
                tf(
                    lang,
                    "settings.playback.file_assoc_default",
                    &[format.label()],
                ),
                vec![format],
                &status,
                format.type_name().to_string(),
                cx,
            ));
        }
    }
    setting_section(Some(tr(lang, "settings.playback.file_assoc_section")), rows).into_any_element()
}
