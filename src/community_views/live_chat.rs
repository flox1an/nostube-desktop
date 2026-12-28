//! Live chat panel: message rows, zaps, composer and scroll following.

use crate::accent;
use crate::components::primitives::emoji_panel::{EmojiPick, emoji_panel};
use gpui::{HighlightStyle, Hsla};

use super::*;
use crate::community_ui::follow_live_chat;
use crate::icons::Icon;
use crate::live::chat::LiveChatMessage;
use crate::moderation::relatr::{TrustLevel, fetch_scores};
use crate::settings::ChatImages;

const LARGE_ZAP_SATS: u64 = 5_000;
/// Older messages are dropped while following along; "Load older" brings them back.
const MAX_FOLLOWED_MESSAGES: usize = 300;
/// Same six colors, picked the same way, as in the web app: a person has one color in both.
const NAME_COLORS: [u32; 6] = [0xc4b5fd, 0x6ee7b7, 0x7dd3fc, 0xfda4af, 0xfdba74, 0xf0abfc];
/// Blank text that keeps the first line clear of the avatar (1.5 em) and the badge (1 em).
const AVATAR_GAP: &str = "\u{2003}\u{2002}";
const LEFT_TO_RIGHT: &str = "\u{200e}";
const BADGE_GAP: &str = "\u{2003}";

/// A one-time scroll request for the next layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ChatJump {
    Latest,
    /// Puts this message (by event id) at the top.
    Message(String),
}

fn name_color(pubkey: &str) -> u32 {
    let byte = pubkey
        .get(..2)
        .and_then(|hex| usize::from_str_radix(hex, 16).ok())
        .unwrap_or(0);
    NAME_COLORS[byte % NAME_COLORS.len()]
}

/// Accounts without a known score always pass.
fn passes_min_trust(score: Option<f64>, min_percent: u8) -> bool {
    score.is_none_or(|score| score >= f64::from(min_percent) / 100.0)
}

fn chat_time(created_at: u64) -> String {
    i64::try_from(created_at)
        .ok()
        .and_then(|secs| jiff::Timestamp::from_second(secs).ok())
        .map(|at| {
            at.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// Whether a scroll view showed its end. Offsets are negative; the tolerance only absorbs
/// rounding, so that even a slow scroll up is respected.
fn is_scrolled_to_bottom(offset_y: gpui::Pixels, max_offset_y: gpui::Pixels) -> bool {
    max_offset_y + offset_y <= px(0.1)
}

impl NosTubeApp {
    /// Sends one bounded batch of the trust scores that rendering has asked for.
    pub(crate) fn resolve_personal_scores(&mut self, cx: &mut Context<Self>) {
        if !self.wants_personal_scores() {
            self.personal_scores.clear_demand();
            return;
        }
        let me = self.session_state.scope.pubkey();
        let batch = self.personal_scores.take_batch(me, Instant::now());
        if batch.is_empty() {
            return;
        }
        let keys = batch.clone();
        let task = self.runtime.spawn(async move { fetch_scores(&keys).await });
        cx.spawn(async move |this, cx| {
            let answer = match task.await {
                Ok(Ok(found)) => Some(found),
                Ok(Err(err)) => {
                    eprintln!("[trust] {err:#}");
                    None
                }
                Err(_) => None,
            };
            let _ = this.update(cx, |this, cx| {
                let answered = answer.is_some();
                this.personal_scores
                    .finish_batch(batch, answer, Instant::now());
                if answered {
                    this.personal_scores.save();
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Avatar, trust badge, time, name and text run on in one paragraph, as in the web app.
    fn render_chat_message(
        &self,
        msg: &LiveChatMessage,
        score: Option<f64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let appearance = &self.settings.chat;
        let em = f32::from(appearance.font_size);
        let line = em * 1.5;
        let badge = score.filter(|_| appearance.trust_badges);
        let name = self.profile_labels(&msg.pubkey, None).0;

        // Starts left-to-right even for a right-to-left name: the gaps have to stay on the
        // left, under the avatar and the badge.
        let mut lead = String::from(LEFT_TO_RIGHT);
        if appearance.avatars {
            lead.push_str(AVATAR_GAP);
        }
        if badge.is_some() {
            lead.push_str(BADGE_GAP);
        }
        let time_start = lead.len();
        if appearance.timestamps {
            lead.push_str(&chat_time(msg.created_at));
            lead.push(' ');
        }
        let name_range = lead.len()..lead.len() + name.len();
        let color = if appearance.colored_names {
            name_color(&msg.pubkey)
        } else {
            TEXT_PRIMARY
        };
        let styles = [
            (
                time_start..lead.len(),
                HighlightStyle::color(rgb(TEXT_MUTED).into()),
            ),
            (
                name_range,
                HighlightStyle {
                    color: Some(Hsla::from(rgb(color))),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            ),
        ];
        let styles = if appearance.timestamps {
            &styles[..]
        } else {
            &styles[1..]
        };
        let host = self.live_chat_host();
        let (content, pictures) = self.inline_images(
            &format!("live-chat-{}", msg.id),
            &msg.content,
            &msg.pubkey,
            host.as_deref(),
            cx,
        );
        let text = self
            .build_rich_text(&content, false)
            .with_author(&lead, &name, &msg.pubkey);

        div()
            .relative()
            .flex_shrink_0()
            .py(px(2.0))
            .text_size(px(em))
            .line_height(px(line))
            .text_color(rgb(TEXT_PRIMARY))
            .child(self.rich_text_element(
                SharedString::from(format!("live-chat-body-{}", msg.id)),
                text,
                styles,
                cx,
            ))
            .children(pictures)
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .left_0()
                    .h(px(line))
                    .flex()
                    .items_center()
                    .when(appearance.avatars, |el| {
                        let size = em * 1.25;
                        let avatar = crate::render_avatar(
                            &msg.pubkey,
                            self.avatar_image(&msg.pubkey),
                            &name,
                            size,
                            false,
                        );
                        el.child(div().w(px(em * 1.5)).flex().child(self.link_to_profile(
                            SharedString::from(format!("live-chat-avatar-{}", msg.id)),
                            &msg.pubkey,
                            avatar,
                            cx,
                        )))
                    })
                    .when_some(badge, |el, score| {
                        let (color, label) = match TrustLevel::of(score) {
                            TrustLevel::High => (0x22c55e, "live.trust_high"),
                            TrustLevel::Medium => (0xeab308, "live.trust_medium"),
                            TrustLevel::Low => (0xef4444, "live.trust_low"),
                        };
                        let percent = format!("{:.0}", score * 100.0);
                        let tip = tf(lang, label, &[&percent]);
                        el.child(
                            div()
                                .id(SharedString::from(format!("live-chat-trust-{}", msg.id)))
                                .text_color(rgb(color))
                                .tooltip(move |_, cx| Self::tooltip_view(tip.clone(), cx))
                                .child(crate::icons::icon(Icon::Shield, em * 0.85)),
                        )
                    }),
            )
            .into_any_element()
    }

    pub(crate) fn render_chat_zap(
        &self,
        msg: &LiveChatMessage,
        sats: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let appearance = &self.settings.chat;
        let em = f32::from(appearance.font_size);
        let large = sats >= LARGE_ZAP_SATS;
        let host = self.live_chat_host();
        let (content, pictures) = self.inline_images(
            &format!("live-chat-{}", msg.id),
            &msg.content,
            &msg.pubkey,
            host.as_deref(),
            cx,
        );
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .my_1()
            .px_3()
            .py_2()
            .rounded_lg()
            .border_1()
            .border_color(rgba(if large { 0xf59e0bb3 } else { 0xf59e0b4d }))
            .bg(rgba(if large { 0xf59e0b33 } else { 0xf59e0b1a }))
            .text_size(px(em))
            .line_height(px(em * 1.5))
            .text_color(rgb(TEXT_PRIMARY))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(self.profile_link(
                        SharedString::from(format!("live-chat-zap-author-{}", msg.id)),
                        &msg.pubkey,
                        None,
                        em * 1.25,
                        cx,
                    )))
                    .when(appearance.timestamps, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(chat_time(msg.created_at)),
                        )
                    })
                    .child(crate::components::zap_badge(sats)),
            )
            .when(!content.trim().is_empty(), |el| {
                el.child(self.render_rich_text(
                    SharedString::from(format!("live-chat-body-{}", msg.id)),
                    &content,
                    false,
                    cx,
                ))
            })
            .children(pictures)
            .into_any_element()
    }

    fn live_chat_host(&self) -> Option<String> {
        self.community
            .active_live_stream
            .as_ref()
            .map(|stream| stream.host_pubkey.clone())
    }

    /// The stream's own relays carry its chat; the user's relays may have it too.
    pub(super) fn live_chat_relays(&self) -> Vec<String> {
        let mut relays = self
            .session_state
            .relay_plan(&self.settings.relays)
            .read_relays;
        if let Some(stream) = &self.community.active_live_stream {
            for relay in &stream.relays {
                if !relays.contains(relay) {
                    relays.push(relay.clone());
                }
            }
        }
        relays
    }

    /// Loads the newest messages of the open stream, or the page before `until`.
    pub(crate) fn load_live_chat(&mut self, until: Option<u64>, cx: &mut Context<Self>) {
        let Some(address) = self
            .community
            .active_live_stream
            .as_ref()
            .map(|stream| stream.address.clone())
        else {
            return;
        };
        let sub_id = self.community.live_chat.open_stream(address.clone());
        let relays = self.live_chat_relays();
        self.community.live_chat_loading = true;
        let task = self
            .runtime
            .spawn(async move { fetch_live_chat(address, until, relays).await });
        cx.spawn(async move |this, cx| {
            let Ok(result) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.community.live_chat_loading = false;
                if let Ok(events) = result {
                    // Older messages push the others down: keep the one at the top there.
                    let reading = (until.is_some()
                        && !this.community.live_chat.should_auto_scroll())
                    .then(|| this.top_chat_message_id())
                    .flatten();
                    if this.ingest_live_chat(sub_id, &events) > 0
                        && let Some(id) = reading
                    {
                        this.live_chat_jump = Some(ChatJump::Message(id));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn top_chat_message_id(&self) -> Option<String> {
        let top = self.live_chat_scroll_handle.top_item();
        let message = self.visible_chat_messages().nth(top);
        message.map(|(msg, _)| msg.id.clone())
    }

    fn ingest_live_chat(&mut self, sub_id: u64, events: &[nostr_sdk::prelude::Event]) -> usize {
        let blocked = self
            .community
            .moderation_policy
            .self_reported_illegal_pubkeys
            .clone();
        self.community.live_chat.ingest_events(
            sub_id,
            events,
            now_unix_secs(),
            &self.community.mutes,
            &blocked,
        )
    }

    /// Adds messages as they are written, for as long as the stream is open.
    pub(crate) fn follow_live_chat_stream(&mut self, cx: &mut Context<Self>) {
        let sub_id = self.community.live_chat.subscription_id;
        let address = self.community.live_chat.stream_address.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        self.runtime
            .spawn(follow_live_chat(address, self.live_chat_relays(), tx));
        self._live_chat_task = Some(cx.spawn(async move |this, cx| {
            while let Some(event) = rx.recv().await {
                let mut events = vec![event];
                while let Ok(event) = rx.try_recv() {
                    events.push(event);
                }
                let updated = this.update(cx, |this, cx| {
                    this.follow_raids(sub_id, &events, cx);
                    if this.ingest_live_chat(sub_id, &events) > 0 {
                        // Not under someone reading older messages.
                        if this.community.live_chat.should_auto_scroll() {
                            this.community
                                .live_chat
                                .trim_to_newest(MAX_FOLLOWED_MESSAGES);
                        }
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    /// Keeps the chat on its newest message unless the user has scrolled up. Called before
    /// each layout: the handle still describes the last frame, so messages added since then
    /// don't count as scrolled away. A request made while the chat is closed takes effect
    /// when it opens, which therefore always starts at the bottom.
    pub(crate) fn follow_live_chat(&mut self, chat_open: bool) {
        let jump = self.live_chat_jump.take();
        if chat_open && let Some(ChatJump::Message(id)) = &jump {
            let row = self.visible_chat_messages().position(|(m, _)| m.id == *id);
            if let Some(row) = row {
                self.community.live_chat.set_at_bottom(false);
                self.live_chat_scroll_handle.scroll_to_top_of_item(row);
                return;
            }
        }
        let handle = &self.live_chat_scroll_handle;
        let chat = &mut self.community.live_chat;
        chat.set_at_bottom(
            !chat_open
                || jump == Some(ChatJump::Latest)
                || is_scrolled_to_bottom(handle.offset().y, handle.max_offset().y),
        );
        if chat.should_auto_scroll() {
            handle.scroll_to_bottom();
        }
    }

    fn wants_personal_scores(&self) -> bool {
        let chat = &self.settings.chat;
        chat.trust_badges || chat.min_trust_percent > 0 || chat.images == ChatImages::Trusted
    }

    /// The messages to show, with the known trust score of their authors. Mutes are checked
    /// here too, because they can change while the chat is open.
    fn visible_chat_messages(&self) -> impl Iterator<Item = (&LiveChatMessage, Option<f64>)> {
        let me = self.session_state.scope.pubkey();
        let host = self
            .community
            .active_live_stream
            .as_ref()
            .map(|stream| stream.host_pubkey.as_str());
        let blocked = &self
            .community
            .moderation_policy
            .self_reported_illegal_pubkeys;
        let min_trust = self.settings.chat.min_trust_percent;
        let wants_scores = self.wants_personal_scores();
        self.community
            .live_chat
            .messages
            .iter()
            .filter_map(move |msg| {
                let author = msg.pubkey.as_str();
                if blocked.contains(author)
                    || self
                        .community
                        .mutes
                        .is_chat_message_muted(&msg.id, author, &msg.content)
                {
                    return None;
                }
                // Never ask about the user's own account: it would tell the service who asks.
                if !wants_scores || msg.zap_amount_sats.is_some() || me == Some(author) {
                    return Some((msg, None));
                }
                let score = self.personal_scores.get(author);
                (host == Some(author) || passes_min_trust(score, min_trust)).then_some((msg, score))
            })
    }

    pub(crate) fn render_live_chat_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let zap_button = self
            .community
            .active_live_stream
            .as_ref()
            .and_then(crate::app::zaps::live_zap_target)
            .map(|target| {
                self.render_zap_button(
                    "live-chat-zap",
                    target,
                    crate::app::zaps::ZapButtonStyle::Row,
                    cx,
                )
            });
        let chat_draft = self
            .session_state
            .scope
            .pubkey()
            .map(|pk| {
                self.community
                    .live_chat_drafts
                    .get_draft(&crate::live::chat::LiveChatDraftKey {
                        owner_pubkey: pk.to_string(),
                        stream_address: self.community.live_chat.stream_address.clone(),
                    })
                    .to_string()
            })
            .unwrap_or_default();

        let mut chat_rows: Vec<AnyElement> = self
            .visible_chat_messages()
            .map(|(msg, score)| match msg.zap_amount_sats {
                Some(sats) => self.render_chat_zap(msg, sats, cx),
                None => self.render_chat_message(msg, score, cx),
            })
            .collect();
        chat_rows.extend(self.render_own_chat_zap(cx));
        let show_jump = !chat_rows.is_empty() && !self.community.live_chat.should_auto_scroll();

        div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_col()
            .p_3()
            .gap_2()
            .when(!self.community.live_chat.stream_address.is_empty(), |el| {
                let oldest = self.community.live_chat.oldest_cursor();
                el.child(
                    div().flex().flex_row().justify_end().child(
                        div()
                            .id("chat-load-older")
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(rgb(BG_BUTTON))
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.load_live_chat(oldest, cx);
                            }))
                            .child(tr(lang, "live.chat_load_older")),
                    ),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(
                        div()
                            .id("live-chat-messages")
                            .track_scroll(&self.live_chat_scroll_handle)
                            .size_full()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .when(chat_rows.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(tr(lang, "live.chat_empty")),
                                )
                            })
                            // Direct children: jumping to a message counts them.
                            .children(chat_rows),
                    )
                    .when(show_jump, |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom_2()
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .id("live-chat-jump-latest")
                                        .occlude()
                                        .px_3()
                                        .py_1()
                                        .rounded_full()
                                        .shadow_md()
                                        .bg(rgb(accent::fill()))
                                        .hover(|s| s.bg(rgb(accent::hover())))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(accent::on_fill()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.live_chat_jump = Some(ChatJump::Latest);
                                            cx.notify();
                                        }))
                                        .child(crate::icons::icon(Icon::ArrowDown, 12.0))
                                        .child(tr(lang, "live.chat_jump_latest")),
                                ),
                        )
                    }),
            )
            .child(if self.session_state.scope.pubkey().is_none() {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("chat-guest-signin")
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py_1p5()
                            .rounded_md()
                            .bg(rgba(accent::tint(0x24)))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(accent::text()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_login_panel_for(Some(LoginReason::LiveChat), cx);
                            }))
                            .child(tr(lang, "live.chat_guest")),
                    )
                    .children(zap_button)
                    .into_any_element()
            } else {
                let focused = matches!(self.community.active_input, ActiveCommunityInput::LiveChat);
                let chat_in_flight = self.chat_in_flight();
                let can_send = !chat_in_flight && !chat_draft.trim().is_empty();
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child({
                        let mut buf = self.community.live_chat_editor.clone();
                        buf.sync_text(&chat_draft);
                        if chat_in_flight {
                            crate::ui_controls::text_input_disabled(
                                "live-chat-input",
                                &buf,
                                tr(lang, "live.chat_placeholder"),
                                true,
                            )
                        } else {
                            crate::ui_controls::text_input(
                                "live-chat-input",
                                &buf,
                                tr(lang, "live.chat_placeholder"),
                                focused,
                                true,
                            )
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.blur_community_input(ActiveCommunityInput::LiveChat, cx);
                            }))
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.search_focused = false;
                                    this.community.active_input = ActiveCommunityInput::LiveChat;
                                    this.focus_handle.focus(window, cx);
                                    cx.notify();
                                },
                            ))
                        }
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.render_chat_emoji_button(chat_in_flight, cx))
                            .child(div().flex_1())
                            .children(zap_button)
                            .child(
                                div()
                                    .id("live-chat-send")
                                    .flex_shrink_0()
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .map(|el| {
                                        if can_send {
                                            el.bg(rgb(accent::fill()))
                                                .hover(|s| s.bg(rgb(accent::hover())))
                                                .cursor_pointer()
                                                .text_color(rgb(accent::on_fill()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.submit_live_chat(cx);
                                                }))
                                        } else {
                                            el.bg(rgb(BG_BUTTON))
                                                .opacity(0.6)
                                                .cursor_default()
                                                .text_color(rgb(TEXT_MUTED))
                                        }
                                    })
                                    .child(if chat_in_flight {
                                        tr(lang, "delivery.sending").to_string()
                                    } else {
                                        format!("{} ⌘↵", tr(lang, "live.chat_send"))
                                    }),
                            ),
                    )
                    .children(
                        (!chat_in_flight)
                            .then_some(self.chat_emoji_category)
                            .flatten()
                            .map(|category| {
                                let app = cx.entity();
                                emoji_panel(category, move |pick, window, cx| {
                                    app.update(cx, |this, cx| {
                                        this.pick_chat_emoji(pick, window, cx)
                                    });
                                })
                            }),
                    )
                    .into_any_element()
            })
            .into_any_element()
    }

    /// Whether a message for the current live chat is being signed or sent.
    pub(crate) fn chat_in_flight(&self) -> bool {
        let key = format!("chat:{}", self.community.live_chat.stream_address);
        self.community
            .delivery
            .get(&key)
            .is_some_and(|op| matches!(op.phase, OperationPhase::Signing | OperationPhase::Sending))
    }

    fn render_chat_emoji_button(&self, disabled: bool, cx: &Context<Self>) -> AnyElement {
        let open = !disabled && self.chat_emoji_category.is_some();
        let tip: SharedString = tr(self.settings.language, "live.chat_emoji").into();
        div()
            .id("live-chat-emoji")
            .p_1()
            .rounded_md()
            .text_color(rgb(if open { accent::text() } else { TEXT_MUTED }))
            .when(disabled, |el| el.opacity(0.5).cursor_default())
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .when(open, |el| el.bg(rgba(accent::tint(0x33))))
                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                    .tooltip(move |_, cx| Self::tooltip_view(tip.clone(), cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.chat_emoji_category = match this.chat_emoji_category {
                            Some(_) => None,
                            None => Some(0),
                        };
                        cx.notify();
                    }))
            })
            .child(crate::icons::icon(Icon::Smile, 16.0))
            .into_any_element()
    }

    /// Puts an emoji at the caret of the chat input. The panel stays open for more.
    fn pick_chat_emoji(
        &mut self,
        pick: EmojiPick,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.chat_in_flight() {
            return;
        }
        match pick {
            EmojiPick::Category(category) => self.chat_emoji_category = Some(category),
            EmojiPick::Emoji(emoji) => {
                self.search_focused = false;
                self.community.active_input = ActiveCommunityInput::LiveChat;
                self.with_community_editor(|editor| {
                    editor.commit_text(None, emoji, crate::text_edit::MULTILINE);
                });
                self.focus_handle.focus(window, cx);
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_end_of_the_chat_counts_as_bottom() {
        assert!(is_scrolled_to_bottom(px(-500.0), px(500.0)));
        assert!(is_scrolled_to_bottom(px(-499.95), px(500.0)));
        assert!(!is_scrolled_to_bottom(px(-499.0), px(500.0)));
        assert!(!is_scrolled_to_bottom(px(0.0), px(500.0)));
        // Nothing to scroll: new messages must be followed.
        assert!(is_scrolled_to_bottom(px(0.0), px(0.0)));
    }

    #[test]
    fn name_colors_match_the_web_app() {
        assert_eq!(name_color("00ff"), NAME_COLORS[0]);
        assert_eq!(name_color("07ff"), NAME_COLORS[1]);
        assert_eq!(name_color("ffaa"), NAME_COLORS[3]);
        assert_eq!(name_color(""), NAME_COLORS[0]);
    }

    #[test]
    fn unscored_accounts_pass_the_trust_minimum() {
        assert!(passes_min_trust(None, 70));
        assert!(passes_min_trust(Some(0.7), 70));
        assert!(!passes_min_trust(Some(0.69), 70));
        assert!(passes_min_trust(Some(0.0), 0));
    }

    #[test]
    fn chat_time_is_hours_and_minutes() {
        let time = chat_time(1_700_000_000);
        assert_eq!((time.len(), &time[2..3]), (5, ":"));
        assert_eq!(chat_time(u64::MAX), "");
    }
}
