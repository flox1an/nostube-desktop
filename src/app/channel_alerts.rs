//! Tells the user when a subscribed channel goes live or publishes a video.

use super::system_notice;
use crate::community::channel_alerts::{AlertKind, ChannelAlert, ChannelAlerts};
use crate::community_ui::{fetch_filters_once, now_unix_secs};
use crate::live::discovery::build_live_discovery_filter;
use crate::live::model::{LiveStream, is_live_stream_allowed, merge_live_streams};
use crate::moderation::policy::ModerationSurface;
use crate::moderation::video::assess_video;
use crate::*;
use nostr_sdk::prelude::{Filter, Kind, PublicKey, Timestamp};
use std::collections::{HashMap, HashSet};

const FIRST_LOOK: Duration = Duration::from_secs(20);
const INTERVAL: Duration = Duration::from_secs(150);
const VIDEO_KINDS: [u16; 4] = [21, 22, 34235, 34236];
/// Relays limit how many authors a question may name.
const CHANNELS_PER_FILTER: usize = 200;
/// More than this at once becomes a single message.
const MAX_MESSAGES: usize = 3;

pub(crate) struct AlertState {
    book: ChannelAlerts,
    /// Streams that were on at the last look, by address.
    streams: HashMap<String, LiveStream>,
}

fn state_path() -> std::path::PathBuf {
    crate::paths::data_dir()
        .unwrap_or_else(|| ".".into())
        .join("channel-alerts.json")
}

impl AlertState {
    pub(crate) fn load() -> Self {
        let book = std::fs::read(state_path())
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok());
        Self {
            book: book.unwrap_or_default(),
            streams: HashMap::new(),
        }
    }

    fn save(&self) {
        if let Ok(json) = serde_json::to_vec(&self.book) {
            persist::write_in_background(state_path(), json);
        }
    }
}

struct Look {
    streams: Option<Vec<nostr_sdk::prelude::Event>>,
    videos: Vec<nostr_sdk::prelude::Event>,
}

impl NosTubeApp {
    pub(crate) fn start_channel_alerts(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut wait = FIRST_LOOK;
            loop {
                cx.background_executor().timer(wait).await;
                wait = INTERVAL;
                let Ok(look) = this.update(cx, |this, _| this.look_at_channels()) else {
                    return;
                };
                let Some((ticket, task)) = look else {
                    continue;
                };
                let Ok(look) = task.await else {
                    continue;
                };
                let updated = this.update(cx, |this, cx| {
                    if this.session_state.is_current(&ticket) {
                        this.take_channel_news(look, cx);
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn look_at_channels(
        &mut self,
    ) -> Option<(
        community::session::QueryTicket,
        tokio::task::JoinHandle<Look>,
    )> {
        let owner = self.session_state.scope.pubkey()?.to_owned();
        self.alerts.book.switch_to(&owner);
        let (live, videos) = (self.settings.alert_live, self.settings.alert_videos);
        let now = now_unix_secs();
        let since = if videos {
            self.alerts.book.videos_since(now)
        } else {
            self.alerts.book.skip_videos();
            None
        };
        let channels: Vec<PublicKey> = self
            .community
            .follows
            .followed_pubkeys
            .iter()
            .filter_map(|key| PublicKey::from_hex(key).ok())
            .collect();
        if channels.is_empty() || !(live || videos) {
            return None;
        }
        let relays = self
            .session_state
            .relay_plan(&self.settings.relays)
            .read_relays;
        let task = self.runtime.spawn(async move {
            let groups = || channels.chunks(CHANNELS_PER_FILTER).map(<[_]>::to_vec);
            // Services such as zap.stream publish for the channel and name it.
            let recent = build_live_discovery_filter(now);
            let filters: Vec<Filter> = groups()
                .flat_map(|group| {
                    [
                        recent.clone().authors(group.clone()),
                        recent.clone().pubkeys(group),
                    ]
                })
                .collect();
            let streams = async {
                if live {
                    fetch_filters_once(&relays, filters, 8).await.ok()
                } else {
                    None
                }
            };
            // The local copy already follows the videos of these channels.
            let videos = async {
                let mut found = Vec::new();
                for group in groups().filter(|_| since.is_some()) {
                    let filter = Filter::new()
                        .kinds(VIDEO_KINDS.map(Kind::from_u16))
                        .authors(group)
                        .since(Timestamp::from(since.unwrap_or(now)));
                    found.extend(local_relay::cached(filter).await);
                }
                found
            };
            let (streams, videos) = futures::join!(streams, videos);
            Look { streams, videos }
        });
        Some((self.session_state.current_ticket(), task))
    }

    fn take_channel_news(&mut self, look: Look, cx: &mut Context<Self>) {
        let now = now_unix_secs();
        let community = &self.community;
        let (policy, mutes) = (&community.moderation_policy, &community.mutes);
        let followed: HashSet<String> =
            community.follows.followed_pubkeys.iter().cloned().collect();
        let mut news = Vec::new();
        if let Some(events) = look.streams {
            let mut streams = merge_live_streams(&events, now);
            streams.retain(|stream| {
                is_live_stream_allowed(stream, policy, mutes, ModerationSurface::Subscriptions)
            });
            news.extend(self.alerts.book.streams_on(&streams, &followed, now));
            self.alerts.streams = streams
                .into_iter()
                .map(|stream| (stream.address.clone(), stream))
                .collect();
        }
        let hide_nsfw = self.settings.nsfw_filter.hides();
        let videos: Vec<VideoItem> = look
            .videos
            .iter()
            .filter_map(|event| nostr_feed::parse_video_event_public(event, hide_nsfw, &[]))
            .filter(|video| !assess_video(policy, mutes, video).hidden)
            .collect();
        news.extend(self.alerts.book.videos_published(&videos, &followed, now));
        self.community.index_videos(&videos);
        self.alerts.save();
        self.announce(&news, cx);
    }

    fn announce(&mut self, news: &[ChannelAlert], cx: &mut Context<Self>) {
        if news.is_empty() {
            return;
        }
        let lang = self.settings.language;
        let messages: Vec<(String, String)> = if news.len() > MAX_MESSAGES {
            vec![(
                APP_NAME.to_owned(),
                tf(lang, "alerts.many", &[&news.len().to_string()]),
            )]
        } else {
            news.iter()
                .map(|alert| (self.alert_heading(alert), alert.title.clone()))
                .collect()
        };
        if self.window_inactive {
            for (title, body) in messages {
                system_notice::show(&title, &body);
            }
        } else if let Some((title, body)) = messages.into_iter().next() {
            self.set_notice(truncate_chars(&format!("{title}: {body}"), 90), cx);
        }
        cx.notify();
    }

    fn alert_heading(&self, alert: &ChannelAlert) -> String {
        let (name, _) = self.profile_labels(&alert.channel, None);
        let key = match alert.kind {
            AlertKind::Live => "alerts.is_live",
            AlertKind::Video => "alerts.new_video",
        };
        tf(self.settings.language, key, &[&name])
    }

    fn open_channel_alert(&mut self, alert: ChannelAlert, cx: &mut Context<Self>) {
        self.alerts.book.mark_read(&alert.target);
        self.alerts.save();
        let stream = self.alerts.streams.get(&alert.target).cloned();
        let video = self.community.known_videos.get(&alert.target).cloned();
        match (alert.kind, stream, video) {
            (AlertKind::Live, Some(stream), _) => self.open_live_stream(stream, cx),
            (AlertKind::Video, _, Some(video)) => {
                self.open_video_internal(video, ActiveQueue::GlobalFeed, cx);
            }
            _ => self.open_author(alert.channel, Vec::new(), cx),
        }
        cx.notify();
    }

    pub(crate) fn mark_channel_alerts_read(&mut self) {
        self.alerts.book.mark_all_read();
        self.alerts.save();
    }

    pub(crate) fn render_channel_alerts(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let lang = self.settings.language;
        let alerts = self.alerts.book.alerts().iter().enumerate();
        alerts
            .map(|(index, alert)| {
                let target = alert.clone();
                let (background, border) = if alert.read {
                    (rgb(BG_ELEVATED), rgb(BORDER_SUBTLE))
                } else {
                    (rgba(accent::tint(0x22)), rgb(accent::border()))
                };
                div()
                    .id(("channel-alert", index))
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_3()
                    .rounded_md()
                    .bg(background)
                    .border_1()
                    .border_color(border)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_channel_alert(target.clone(), cx);
                    }))
                    .child(icons::icon(
                        match alert.kind {
                            AlertKind::Live => icons::Icon::Radio,
                            AlertKind::Video => icons::Icon::Play,
                        },
                        16.0,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .truncate()
                                    .child(single_line(&self.alert_heading(alert))),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .truncate()
                                    .child(single_line(&alert.title)),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .children(relative_time_label(alert.at, lang)),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// Turns the alerts of one channel off and on.
    pub(super) fn channel_bell(&self, channel: &str, cx: &mut Context<Self>) -> AnyElement {
        let on = !self.alerts.book.is_muted(channel);
        let hint = if on { "alerts.on" } else { "alerts.off" };
        let channel = channel.to_owned();
        crate::components::icon_toggle_button(
            "channel-bell",
            icons::Icon::Bell,
            14.0,
            on,
            Some(tr(self.settings.language, hint).into()),
            cx.listener(move |this, _, _, cx| {
                this.alerts.book.toggle_muted(&channel);
                this.alerts.save();
                cx.notify();
            }),
        )
    }
}
