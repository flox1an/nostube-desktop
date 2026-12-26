//! Modal dialog for copying shareable video links (`nostr:`, `https://nostu.be/v/`, bare
//! `naddr`/`nevent`) with an optional start timestamp.

use crate::app::share_links::{ShareLinks, build_share_links};
use crate::ui_controls::{ButtonVariant, action_button, checkbox};
use crate::*;

#[derive(Clone, Debug)]
pub(crate) struct ShareDialogState {
    pub(crate) video: VideoItem,
    pub(crate) relays: Vec<String>,
    pub(crate) timestamp_secs: Option<u64>,
    pub(crate) include_timestamp: bool,
}

impl ShareDialogState {
    fn links(&self) -> Option<ShareLinks> {
        let start = self
            .include_timestamp
            .then_some(self.timestamp_secs)
            .flatten();
        build_share_links(&self.video, &self.relays, start)
    }
}

impl NosTubeApp {
    pub(crate) fn share_dialog_open(&self) -> bool {
        self.share_dialog.is_some()
    }

    pub(crate) fn open_share_dialog(&mut self, video: VideoItem, cx: &mut Context<Self>) {
        if is_local_video_item(&video) {
            return;
        }
        let mut relays = self
            .community
            .author_relays
            .get_fresh(&video.pubkey, Instant::now())
            .map(|l| l.outbox_relays.clone())
            .unwrap_or_default();
        relays.extend(self.settings.active_relays());
        let pos = self.playback.position.floor().max(0.0) as u64;
        let is_current = self
            .selected_video
            .as_ref()
            .is_some_and(|v| v.id == video.id);
        let timestamp_secs = (is_current && !self.is_live_mode() && pos > 0).then_some(pos);
        self.share_dialog = Some(ShareDialogState {
            video,
            relays,
            timestamp_secs,
            include_timestamp: false,
        });
        cx.notify();
    }

    pub(crate) fn close_share_dialog(&mut self, cx: &mut Context<Self>) {
        self.share_dialog = None;
        cx.notify();
    }

    fn copy_share_value(&mut self, value: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(value));
        self.set_notice(tr(self.settings.language, "notice.link_copied"), cx);
        cx.notify();
    }

    pub(crate) fn render_share_dialog(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let dialog = self.share_dialog.as_ref()?;
        let links = dialog.links()?;
        let lang = self.settings.language;
        let title = if dialog.video.title.trim().is_empty() {
            tr(lang, "share.title").to_string()
        } else {
            truncate_chars(dialog.video.title.trim(), 56)
        };
        let ptr_label = if links.is_addressable {
            "naddr"
        } else {
            "nevent"
        };

        let link_row = |id: &'static str, label: String, value: String, primary: bool| {
            let to_copy = value.clone();
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .truncate()
                                .child(value),
                        )
                        .child(action_button(
                            id,
                            tr(lang, "common.copy"),
                            if primary {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            },
                            cx.listener(move |this, _, _, cx| {
                                this.copy_share_value(to_copy.clone(), cx);
                            }),
                        )),
                )
        };

        Some(
            div()
                .id("share-dialog-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x000000aa))
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| this.close_share_dialog(cx)))
                .child(
                    div()
                        .id("share-dialog-card")
                        .w(px(460.0))
                        .max_w(relative(0.92))
                        .p_5()
                        .rounded_xl()
                        .bg(rgb(BG_ELEVATED))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_base()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(tr(lang, "share.title")),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .truncate()
                                                .child(title),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("share-dialog-close")
                                        .p_1p5()
                                        .rounded_md()
                                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                        .cursor_pointer()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_share_dialog(cx);
                                        }))
                                        .child(icons::icon(icons::Icon::X, 15.0)),
                                ),
                        )
                        .child(link_row(
                            "share-copy-nostr-btn",
                            tr(lang, "share.nostr_link").to_string(),
                            links.nostr_uri,
                            true,
                        ))
                        .child(link_row(
                            "share-copy-web-btn",
                            tr(lang, "share.web_link").to_string(),
                            links.web_url,
                            false,
                        ))
                        .child(link_row(
                            "share-copy-nip19-btn",
                            tf(lang, "share.pointer_label", &[ptr_label]),
                            links.nip19,
                            false,
                        ))
                        .when_some(dialog.timestamp_secs, |el, secs| {
                            let label: SharedString =
                                tf(lang, "share.start_at", &[&format_time(secs as f64)]).into();
                            el.child(checkbox(
                                "share-timestamp-toggle",
                                dialog.include_timestamp,
                                false,
                                Some(label),
                                None,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(d) = &mut this.share_dialog {
                                        d.include_timestamp = !d.include_timestamp;
                                        cx.notify();
                                    }
                                }),
                            ))
                        }),
                )
                .into_any_element(),
        )
    }
}
