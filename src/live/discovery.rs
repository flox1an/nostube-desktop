#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

use nostr_sdk::prelude::{Event, Filter, Kind, PublicKey, Timestamp};

use crate::live::model::{
    KIND_LIVE_EVENT, LiveStream, LiveStreamStatus, effective_status, is_live_stream_allowed,
    parse_live_stream,
};
use crate::moderation::mutes::MuteListState;
use crate::moderation::policy::{ModerationPolicy, ModerationSurface};

/// Lookback window for live discovery subscriptions (last 24 hours).
pub const LIVE_LOOKBACK_SECS: u64 = 24 * 3600;

/// Most live events requested at once; the newest ones win.
const DISCOVERY_LIMIT: usize = 300;

const CHANNEL_LIMIT: usize = 30;

/// Builds the NIP-53 kind 30311 relay filter for the last 24 hours.
pub fn build_live_discovery_filter(now_secs: u64) -> Filter {
    Filter::new()
        .kind(Kind::from_u16(KIND_LIVE_EVENT))
        .since(Timestamp::from(now_secs.saturating_sub(LIVE_LOOKBACK_SECS)))
        .limit(DISCOVERY_LIMIT)
}

/// Requests the recent streams of one channel: published by it, or by a service that names
/// it as a participant.
pub fn build_channel_live_filters(pubkey: &str, now_secs: u64) -> Vec<Filter> {
    let Ok(author) = PublicKey::from_hex(pubkey) else {
        return Vec::new();
    };
    let recent = build_live_discovery_filter(now_secs).limit(CHANNEL_LIMIT);
    vec![recent.clone().author(author), recent.pubkey(author)]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveDiscoveryPhase {
    Idle,
    LoadingInitial,
    Live,
    Empty,
    Error(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveDiscoveryGroups {
    pub live_now: Vec<LiveStream>,
    pub planned: Vec<LiveStream>,
    pub ended: Vec<LiveStream>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LiveSubscriptionHandle {
    pub active: bool,
    pub subscription_id: u64,
}

impl LiveSubscriptionHandle {
    pub fn stop(&mut self) {
        self.active = false;
    }
}

/// Manages live discovery lifecycle, address-level deduplication, moderation
/// filtering, and subscription teardown.
#[derive(Clone, Debug)]
pub struct LiveDiscoveryState {
    phase: LiveDiscoveryPhase,
    subscription: LiveSubscriptionHandle,
    next_subscription_id: u64,
    initial_load_complete: bool,
    streams: HashMap<String, LiveStream>,
}

impl Default for LiveDiscoveryState {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveDiscoveryState {
    pub fn new() -> Self {
        Self {
            phase: LiveDiscoveryPhase::Idle,
            subscription: LiveSubscriptionHandle::default(),
            next_subscription_id: 0,
            initial_load_complete: false,
            streams: HashMap::new(),
        }
    }

    pub fn phase(&self) -> &LiveDiscoveryPhase {
        &self.phase
    }

    pub fn subscription(&self) -> &LiveSubscriptionHandle {
        &self.subscription
    }

    pub fn is_loading_initial(&self) -> bool {
        matches!(self.phase, LiveDiscoveryPhase::LoadingInitial)
    }

    /// Starts a fresh initial load subscription, stopping any previous active
    /// handle and returning the new subscription ID.
    pub fn begin_initial_load(&mut self) -> u64 {
        self.subscription.stop();
        self.next_subscription_id = self.next_subscription_id.saturating_add(1);
        let id = self.next_subscription_id;
        self.subscription = LiveSubscriptionHandle {
            active: true,
            subscription_id: id,
        };
        self.initial_load_complete = false;
        self.streams.clear();
        self.phase = LiveDiscoveryPhase::LoadingInitial;
        id
    }

    /// Marks the initial load (EOSE) complete for `subscription_id`, moving
    /// the phase to `Live` or `Empty` based on allowed visible streams.
    /// Returns `false` if `subscription_id` is stale or inactive.
    pub fn finish_initial_load(
        &mut self,
        subscription_id: u64,
        now_secs: u64,
        policy: &ModerationPolicy,
        mutes: &MuteListState,
    ) -> bool {
        if !self.is_active_subscription(subscription_id) {
            return false;
        }
        self.initial_load_complete = true;
        self.refresh_phase(now_secs, policy, mutes);
        true
    }

    /// Ingests kind 30311 events for `subscription_id`, strictly deduplicating
    /// by `stream.address` (keeping newest `(updated_at, event_id)`).
    /// Ignores late updates from stopped or superseded subscription IDs.
    /// Returns the number of streams inserted or replaced.
    pub fn ingest_events(
        &mut self,
        subscription_id: u64,
        events: &[Event],
        now_secs: u64,
        policy: &ModerationPolicy,
        mutes: &MuteListState,
    ) -> usize {
        if !self.is_active_subscription(subscription_id) {
            return 0;
        }

        let mut updated = 0usize;
        for event in events {
            let Some(stream) = parse_live_stream(event, now_secs) else {
                continue;
            };
            let replace = match self.streams.get(&stream.address) {
                None => true,
                Some(existing) => {
                    (stream.updated_at, stream.event_id.as_str())
                        > (existing.updated_at, existing.event_id.as_str())
                }
            };
            if replace {
                self.streams.insert(stream.address.clone(), stream);
                updated += 1;
            }
        }

        if self.initial_load_complete {
            self.refresh_phase(now_secs, policy, mutes);
        }

        updated
    }

    /// Returns moderated, muted-filtered, and grouped live streams.
    pub fn groups(
        &self,
        now_secs: u64,
        policy: &ModerationPolicy,
        mutes: &MuteListState,
    ) -> LiveDiscoveryGroups {
        let mut groups = LiveDiscoveryGroups::default();

        for stored in self.streams.values() {
            // Moderation does not depend on the status: filter before cloning.
            if !is_live_stream_allowed(stored, policy, mutes, ModerationSurface::Feed) {
                continue;
            }
            let mut stream = stored.clone();
            stream.status = effective_status(&stream.raw_status, stream.updated_at, now_secs);
            match stream.status {
                LiveStreamStatus::Live | LiveStreamStatus::Stale => groups.live_now.push(stream),
                LiveStreamStatus::Planned => groups.planned.push(stream),
                LiveStreamStatus::Ended => groups.ended.push(stream),
            }
        }

        groups.live_now.sort_by(|a, b| {
            let a_rank = usize::from(a.status == LiveStreamStatus::Stale);
            let b_rank = usize::from(b.status == LiveStreamStatus::Stale);
            a_rank
                .cmp(&b_rank)
                .then_with(|| b.viewers.unwrap_or(0).cmp(&a.viewers.unwrap_or(0)))
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| b.event_id.cmp(&a.event_id))
        });

        groups.planned.sort_by(|a, b| {
            match (a.starts_at, b.starts_at) {
                (Some(a_start), Some(b_start)) => a_start.cmp(&b_start),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            }
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| b.event_id.cmp(&a.event_id))
        });

        groups.ended.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| b.event_id.cmp(&a.event_id))
        });

        groups
    }

    /// Returns the `host_pubkey` (not `publisher_pubkey`) of all currently live,
    /// allowed streams for rendering Live badges on subscribed channels.
    pub fn live_hosts(
        &self,
        now_secs: u64,
        policy: &ModerationPolicy,
        mutes: &MuteListState,
    ) -> HashSet<String> {
        self.groups(now_secs, policy, mutes)
            .live_now
            .into_iter()
            .filter(|stream| stream.status == LiveStreamStatus::Live)
            .map(|stream| stream.host_pubkey)
            .collect()
    }

    /// What `host` is streaming right now, if anything.
    pub fn stream_of(
        &self,
        host: &str,
        now_secs: u64,
        policy: &ModerationPolicy,
        mutes: &MuteListState,
    ) -> Option<LiveStream> {
        self.groups(now_secs, policy, mutes)
            .live_now
            .into_iter()
            .find(|stream| stream.status == LiveStreamStatus::Live && stream.host_pubkey == host)
    }

    /// Marks a total relay/load failure and stops the active subscription.
    pub fn mark_total_failure(&mut self, reason: impl Into<String>) {
        self.subscription.stop();
        self.initial_load_complete = false;
        self.phase = LiveDiscoveryPhase::Error(reason.into());
    }

    /// Retries discovery after failure or empty state by starting a new
    /// initial load subscription.
    pub fn retry(&mut self) -> u64 {
        self.begin_initial_load()
    }

    /// Stops the active subscription and clears in-flight state on leaving.
    pub fn leave(&mut self) {
        self.subscription.stop();
        self.initial_load_complete = false;
        self.streams.clear();
        self.phase = LiveDiscoveryPhase::Idle;
    }

    fn is_active_subscription(&self, subscription_id: u64) -> bool {
        self.subscription.active && self.subscription.subscription_id == subscription_id
    }

    fn refresh_phase(&mut self, now_secs: u64, policy: &ModerationPolicy, mutes: &MuteListState) {
        let groups = self.groups(now_secs, policy, mutes);
        if groups.live_now.is_empty() && groups.planned.is_empty() && groups.ended.is_empty() {
            self.phase = LiveDiscoveryPhase::Empty;
        } else {
            self.phase = LiveDiscoveryPhase::Live;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Tag};

    const NOW: u64 = 1_800_000_000;

    fn make_live_event(keys: &Keys, created_at: u64, tags: Vec<Tag>) -> Event {
        EventBuilder::new(Kind::from_u16(KIND_LIVE_EVENT), "")
            .tags(tags)
            .custom_created_at(Timestamp::from(created_at))
            .finalize(keys)
            .expect("sign live event")
    }

    fn tag(parts: &[&str]) -> Tag {
        Tag::parse(parts.iter().copied()).expect("parse tag")
    }

    fn guest_policy() -> ModerationPolicy {
        ModerationPolicy::default()
    }

    #[test]
    fn discovery_filter_requests_kind_30311_for_last_24_hours() {
        let filter = build_live_discovery_filter(NOW);
        let json = serde_json::to_value(&filter).expect("serialize filter");
        assert_eq!(json["kinds"], serde_json::json!([KIND_LIVE_EVENT]));
        assert_eq!(
            json["since"],
            serde_json::json!(NOW.saturating_sub(LIVE_LOOKBACK_SECS))
        );
        assert_eq!(json["limit"], serde_json::json!(DISCOVERY_LIMIT));
    }

    #[test]
    fn channel_filters_ask_for_author_and_participant() {
        let pubkey = Keys::generate().public_key().to_hex();
        let filters = build_channel_live_filters(&pubkey, NOW);
        let json = serde_json::to_value(&filters).expect("serialize filters");
        assert_eq!(json[0]["authors"], serde_json::json!([pubkey]));
        assert_eq!(json[1]["#p"], serde_json::json!([pubkey]));
        assert_eq!(json[1]["kinds"], serde_json::json!([KIND_LIVE_EVENT]));
        assert!(build_channel_live_filters("nonsense", NOW).is_empty());
    }

    #[test]
    fn start_heartbeat_and_end_yield_one_card_moving_from_live_now_to_ended() {
        let publisher = Keys::generate();
        let policy = guest_policy();
        let mutes = MuteListState::guest();
        let mut state = LiveDiscoveryState::new();
        let sub_id = state.begin_initial_load();
        assert_eq!(state.phase(), &LiveDiscoveryPhase::LoadingInitial);

        let started = make_live_event(
            &publisher,
            NOW - 600,
            vec![
                tag(&["d", "stream-1"]),
                tag(&["status", "live"]),
                tag(&["title", "Opening"]),
                tag(&["current_participants", "10"]),
            ],
        );
        assert_eq!(
            state.ingest_events(sub_id, &[started], NOW, &policy, &mutes),
            1
        );
        assert_eq!(state.phase(), &LiveDiscoveryPhase::LoadingInitial);
        assert!(state.finish_initial_load(sub_id, NOW, &policy, &mutes));
        assert_eq!(state.phase(), &LiveDiscoveryPhase::Live);

        let initial_groups = state.groups(NOW, &policy, &mutes);
        assert_eq!(initial_groups.live_now.len(), 1);
        assert!(initial_groups.ended.is_empty());
        assert_eq!(initial_groups.live_now[0].title, "Opening");
        assert_eq!(initial_groups.live_now[0].viewers, Some(10));

        let heartbeat = make_live_event(
            &publisher,
            NOW - 120,
            vec![
                tag(&["d", "stream-1"]),
                tag(&["status", "live"]),
                tag(&["title", "Mid Stream"]),
                tag(&["current_participants", "42"]),
            ],
        );
        assert_eq!(
            state.ingest_events(sub_id, &[heartbeat], NOW, &policy, &mutes),
            1
        );
        let updated_groups = state.groups(NOW, &policy, &mutes);
        assert_eq!(updated_groups.live_now.len(), 1);
        assert!(updated_groups.ended.is_empty());
        assert_eq!(updated_groups.live_now[0].title, "Mid Stream");
        assert_eq!(updated_groups.live_now[0].viewers, Some(42));

        let ended = make_live_event(
            &publisher,
            NOW - 10,
            vec![
                tag(&["d", "stream-1"]),
                tag(&["status", "ended"]),
                tag(&["title", "Wrapped Up"]),
            ],
        );
        assert_eq!(
            state.ingest_events(sub_id, &[ended], NOW, &policy, &mutes),
            1
        );
        let ended_groups = state.groups(NOW, &policy, &mutes);
        assert!(ended_groups.live_now.is_empty());
        assert!(ended_groups.planned.is_empty());
        assert_eq!(ended_groups.ended.len(), 1);
        assert_eq!(ended_groups.ended[0].title, "Wrapped Up");
        assert_eq!(ended_groups.ended[0].status, LiveStreamStatus::Ended);
    }

    #[test]
    fn planned_sorts_next_upcoming_start_first_and_missing_starts_last() {
        let publisher = Keys::generate();
        let policy = guest_policy();
        let mutes = MuteListState::guest();
        let mut state = LiveDiscoveryState::new();
        let sub_id = state.begin_initial_load();

        let later = make_live_event(
            &publisher,
            NOW - 20,
            vec![
                tag(&["d", "later"]),
                tag(&["status", "planned"]),
                tag(&["starts", &(NOW + 7200).to_string()]),
            ],
        );
        let no_start = make_live_event(
            &publisher,
            NOW - 5,
            vec![tag(&["d", "unscheduled"]), tag(&["status", "planned"])],
        );
        let soonest = make_live_event(
            &publisher,
            NOW - 30,
            vec![
                tag(&["d", "soonest"]),
                tag(&["status", "planned"]),
                tag(&["starts", &(NOW + 600).to_string()]),
            ],
        );

        state.ingest_events(sub_id, &[later, no_start, soonest], NOW, &policy, &mutes);
        state.finish_initial_load(sub_id, NOW, &policy, &mutes);

        let groups = state.groups(NOW, &policy, &mutes);
        let ids: Vec<&str> = groups
            .planned
            .iter()
            .map(|s| s.identifier.as_str())
            .collect();
        assert_eq!(ids, vec!["soonest", "later", "unscheduled"]);
    }

    #[test]
    fn live_hosts_exposes_host_pubkey_not_publisher_pubkey() {
        let publisher = Keys::generate();
        let host = Keys::generate();
        let host_hex = host.public_key().to_hex();
        let pub_hex = publisher.public_key().to_hex();
        let policy = guest_policy();
        let mutes = MuteListState::guest();
        let mut state = LiveDiscoveryState::new();
        let sub_id = state.begin_initial_load();

        let live_hosted = make_live_event(
            &publisher,
            NOW - 30,
            vec![
                tag(&["d", "hosted-show"]),
                tag(&["status", "live"]),
                tag(&["p", &host_hex, "", "host"]),
            ],
        );
        let stale_hosted = make_live_event(
            &publisher,
            NOW - 3 * 3600,
            vec![
                tag(&["d", "stale-show"]),
                tag(&["status", "live"]),
                tag(&["p", &pub_hex, "", "host"]),
            ],
        );

        state.ingest_events(sub_id, &[live_hosted, stale_hosted], NOW, &policy, &mutes);
        state.finish_initial_load(sub_id, NOW, &policy, &mutes);

        let hosts = state.live_hosts(NOW, &policy, &mutes);
        assert!(hosts.contains(&host_hex));
        assert!(!hosts.contains(&pub_hex));
        assert_eq!(hosts.len(), 1);

        let stream = state.stream_of(&host_hex, NOW, &policy, &mutes);
        assert_eq!(stream.expect("live now").identifier, "hosted-show");
        // The publisher's own stream is out of date.
        assert_eq!(state.stream_of(&pub_hex, NOW, &policy, &mutes), None);
    }

    #[test]
    fn guests_can_read_empty_vs_failure_and_retry_transitions() {
        let publisher = Keys::generate();
        let policy = guest_policy();
        let mutes = MuteListState::guest();
        assert!(mutes.owner_pubkey().is_none());

        let mut state = LiveDiscoveryState::new();
        let sub_1 = state.begin_initial_load();
        assert!(state.subscription().active);
        assert_eq!(state.phase(), &LiveDiscoveryPhase::LoadingInitial);

        // Empty result transitions cleanly to Empty (not Error).
        assert!(state.finish_initial_load(sub_1, NOW, &policy, &mutes));
        assert_eq!(state.phase(), &LiveDiscoveryPhase::Empty);

        // Total failure stops active handle and records Error.
        state.mark_total_failure("all relays unreachable");
        assert!(!state.subscription().active);
        assert_eq!(
            state.phase(),
            &LiveDiscoveryPhase::Error("all relays unreachable".to_string())
        );

        // Retry opens a fresh subscription ID and resets to LoadingInitial.
        let sub_2 = state.retry();
        assert_ne!(sub_2, sub_1);
        assert!(state.subscription().active);
        assert_eq!(state.phase(), &LiveDiscoveryPhase::LoadingInitial);

        let live_event = make_live_event(
            &publisher,
            NOW - 10,
            vec![tag(&["d", "guest-visible"]), tag(&["status", "live"])],
        );
        assert_eq!(
            state.ingest_events(sub_2, &[live_event], NOW, &policy, &mutes),
            1
        );
        assert!(state.finish_initial_load(sub_2, NOW, &policy, &mutes));
        assert_eq!(state.phase(), &LiveDiscoveryPhase::Live);
        assert_eq!(state.groups(NOW, &policy, &mutes).live_now.len(), 1);
    }

    #[test]
    fn leave_stops_subscription_and_ignores_late_updates_from_old_id() {
        let publisher = Keys::generate();
        let policy = guest_policy();
        let mutes = MuteListState::guest();
        let mut state = LiveDiscoveryState::new();

        let old_sub = state.begin_initial_load();
        assert!(state.subscription().active);

        state.leave();
        assert!(!state.subscription().active);
        assert_eq!(state.phase(), &LiveDiscoveryPhase::Idle);

        let late_event = make_live_event(
            &publisher,
            NOW - 10,
            vec![tag(&["d", "late"]), tag(&["status", "live"])],
        );
        assert_eq!(
            state.ingest_events(
                old_sub,
                std::slice::from_ref(&late_event),
                NOW,
                &policy,
                &mutes
            ),
            0
        );
        assert!(!state.finish_initial_load(old_sub, NOW, &policy, &mutes));
        assert!(state.groups(NOW, &policy, &mutes).live_now.is_empty());

        // Even after re-entering, updates carrying the old subscription ID are ignored.
        let new_sub = state.begin_initial_load();
        assert_ne!(new_sub, old_sub);
        assert_eq!(
            state.ingest_events(old_sub, &[late_event], NOW, &policy, &mutes),
            0
        );
        assert!(state.groups(NOW, &policy, &mutes).live_now.is_empty());
    }
}
