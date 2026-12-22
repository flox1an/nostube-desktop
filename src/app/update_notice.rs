//! Button in the top bar and dialog that point to a newer release; see
//! [`crate::update_check`].

use crate::accent;
use crate::ui_controls::{ButtonVariant, action_button, overlay_card};
use crate::update_check::{self, CURRENT_VERSION, NoteLine, Release, UpdateState};
use crate::*;

/// Leaves the start to the feed and the account.
const FIRST_CHECK: Duration = Duration::from_secs(10);
/// How often to look whether a check is due; also the pause after a failed one.
const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);

pub(crate) struct UpdateNotice {
    state: UpdateState,
    open: bool,
}

impl UpdateNotice {
    pub(crate) fn load() -> Self {
        Self {
            state: UpdateState::load(),
            open: false,
        }
    }
}

impl NosTubeApp {
    fn update_checks_on(&self) -> bool {
        update_check::is_supported() && self.settings.check_updates
    }

    fn available_update(&self) -> Option<&Release> {
        self.updates
            .state
            .news(CURRENT_VERSION)
            .filter(|_| self.update_checks_on())
    }

    pub(crate) fn update_dialog_open(&self) -> bool {
        self.updates.open && self.available_update().is_some()
    }

    pub(crate) fn close_update_dialog(&mut self, cx: &mut Context<Self>) {
        self.updates.open = false;
        cx.notify();
    }

    pub(crate) fn start_update_checks(&self, cx: &mut Context<Self>) {
        if !update_check::is_supported() {
            return;
        }
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FIRST_CHECK).await;
            loop {
                let now = watch_history::unix_now();
                let Ok(due) = this.update(cx, |this, _| {
                    this.update_checks_on() && this.updates.state.is_due(now)
                }) else {
                    return;
                };
                if due {
                    let Ok(result) = runtime.spawn(update_check::fetch_latest()).await else {
                        return;
                    };
                    if let Err(err) = &result {
                        eprintln!("[update] cannot check for updates: {err}");
                    }
                    if result.as_ref().err().is_none_or(update_check::was_answered) {
                        let _ = this.update(cx, |this, cx| {
                            this.updates.state.checked(result.ok(), now);
                            this.updates.state.save();
                            cx.notify();
                        });
                    }
                }
                cx.background_executor().timer(CHECK_INTERVAL).await;
            }
        })
        .detach();
    }

    pub(crate) fn render_update_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let release = self.available_update()?;
        let label = tf(self.settings.language, "update.button", &[&release.version]);
        Some(
            div()
                .id("update-btn")
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(rgba(accent::tint(0x2c)))
                .border_1()
                .border_color(rgba(accent::tint(0x66)))
                .hover(|s| s.bg(rgba(accent::tint(0x44))))
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(accent::text()))
                .whitespace_nowrap()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.updates.open = true;
                    cx.notify();
                }))
                .child(icons::icon(icons::Icon::ArrowDown, 12.0))
                .child(label)
                .into_any_element(),
        )
    }

    pub(crate) fn render_update_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let release = self.available_update().filter(|_| self.updates.open)?;
        let lang = self.settings.language;
        let url = release.url.clone();
        let notes = update_check::note_lines(&release.notes);
        let title = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_base().font_weight(FontWeight::BOLD).child(tf(
                lang,
                "update.title",
                &[&release.version],
            )))
            .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(tf(
                lang,
                "update.installed",
                &[CURRENT_VERSION],
            )));
        let notes = (!notes.is_empty()).then(|| {
            div()
                .id("update-notes")
                .max_h(px(280.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_2()
                .text_sm()
                .text_color(rgb(TEXT_SECONDARY))
                .children(notes.into_iter().map(render_note_line))
        });
        let buttons = div()
            .flex()
            .items_center()
            .justify_between()
            .child(action_button(
                "update-skip",
                tr(lang, "update.skip").to_string(),
                ButtonVariant::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.updates.state.skip();
                    this.updates.state.save();
                    this.close_update_dialog(cx);
                }),
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(action_button(
                        "update-later",
                        tr(lang, "update.later").to_string(),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| this.close_update_dialog(cx)),
                    ))
                    .child(action_button(
                        "update-download",
                        tr(lang, "update.download").to_string(),
                        ButtonVariant::Primary,
                        cx.listener(move |this, _, _, cx| {
                            cx.open_url(&url);
                            this.close_update_dialog(cx);
                        }),
                    )),
            );
        Some(overlay_card(
            "update-overlay",
            500.0,
            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(title)
                .children(notes)
                .child(buttons),
        ))
    }
}

fn render_note_line(line: NoteLine) -> AnyElement {
    match line {
        NoteLine::Heading(text) => div()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(TEXT_PRIMARY))
            .child(text)
            .into_any_element(),
        NoteLine::Item(text) => div()
            .flex()
            .gap_2()
            .child("•")
            .child(div().flex_1().min_w_0().child(text))
            .into_any_element(),
        NoteLine::Text(text) => div().child(text).into_any_element(),
    }
}
