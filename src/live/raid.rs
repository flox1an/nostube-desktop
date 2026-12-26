//! zap.stream sends a separate, signed event when the host hands off viewers.
use super::model::{
    KIND_LIVE_EVENT, LiveStream, LiveStreamStatus, merge_live_streams, safe_live_relay,
};
use nostr_sdk::prelude::{Event, Filter, Kind, PublicKey};
use std::collections::HashMap;

pub const KIND_RAID: u16 = 1312;
const WINDOW: u64 = 60;

#[derive(Debug, Clone, Default)]
pub struct Raids {
    latest: HashMap<String, u64>,
}

pub struct Raid {
    source: String,
    created: u64,
    target: String,
    pub filter: Filter,
    pub relay: Option<String>,
}

fn marked_address<'a>(event: &'a Event, marker: &str) -> Option<&'a [String]> {
    let mut tags =
        event.tags.iter().map(|t| t.as_slice()).filter(|t| {
            t.first().is_some_and(|s| s == "a") && t.get(3).is_some_and(|s| s == marker)
        });
    let tag = tags.next()?;
    tags.next().is_none().then_some(tag)
}

impl Raids {
    pub fn accept(&mut self, stream: &LiveStream, event: &Event, now: u64) -> Option<Raid> {
        let created = event.created_at.as_secs();
        if event.kind.as_u16() != KIND_RAID
            || !matches!(
                stream.status,
                LiveStreamStatus::Live | LiveStreamStatus::Stale
            )
            || now.abs_diff(created) >= WINDOW
            || self
                .latest
                .get(&stream.address)
                .is_some_and(|last| *last >= created)
            || marked_address(event, "root")?[1] != stream.address
        {
            return None;
        }
        let signer = event.pubkey.to_hex();
        if signer != stream.host_pubkey && signer != stream.publisher_pubkey {
            return None;
        }
        event.verify().ok()?;
        let tag = marked_address(event, "mention")?;
        let target = &tag[1];
        let mut parts = target.splitn(3, ':');
        let kind = parts.next()?.parse::<u16>().ok()?;
        let author = PublicKey::from_hex(parts.next()?).ok()?;
        let id = parts.next()?;
        if kind != KIND_LIVE_EVENT
            || id.is_empty()
            || id.len() > 255
            || target == &stream.address
            || target != &format!("{kind}:{}:{id}", author.to_hex())
        {
            return None;
        }
        self.latest.retain(|_, t| now.abs_diff(*t) < WINDOW);
        self.latest.insert(stream.address.clone(), created);
        Some(Raid {
            source: stream.address.clone(),
            created,
            target: target.clone(),
            filter: Filter::new()
                .kind(Kind::from_u16(kind))
                .author(author)
                .identifier(id)
                .limit(1),
            relay: safe_live_relay(&tag[2]),
        })
    }

    pub fn still_current(&self, raid: &Raid, stream: &LiveStream, now: u64) -> bool {
        stream.address == raid.source
            && now.abs_diff(raid.created) < WINDOW
            && self.latest.get(&raid.source) == Some(&raid.created)
    }
}

impl Raid {
    pub fn resolve(&self, events: &[Event], now: u64) -> Option<LiveStream> {
        merge_live_streams(events, now).into_iter().find(|s| {
            s.address == self.target
                && s.status == LiveStreamStatus::Live
                && s.streaming_url.is_some()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::model::parse_live_stream;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Tag, Timestamp};

    const NOW: u64 = 1_800_000_000;

    fn signed(keys: &Keys, kind: u16, time: u64, tags: &[&[&str]]) -> Event {
        EventBuilder::new(Kind::from_u16(kind), "")
            .tags(tags.iter().map(|t| Tag::parse(t.iter().copied()).unwrap()))
            .custom_created_at(Timestamp::from(time))
            .finalize(keys)
            .unwrap()
    }

    fn announcement(keys: &Keys, id: &str, status: &str, time: u64) -> Event {
        signed(
            keys,
            KIND_LIVE_EVENT,
            time,
            &[
                &["d", id],
                &["status", status],
                &["streaming", "https://example.com/live.m3u8"],
            ],
        )
    }

    fn handoff(keys: &Keys, from: &str, to: &str, time: u64) -> Event {
        signed(
            keys,
            KIND_RAID,
            time,
            &[
                &["a", from, "", "root"],
                &["a", to, "wss://relay.example.com", "mention"],
            ],
        )
    }

    #[test]
    fn host_can_redirect_once_and_only_to_the_latest_live_revision() {
        let publisher = Keys::generate();
        let host = Keys::generate();
        let mut source =
            parse_live_stream(&announcement(&publisher, "a", "live", NOW), NOW).unwrap();
        source.host_pubkey = host.public_key().to_hex();
        let live = announcement(&publisher, "b:2", "live", NOW - 1);
        let target = parse_live_stream(&live, NOW).unwrap();
        let event = handoff(&host, &source.address, &target.address, NOW);
        let mut raids = Raids::default();
        let raid = raids.accept(&source, &event, NOW).unwrap();
        assert_eq!(raid.relay.as_deref(), Some("wss://relay.example.com/"));
        assert!(raid.filter.match_event(&live, Default::default()));
        assert_eq!(
            raid.resolve(std::slice::from_ref(&live), NOW),
            Some(target.clone())
        );
        let ended = announcement(&publisher, "b:2", "ended", NOW);
        assert!(raid.resolve(&[live, ended], NOW).is_none());
        assert!(raids.accept(&source, &event, NOW).is_none());
        assert!(raids.still_current(&raid, &source, NOW + 59));
        assert!(!raids.still_current(&raid, &target, NOW));
        let next = handoff(&publisher, &source.address, &target.address, NOW + 1);
        assert!(raids.accept(&source, &next, NOW + 1).is_some());
        assert!(!raids.still_current(&raid, &source, NOW + 1));
    }

    #[test]
    fn rejects_spoofed_incoming_expired_self_and_non_stream_raids() {
        let host = Keys::generate();
        let source = parse_live_stream(&announcement(&host, "a", "live", NOW), NOW).unwrap();
        let a = &source.address;
        let b = format!("30311:{}:b", host.public_key().to_hex());
        let mut forged = handoff(&host, a, &b, NOW);
        forged.content.push('!');
        for event in [
            forged,
            handoff(&Keys::generate(), a, &b, NOW),
            handoff(&host, &b, a, NOW),
            handoff(&host, a, &b, NOW - 60),
            handoff(&host, a, &b, NOW + 60),
            handoff(&host, a, a, NOW),
            handoff(&host, a, &b.replace("30311", "30023"), NOW),
        ] {
            assert!(Raids::default().accept(&source, &event, NOW).is_none());
        }
    }
}
