//! Which news from subscribed channels the user has not been told about yet.

use crate::live::model::{LiveStream, LiveStreamStatus};
use crate::nostr_feed::VideoItem;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};

const MAX_ALERTS: usize = 50;
/// A stream that was away for a shorter time than this is still the same one: relays do not
/// answer every time.
const SAME_STREAM_SECS: u64 = 30 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlertKind {
    Live,
    Video,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelAlert {
    pub kind: AlertKind,
    pub channel: String,
    pub title: String,
    /// Address of the stream, or canonical key of the video.
    pub target: String,
    pub at: u64,
    pub read: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LastStream {
    address: String,
    starts_at: Option<u64>,
    seen_at: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelAlerts {
    /// The account these belong to.
    owner: String,
    muted: BTreeSet<String>,
    streams: BTreeMap<String, LastStream>,
    /// Whether `streams` holds what was on when the app first looked.
    looked: bool,
    /// Videos up to this time are not news.
    videos_since: u64,
    alerts: Vec<ChannelAlert>,
}

impl ChannelAlerts {
    /// Another account follows other channels: what was known does not count for it.
    pub fn switch_to(&mut self, owner: &str) {
        if self.owner != owner {
            *self = Self {
                owner: owner.to_owned(),
                muted: std::mem::take(&mut self.muted),
                ..Self::default()
            };
        }
    }

    pub fn alerts(&self) -> &[ChannelAlert] {
        &self.alerts
    }

    pub fn is_muted(&self, channel: &str) -> bool {
        self.muted.contains(channel)
    }

    pub fn toggle_muted(&mut self, channel: &str) {
        if !self.muted.remove(channel) {
            self.muted.insert(channel.to_owned());
        }
    }

    pub fn mark_read(&mut self, target: &str) {
        for alert in &mut self.alerts {
            alert.read |= alert.target == target;
        }
    }

    pub fn mark_all_read(&mut self) {
        for alert in &mut self.alerts {
            alert.read = true;
        }
    }

    /// Takes the streams that are on, and returns those that have just started. The very
    /// first time there are none: what was on before is not news.
    pub fn streams_on(
        &mut self,
        streams: &[LiveStream],
        followed: &HashSet<String>,
        now: u64,
    ) -> Vec<ChannelAlert> {
        let first_look = !std::mem::replace(&mut self.looked, true);
        self.streams.retain(|host, _| followed.contains(host));
        let mut news = Vec::new();
        for stream in streams {
            let host = &stream.host_pubkey;
            if stream.status != LiveStreamStatus::Live || !followed.contains(host) {
                continue;
            }
            let known = self.streams.insert(
                host.clone(),
                LastStream {
                    address: stream.address.clone(),
                    starts_at: stream.starts_at,
                    seen_at: now,
                },
            );
            let known = known.is_some_and(|last| {
                now.saturating_sub(last.seen_at) < SAME_STREAM_SECS
                    || (last.address == stream.address && last.starts_at == stream.starts_at)
            });
            if !known && !first_look && !self.is_muted(host) {
                news.push(ChannelAlert {
                    kind: AlertKind::Live,
                    channel: host.clone(),
                    title: stream.title.trim().to_owned(),
                    target: stream.address.clone(),
                    at: now,
                    read: false,
                });
            }
        }
        self.remember(&news);
        news
    }

    /// From when on videos are news. None the first time.
    pub fn videos_since(&mut self, now: u64) -> Option<u64> {
        if self.videos_since == 0 {
            self.videos_since = now;
            return None;
        }
        Some(self.videos_since)
    }

    /// While these alerts are off, nothing piles up for later.
    pub fn skip_videos(&mut self) {
        self.videos_since = 0;
    }

    /// Takes the newest videos of the channels, and returns those that are news. The time a
    /// video was published counts, not when it was last changed.
    pub fn videos_published(
        &mut self,
        videos: &[VideoItem],
        followed: &HashSet<String>,
        now: u64,
    ) -> Vec<ChannelAlert> {
        let since = self.videos_since;
        let mut news: Vec<ChannelAlert> = Vec::new();
        for video in videos {
            let target = video.video_ref().canonical_key();
            let is_news = video.published_at > since
                && video.published_at <= now
                && followed.contains(&video.pubkey)
                && !self.is_muted(&video.pubkey)
                && !self
                    .alerts
                    .iter()
                    .chain(&news)
                    .any(|alert| alert.target == target);
            if is_news {
                news.push(ChannelAlert {
                    kind: AlertKind::Video,
                    channel: video.pubkey.clone(),
                    title: video.title.trim().to_owned(),
                    target,
                    at: video.published_at,
                    read: false,
                });
            }
        }
        self.remember(&news);
        news
    }

    fn remember(&mut self, news: &[ChannelAlert]) {
        self.alerts.extend(news.iter().cloned());
        self.alerts.sort_by_key(|alert| std::cmp::Reverse(alert.at));
        self.alerts.truncate(MAX_ALERTS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::model::merge_live_streams;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};

    const NOW: u64 = 2_000_000_000;

    fn stream(host: &Keys, id: &str, status: &str) -> LiveStream {
        let tags = [
            ["d", id],
            ["title", " Hello "],
            ["status", status],
            ["starts", "1999999000"],
            ["streaming", "https://example.com/a.m3u8"],
        ];
        let event = EventBuilder::new(Kind::from_u16(30311), "")
            .tags(tags.map(|tag| Tag::parse(tag).unwrap()))
            .custom_created_at(Timestamp::from(NOW))
            .finalize(host)
            .unwrap();
        merge_live_streams(&[event], NOW).remove(0)
    }

    fn video(channel: &str, id: &str, published_at: u64) -> VideoItem {
        let mut video =
            crate::app::video_helpers::adhoc_video_from_local_path(std::path::Path::new("/a.mp4"));
        video.id = id.to_owned();
        video.pubkey = channel.to_owned();
        video.kind = 21;
        video.published_at = published_at;
        video
    }

    fn follow(keys: &[&Keys]) -> HashSet<String> {
        keys.iter().map(|k| k.public_key().to_hex()).collect()
    }

    #[test]
    fn a_stream_is_news_once() {
        let (host, stranger) = (Keys::generate(), Keys::generate());
        let followed = follow(&[&host]);
        let mut alerts = ChannelAlerts::default();
        let first = [stream(&host, "1", "live"), stream(&stranger, "1", "live")];
        // On before the app looked for the first time.
        assert!(alerts.streams_on(&first, &followed, NOW).is_empty());
        // Hours later the same stream is still on, for example after a restart.
        let later = NOW + 4 * 3600;
        assert!(alerts.streams_on(&first, &followed, later).is_empty());
        // The stream drops out and comes back under a new address: no news.
        assert!(alerts.streams_on(&[], &followed, later + 120).is_empty());
        let next = [stream(&host, "2", "live")];
        assert!(alerts.streams_on(&next, &followed, later + 240).is_empty());
        // The next day.
        let planned = [stream(&host, "3", "planned")];
        assert!(
            alerts
                .streams_on(&planned, &followed, later + 86_400)
                .is_empty()
        );
        let news = alerts.streams_on(&[stream(&host, "3", "live")], &followed, later + 86_400);
        assert_eq!(news.len(), 1);
        assert_eq!(news[0].title, "Hello");
        assert_eq!(alerts.alerts(), news);
    }

    #[test]
    fn muted_channels_and_other_accounts_stay_quiet() {
        let host = Keys::generate();
        let followed = follow(&[&host]);
        let hex = host.public_key().to_hex();
        let mut alerts = ChannelAlerts::default();
        alerts.switch_to("a");
        alerts.streams_on(&[], &followed, NOW);
        alerts.toggle_muted(&hex);
        let on = [stream(&host, "1", "live")];
        assert!(alerts.streams_on(&on, &followed, NOW).is_empty());
        // Turning alerts on again does not announce what is already on.
        alerts.toggle_muted(&hex);
        assert!(alerts.streams_on(&on, &followed, NOW + 60).is_empty());
        alerts.switch_to("b");
        assert!(alerts.streams_on(&on, &followed, NOW + 90).is_empty());
    }

    #[test]
    fn only_videos_published_since_the_last_look_are_news() {
        let host = Keys::generate();
        let followed = follow(&[&host]);
        let hex = host.public_key().to_hex();
        let mut alerts = ChannelAlerts::default();
        assert_eq!(alerts.videos_since(NOW), None);
        assert_eq!(alerts.videos_since(NOW + 60), Some(NOW));
        let videos = [
            video(&hex, "old", NOW - 5),
            video(&hex, "new", NOW + 5),
            video(&hex, "new", NOW + 5),
            video(&hex, "future", NOW + 900),
            video("stranger", "other", NOW + 5),
        ];
        let news = alerts.videos_published(&videos, &followed, NOW + 60);
        assert_eq!(news.len(), 1);
        assert_eq!(news[0].kind, AlertKind::Video);
        assert!(
            alerts
                .videos_published(&videos, &followed, NOW + 120)
                .is_empty()
        );
        alerts.mark_all_read();
        assert!(alerts.alerts()[0].read);
        alerts.skip_videos();
        assert_eq!(alerts.videos_since(NOW + 200), None);
    }
}
