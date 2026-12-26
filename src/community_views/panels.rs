//! The streamer's own panels, shown below the details of a stream.

use super::*;
use crate::app::rich_text::{BuiltRichText, RichLinkAction, RichLinkSpan};
use crate::community_ui::fetch_filters_once;
use crate::live::model::safe_live_media_url;
use crate::live::panels::{self, Panel, web_link};
use crate::markdown::{Block, Kind, Segment};
use crate::settings::ChatImages;
use gpui::HighlightStyle;
use std::ops::Range;

/// Panels belong to a channel, so they stay when the same channel's next stream opens.
#[derive(Default)]
pub struct StreamPanels {
    host: String,
    panels: Vec<Panel>,
}

impl NosTubeApp {
    pub(super) fn load_stream_panels(&mut self, stream: &LiveStream, cx: &mut Context<Self>) {
        let host = stream.host_pubkey.clone();
        if self.community.stream_panels.host != host {
            self.community.stream_panels = StreamPanels {
                host: host.clone(),
                panels: Vec::new(),
            };
        }
        let Some(filter) = panels::list_filter(&host) else {
            return;
        };
        let relays = self.live_chat_relays();
        let asked = host.clone();
        let task = self.runtime.spawn(async move {
            let lists = fetch_filters_once(&relays, vec![filter], 5).await.ok()?;
            let refs = panels::listed_panels(&asked, &lists);
            if refs.is_empty() {
                // An answer without a list: the streamer has no panels (any more).
                return Some(Vec::new());
            }
            let events = fetch_filters_once(&relays, panels::panel_filters(&refs), 5)
                .await
                .ok()?;
            Some(panels::build_panels(&refs, &events))
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(panels)) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.community.stream_panels.host == host {
                    this.community.stream_panels.panels = panels;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render_stream_panels(
        &self,
        stream: &LiveStream,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = &self.community.stream_panels;
        if state.host != stream.host_pubkey || state.panels.is_empty() {
            return None;
        }
        let panels: Vec<AnyElement> = state
            .panels
            .iter()
            .enumerate()
            .map(|(index, panel)| self.render_panel(index, panel, cx))
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .children(panels)
                .into_any_element(),
        )
    }

    fn render_panel(&self, index: usize, panel: &Panel, cx: &mut Context<Self>) -> AnyElement {
        let id = format!("stream-panel-{index}");
        let picture = panel.image.as_deref().and_then(|url| {
            self.panel_picture(
                format!("{id}-image"),
                url,
                panel.link.clone(),
                &panel.author,
                cx,
            )
        });
        let blocks: Vec<AnyElement> = panel
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(part, block)| {
                self.render_markdown_block(format!("{id}-{part}"), block, &panel.author, cx)
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .text_xs()
            .text_color(rgb(TEXT_SECONDARY))
            .when_some(panel.title.clone(), |el, title| {
                el.child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(crate::single_line(&title)),
                )
            })
            .children(picture)
            .children(blocks)
            .into_any_element()
    }

    /// As wide as the panel. With pictures turned off, it loads only after a click.
    fn panel_picture(
        &self,
        id: String,
        url: &str,
        link: Option<String>,
        author: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = SharedString::from(id);
        if self.settings.chat.images == ChatImages::Off && !self.revealed_images.contains(url) {
            return Some(self.hidden_picture(id, url, cx));
        }
        let slot = self.panel_image(url, author)?;
        let target = link.unwrap_or_else(|| url.to_owned());
        let tooltip = SharedString::from(target.clone());
        let frame = div()
            .id(id)
            .relative()
            .w_full()
            .rounded_md()
            .overflow_hidden()
            .cursor_pointer()
            .tooltip(move |_, cx| Self::tooltip_view(tooltip.clone(), cx))
            .on_click(move |_, _, cx| cx.open_url(&target))
            .children(slot.observer);
        Some(match slot.loaded {
            Some(image) => {
                let size = image.size(0);
                let aspect = size.width.0.max(1) as f32 / size.height.0.max(1) as f32;
                frame
                    .aspect_ratio(aspect)
                    .child(img(image).size_full().object_fit(ObjectFit::Contain))
                    .into_any_element()
            }
            None => frame.h(px(80.)).bg(rgb(BG_BUTTON)).into_any_element(),
        })
    }

    fn render_markdown_block(
        &self,
        id: String,
        block: &Block,
        author: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (kind, segments) = match block {
            Block::Rule => {
                return Some(
                    div()
                        .h(px(1.))
                        .w_full()
                        .bg(rgb(BORDER_SUBTLE))
                        .into_any_element(),
                );
            }
            Block::Image { url, link } => {
                let url = safe_live_media_url(url)?;
                let link = link.as_deref().and_then(web_link);
                return self.panel_picture(id, &url, link, author, cx);
            }
            Block::Text { kind, segments } => (kind, segments),
        };
        let (built, styles) = panel_text(segments, |text| self.build_rich_text(text, false));
        let text = div().min_w_0().flex_1().child(self.linked_text(
            SharedString::from(id),
            built,
            styles,
            cx,
        ));
        let row = div().flex().w_full();
        Some(
            match kind {
                Kind::Paragraph => row.child(text),
                Kind::Heading(level) => row
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .when(*level == 1, |el| el.text_base())
                    .when(*level == 2, |el| el.text_sm())
                    .child(text),
                Kind::Item { depth, marker } => row
                    .gap_1p5()
                    .pl(px(14. * f32::from(*depth)))
                    .child(div().flex_shrink_0().min_w(px(12.)).child(marker.clone()))
                    .child(text),
                Kind::Quote => row
                    .pl_2()
                    .border_l_2()
                    .border_color(rgb(accent::border()))
                    .child(text),
                Kind::Code => row.p_2().rounded_md().bg(rgb(BG_BUTTON)).child(text),
            }
            .into_any_element(),
        )
    }
}

/// Joins the segments. Bare URLs and Nostr references become links as in every other text.
fn panel_text(
    segments: &[Segment],
    mut plain: impl FnMut(&str) -> BuiltRichText,
) -> (BuiltRichText, Vec<(Range<usize>, HighlightStyle)>) {
    let mut joined = BuiltRichText {
        text: String::new(),
        spans: Vec::new(),
    };
    let mut styles = Vec::new();
    for segment in segments {
        let start = joined.text.len();
        let action = segment.link.as_deref().and_then(|link| {
            web_link(link).map(RichLinkAction::Url).or_else(|| {
                // `nostr:` links are only understood by the text parser.
                plain(link).spans.into_iter().next().map(|span| span.action)
            })
        });
        if let Some(action) = action {
            joined.text.push_str(&segment.text);
            joined.spans.push(RichLinkSpan {
                range: start..joined.text.len(),
                action,
            });
        } else if segment.link.is_some() || segment.style.code {
            joined.text.push_str(&segment.text);
        } else {
            let part = plain(&segment.text);
            joined.text.push_str(&part.text);
            joined
                .spans
                .extend(part.spans.into_iter().map(|span| RichLinkSpan {
                    range: start + span.range.start..start + span.range.end,
                    action: span.action,
                }));
        }
        let style = segment.style;
        if style != Default::default() {
            styles.push((
                start..joined.text.len(),
                HighlightStyle {
                    font_weight: style.bold.then_some(FontWeight::BOLD),
                    font_style: style.italic.then_some(gpui::FontStyle::Italic),
                    strikethrough: style.strike.then(|| gpui::StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                    background_color: style.code.then(|| rgba(0xffffff14).into()),
                    ..Default::default()
                },
            ));
        }
    }
    (joined, styles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_styles_cover_the_right_text() {
        let blocks = crate::markdown::parse(
            "**Shöp** [here](https://shop.example) https://b.example/x [bad](file:///etc) `c`",
        );
        let Block::Text { segments, .. } = &blocks[0] else {
            panic!();
        };
        let plain = |text: &str| {
            crate::app::rich_text::build_rich_text(text, false, "", |_| "".into(), |_| None)
        };
        let (built, styles) = panel_text(segments, plain);
        assert_eq!(built.text, "Shöp here b.example/x bad c");
        let linked: Vec<_> = built
            .spans
            .iter()
            .map(|span| (&built.text[span.range.clone()], &span.action))
            .collect();
        assert_eq!(
            linked,
            [
                ("here", &RichLinkAction::Url("https://shop.example/".into())),
                (
                    "b.example/x",
                    &RichLinkAction::Url("https://b.example/x".into())
                ),
            ]
        );
        let styled: Vec<_> = styles.iter().map(|(r, _)| &built.text[r.clone()]).collect();
        assert_eq!(styled, ["Shöp", "c"]);
    }
}
