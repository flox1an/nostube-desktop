//! The banner on a channel's page while the channel is live.

use crate::community_ui::now_unix_secs;
use crate::live::discovery::build_channel_live_filters;
use crate::*;

const THUMB_WIDTH: f32 = 160.0;

impl NosTubeApp {
    /// Asks for the streams of this channel: the list of all streams only has the newest.
    pub(super) fn load_channel_live(
        &mut self,
        pubkey: &str,
        hint_relays: &[String],
        cx: &mut Context<Self>,
    ) {
        let request = self.community.channel_live.begin_initial_load();
        let filters = build_channel_live_filters(pubkey, now_unix_secs());
        let author_relays = self.cached_author_relays(pubkey);
        let relays = community::outbox::channel_live_banner_relays(
            &self.settings.active_relays(),
            author_relays.as_ref(),
            hint_relays,
        );
        self.resolve_author_relays(vec![pubkey.to_string()], cx);

        // What is stored comes first, then what the relays have.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        self.runtime.spawn(async move {
            for filter in &filters {
                let _ = tx.send(local_relay::cached(filter.clone()).await);
            }
            if let Ok(events) = community_ui::fetch_filters_once(&relays, filters, 5).await {
                let _ = tx.send(events);
            }
        });
        cx.spawn(async move |this, cx| {
            while let Some(events) = rx.recv().await {
                let updated = this.update(cx, |this, cx| {
                    let community = &mut this.community;
                    // Does nothing when another channel was opened meanwhile.
                    let changed = community.channel_live.ingest_events(
                        request,
                        &events,
                        now_unix_secs(),
                        &community.moderation_policy,
                        &community.mutes,
                    );
                    if changed > 0 {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub(super) fn channel_live_banner(
        &self,
        pubkey: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.settings.language;
        let community = &self.community;
        let stream = community.channel_live.stream_of(
            pubkey,
            now_unix_secs(),
            &community.moderation_policy,
            &community.mutes,
        )?;
        let title = match stream.title.trim() {
            "" => tr(lang, "live.untitled").to_string(),
            title => title.to_string(),
        };
        let viewers = stream.viewers.filter(|&viewers| viewers > 0);
        let thumb = self.stream_image(&stream);
        let image = match thumb.loaded {
            Some(image) => img(image)
                .size_full()
                .rounded_lg()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => icons::icon(icons::Icon::Radio, 28.0).into_any_element(),
        };
        let badge = div()
            .px_2()
            .py_0p5()
            .rounded_md()
            .bg(rgb(0xdc2626))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(0xffffff))
            .child(format!("● {}", tr(lang, "live.badge")));

        let banner = div()
            .id("channel-live-banner")
            .flex()
            .items_center()
            .gap_4()
            .p_3()
            .rounded_xl()
            .bg(rgba(0xdc26261f))
            .hover(|s| s.bg(rgba(0xdc262633)))
            .border_1()
            .border_color(rgba(0xdc262680))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_live_stream(stream.clone(), cx);
            }))
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .w(px(THUMB_WIDTH))
                    .h(px(THUMB_WIDTH * 9.0 / 16.0))
                    .rounded_lg()
                    .overflow_hidden()
                    .bg(rgb(0x0b0b10))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgba(0xfca5a566))
                    .children(thumb.observer)
                    .child(image),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().flex().items_center().gap_2().child(badge).when_some(
                        viewers,
                        |el, viewers| {
                            let label = tf(lang, "live.watching", &[&viewers.to_string()]);
                            el.child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(label))
                        },
                    ))
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .line_clamp(2)
                            .child(title),
                    ),
            );
        let bar = div().px_6().py_3().bg(rgb(BG_CHROME)).child(banner);
        Some(bar.into_any_element())
    }
}
