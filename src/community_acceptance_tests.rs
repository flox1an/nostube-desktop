//! NAT-025 end-to-end local acceptance scenario for "Nostube Native – Community v1".
//!
//! Uses only synthetic keys, in-memory simulated relays, a fake signer, and local fixtures.
//! Zero external network connections, zero real accounts, zero public test actions.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nostr_sdk::prelude::{Event, EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};

use crate::community::comments::{
    CommentDraftKey, CommentDraftStore, build_comment_event, build_comment_tree, merge_echo_comment,
};
use crate::community::delivery::{DeliveryTracker, RelayDeliveryState};
use crate::community::discovery::{DiscoveryFeedState, DiscoverySource};
use crate::community::follows::{
    FollowChange, FollowsStatus, apply_confirmed_follow_event, build_follow_set_update,
    is_following, parse_follow_set_events,
};
use crate::community::library::build_library_snapshot;
use crate::community::notifications::NotificationsState;
use crate::community::reactions::{ReactionPolarity, ReactionsStore, build_reaction_event};
use crate::community::session::{RelayTarget, SessionState, merge_relay_plan};
use crate::community::subscriptions::{
    SubscriptionsFeedState, SubscriptionsPageResult, group_authors_by_outbox,
};
use crate::live::chat::{
    LiveChatDraftKey, LiveChatDraftStore, LiveChatState, build_live_chat_message,
};
use crate::live::discovery::LiveDiscoveryState;
use crate::live::model::parse_live_stream;
use crate::live::playback::{LivePlaybackState, PlaybackMode};
use crate::moderation::mutes::MuteListState;
use crate::moderation::policy::{
    ModerationDecision, ModerationPolicy, ModerationSurface, VideoModerationInput,
};
use crate::moderation::preset::PresetStatus;
use crate::moderation::reports::{ReportReason, ReportTarget, ReportsState, build_report_event};
use crate::moderation::trust::{DisableAttempt, TrustFilterConfig, TrustScore};
use crate::nip46::{EventSigner, SignOutcome, SignRequest, verify_signed_event};
use crate::nostr_feed::VideoItem;
use crate::settings::{NsfwFilter, RelayEntry};
use crate::video_ref::KIND_ADDRESSABLE_VIDEO;
use crate::watch_history::WatchHistory;

#[derive(Clone, Debug)]
struct AuditEntry {
    target: String,
    kind: u16,
    event_id: String,
}

#[derive(Default)]
struct SimulatedRelay {
    url: String,
    events: Vec<Event>,
    fail_next: bool,
}

impl SimulatedRelay {
    fn new(url: &str) -> Self {
        Self {
            url: url.to_string(),
            events: Vec::new(),
            fail_next: false,
        }
    }

    fn publish(&mut self, event: &Event, audit: &mut Vec<AuditEntry>) -> RelayDeliveryState {
        if self.fail_next {
            self.fail_next = false;
            return RelayDeliveryState::Failed {
                reason: "simulated_relay_error".to_string(),
            };
        }
        audit.push(AuditEntry {
            target: self.url.clone(),
            kind: event.kind.as_u16(),
            event_id: event.id.to_hex(),
        });
        if !self.events.iter().any(|e| e.id == event.id) {
            self.events.push(event.clone());
        }
        RelayDeliveryState::Confirmed
    }
}

struct FakeSigner {
    keys: Keys,
    fixed_ts: u64,
    reject_next: Mutex<bool>,
    calls: Mutex<Vec<u16>>,
}

impl FakeSigner {
    fn new(keys: Keys, fixed_ts: u64) -> Self {
        Self {
            keys,
            fixed_ts,
            reject_next: Mutex::new(false),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn set_reject_next(&self, reject: bool) {
        *self.reject_next.lock().unwrap() = reject;
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl EventSigner for FakeSigner {
    fn sign_event<'a>(
        &'a self,
        request: SignRequest,
        active_pubkey: &'a str,
        active_generation: u64,
        _timeout: Duration,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SignOutcome> + Send + 'a>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(request.unsigned_kind);
            if *self.reject_next.lock().unwrap() {
                *self.reject_next.lock().unwrap() = false;
                return SignOutcome::Rejected {
                    reason: "user_rejected".to_string(),
                };
            }
            let tags: Vec<Tag> = request
                .unsigned_tags
                .iter()
                .filter_map(|t| Tag::parse(t.iter().map(String::as_str)).ok())
                .collect();
            let signed = EventBuilder::new(
                Kind::from_u16(request.unsigned_kind),
                request.unsigned_content.clone(),
            )
            .tags(tags)
            .custom_created_at(Timestamp::from(self.fixed_ts))
            .finalize(&self.keys)
            .expect("fake signer finalize");
            if let Err(err) =
                verify_signed_event(&request, &signed, active_pubkey, active_generation)
            {
                return err;
            }
            SignOutcome::Signed {
                event: signed,
                generation: active_generation,
            }
        })
    }
}

fn synthetic_video(id: &str, pubkey: &str, identifier: &str, cw: Option<&str>) -> VideoItem {
    VideoItem {
        id: id.to_string(),
        kind: KIND_ADDRESSABLE_VIDEO,
        identifier: Some(identifier.to_string()),
        title: format!("Local Fixture {identifier}"),
        description: "Synthetic test video".to_string(),
        pubkey: pubkey.to_string(),
        author_profile: None,
        author_name: Some("Fixture Creator".to_string()),
        thumbnail_url: Some("https://cdn.example.invalid/thumb.jpg".to_string()),
        thumbnail_fallbacks: Vec::new(),
        duration_secs: 600,
        published_at: 1_750_000_000,
        video_urls: vec!["https://cdn.example.invalid/video.mp4".to_string()],
        variants: Vec::new(),
        text_tracks: Vec::new(),
        tags: vec!["nostr".to_string()],
        content_warning: cw.map(str::to_string),
        alias_ids: Vec::new(),
    }
}

fn sign_fixture(keys: &Keys, kind: u16, content: &str, tags: Vec<Tag>, ts: u64) -> Event {
    EventBuilder::new(Kind::from_u16(kind), content)
        .tags(tags)
        .custom_created_at(Timestamp::from(ts))
        .finalize(keys)
        .expect("fixture event")
}

#[tokio::test]
async fn community_v1_end_to_end_local_acceptance() {
    let now: u64 = 1_750_001_000;
    let keys_a = Keys::generate();
    let keys_b = Keys::generate();
    let keys_creator = Keys::generate();
    let keys_bad = Keys::generate();

    let pk_a = keys_a.public_key().to_hex();
    let pk_b = keys_b.public_key().to_hex();
    let pk_creator = keys_creator.public_key().to_hex();
    let pk_bad = keys_bad.public_key().to_hex();

    let signer_a = Arc::new(FakeSigner::new(keys_a.clone(), now));
    let mut relay_1 = SimulatedRelay::new("wss://sim-relay-1.invalid");
    let mut relay_2 = SimulatedRelay::new("wss://sim-relay-2.invalid");
    let mut audit: Vec<AuditEntry> = Vec::new();

    // Relay configuration: read-only relay must never receive writes.
    let local_relays = vec![
        RelayEntry {
            url: relay_1.url.clone(),
            enabled: true,
        },
        RelayEntry {
            url: relay_2.url.clone(),
            enabled: true,
        },
    ];
    let plan = merge_relay_plan(
        &local_relays,
        &[RelayTarget {
            url: "wss://readonly.invalid".to_string(),
            read: true,
            write: false,
        }],
    );
    assert!(!plan.write_relays.iter().any(|r| r.contains("readonly")));

    // Shared fixture video and live stream.
    let video = synthetic_video("vid-a1", &pk_creator, "demo-ep-1", None);
    let warned_video = synthetic_video("vid-warn", &pk_creator, "warn-ep-1", Some("sensitive"));
    let bad_video = synthetic_video("vid-bad", &pk_bad, "bad-ep-1", None);
    let video_ref = video.video_ref();

    let stream_addr = format!("30311:{pk_creator}:live-room");
    let live_event = sign_fixture(
        &keys_creator,
        30311,
        "",
        vec![
            Tag::parse(["d", "live-room"]).unwrap(),
            Tag::parse(["title", "Synthetic Live"]).unwrap(),
            Tag::parse(["status", "live"]).unwrap(),
            Tag::parse(["streaming", "https://media.example.invalid/live.m3u8"]).unwrap(),
            Tag::parse(["p", &pk_creator, "", "host"]).unwrap(),
        ],
        now - 60,
    );
    let live_stream = parse_live_stream(&live_event, now).expect("valid live stream");

    // 1) Guest mode reads feed, comments, live discovery, and live chat without signing.
    let mut session = SessionState::guest();
    let mut policy = ModerationPolicy {
        preset: None,
        preset_status: PresetStatus::Unavailable {
            reason: "offline_test".to_string(),
        },
        nsfw_filter: NsfwFilter::Warning,
        age_confirmed: false,
        self_reported_illegal_pubkeys: HashSet::new(),
        revealed_video_ids: HashSet::new(),
    };
    let mut mutes = MuteListState::guest();
    let mut live_discovery = LiveDiscoveryState::new();
    let sub_id = live_discovery.begin_initial_load();
    live_discovery.ingest_events(sub_id, &[live_event], now, &policy, &mutes);
    live_discovery.finish_initial_load(sub_id, now, &policy, &mutes);
    let groups = live_discovery.groups(now, &policy, &mutes);
    assert_eq!(groups.live_now.len(), 1);
    assert_eq!(signer_a.call_count(), 0);

    // Warning video requires explicit per-video reveal.
    let warn_input = VideoModerationInput {
        event_id: &warned_video.id,
        pubkey: &warned_video.pubkey,
        tags: &warned_video.tags,
        content_warning: warned_video.content_warning.as_deref(),
        alias_ids: &warned_video.alias_ids,
    };
    assert!(matches!(
        policy.evaluate_video(&warn_input, ModerationSurface::Feed),
        ModerationDecision::Warn { .. }
    ));
    assert!(!policy.can_autoplay(&warn_input));
    policy.reveal_video(&warned_video.id);
    assert!(matches!(
        policy.evaluate_video(&warn_input, ModerationSurface::Feed),
        ModerationDecision::Allow
    ));

    // 2) Account A signs in, follows creator (kind 10020) with partial relay retry.
    let ticket_a = session.activate_account(&pk_a);
    let empty_10020 = sign_fixture(&keys_a, 10020, "", Vec::new(), now - 300);
    let mut follows_a = parse_follow_set_events(&pk_a, &[empty_10020]);
    assert_eq!(follows_a.status, FollowsStatus::Empty);

    let follow_unsigned =
        build_follow_set_update(&follows_a, FollowChange::Follow(pk_creator.clone())).unwrap();
    let mut tracker = DeliveryTracker::new();
    let follow_key = format!("follow:{pk_a}");
    assert!(
        tracker.begin_signing(
            &follow_key,
            follow_unsigned
                .to_sign_request(&pk_a, ticket_a.generation)
                .action,
            ticket_a.generation
        )
    );
    let follow_event = match signer_a
        .sign_event(
            follow_unsigned.to_sign_request(&pk_a, ticket_a.generation),
            &pk_a,
            ticket_a.generation,
            Duration::from_secs(2),
        )
        .await
    {
        SignOutcome::Signed { event, .. } => event,
        other => panic!("expected signed follow event, got {other:?}"),
    };
    relay_2.fail_next = true;
    tracker
        .attach_signed(&follow_key, follow_event.clone(), &plan.write_relays)
        .unwrap();
    let r1 = relay_1.publish(&follow_event, &mut audit);
    let r2 = relay_2.publish(&follow_event, &mut audit);
    tracker.record_relay_result(&follow_key, &relay_1.url, r1);
    tracker.record_relay_result(&follow_key, &relay_2.url, r2);
    assert!(tracker.get(&follow_key).unwrap().is_confirmed());
    let (retry_event, retry_relays) = tracker.prepare_retry(&follow_key).unwrap();
    assert_eq!(retry_event.id, follow_event.id);
    assert_eq!(retry_relays, vec![relay_2.url.clone()]);
    assert!(apply_confirmed_follow_event(&mut follows_a, &follow_event));
    assert!(is_following(&follows_a, &pk_creator));

    // Subscriptions feed loads followed creator without trust filtering.
    let mut author_relays = HashMap::new();
    author_relays.insert(
        pk_creator.clone(),
        vec![RelayTarget {
            url: relay_1.url.clone(),
            read: true,
            write: true,
        }],
    );
    let grouped = group_authors_by_outbox(
        &follows_a.followed_pubkeys,
        &author_relays,
        &plan.read_relays,
    );
    assert!(!grouped.is_empty());
    let mut subs = SubscriptionsFeedState::new();
    subs.apply_if_current(
        &session,
        &ticket_a,
        SubscriptionsPageResult {
            relay_url: relay_1.url.clone(),
            items: vec![video.clone()],
            next_until: None,
            exhausted: true,
            error: None,
        },
        &policy,
    );
    assert_eq!(subs.items.len(), 1);

    // 3) Local playback & history save trigger ZERO signer/relay calls!
    let calls_before_play = signer_a.call_count();
    let audit_before_play = audit.len();
    let mut history = WatchHistory::default();
    let hist_gen = history.generation();
    assert!(history.record_guarded(&video, 120.0, 600.0, hist_gen));
    assert_eq!(signer_a.call_count(), calls_before_play);
    assert_eq!(audit.len(), audit_before_play);

    // 4) Comment (kind 1111) + reaction (kind 7) + live chat (kind 1311).
    let mut comment_drafts = CommentDraftStore::new();
    let c_key = CommentDraftKey {
        owner_pubkey: pk_a.clone(),
        video_key: video_ref.canonical_key(),
        parent_comment_id: None,
    };
    comment_drafts.set_draft(c_key.clone(), "Great video!".to_string());
    let c_unsigned = build_comment_event(&video_ref, None, "Great video!", false).unwrap();
    let c_event = match signer_a
        .sign_event(
            c_unsigned.to_sign_request(&pk_a, ticket_a.generation),
            &pk_a,
            ticket_a.generation,
            Duration::from_secs(2),
        )
        .await
    {
        SignOutcome::Signed { event, .. } => event,
        other => panic!("expected signed comment, got {other:?}"),
    };
    relay_1.publish(&c_event, &mut audit);
    assert!(comment_drafts.clear_draft_if_unchanged(&c_key, "Great video!"));
    let tree = merge_echo_comment(
        &video_ref,
        &relay_1.events,
        c_event.clone(),
        &mutes,
        &HashSet::new(),
    );
    assert_eq!(tree.len(), 1);

    let mut reactions = ReactionsStore::new();
    let react_unsigned = build_reaction_event(&video_ref, ReactionPolarity::Upvote).unwrap();
    let react_event = match signer_a
        .sign_event(
            react_unsigned.to_sign_request(&pk_a, ticket_a.generation),
            &pk_a,
            ticket_a.generation,
            Duration::from_secs(2),
        )
        .await
    {
        SignOutcome::Signed { event, .. } => event,
        other => panic!("expected signed reaction, got {other:?}"),
    };
    relay_1.publish(&react_event, &mut audit);
    reactions.confirm_event(&video_ref, react_event.clone());
    assert_eq!(
        reactions
            .summary(&video_ref, Some(&pk_a), &HashSet::new())
            .upvotes,
        1
    );

    // Rejected signature leaves reaction store and drafts untouched.
    signer_a.set_reject_next(true);
    let reject_outcome = signer_a
        .sign_event(
            build_reaction_event(&video_ref, ReactionPolarity::Downvote)
                .unwrap()
                .to_sign_request(&pk_a, ticket_a.generation),
            &pk_a,
            ticket_a.generation,
            Duration::from_secs(2),
        )
        .await;
    assert!(matches!(reject_outcome, SignOutcome::Rejected { .. }));
    assert_eq!(
        reactions
            .summary(&video_ref, Some(&pk_a), &HashSet::new())
            .downvotes,
        0
    );

    // Live playback & live chat.
    let mut live_pb = LivePlaybackState::default();
    let live_plan = live_pb
        .open_live(&live_stream)
        .expect("safe live stream opens");
    assert!(!live_plan.use_file_proxy);
    assert!(!live_plan.save_watch_history);
    assert!(!live_plan.auto_advance);
    assert!(matches!(live_pb.mode, PlaybackMode::Live { .. }));

    let mut chat = LiveChatState::new();
    let chat_sub = chat.open_stream(&stream_addr);
    let mut chat_drafts = LiveChatDraftStore::new();
    let lc_key = LiveChatDraftKey {
        owner_pubkey: pk_a.clone(),
        stream_address: stream_addr.clone(),
    };
    chat_drafts.set_draft(lc_key.clone(), "Hello live!".to_string());
    let chat_unsigned = build_live_chat_message(&stream_addr, "Hello live!").unwrap();
    let chat_event = match signer_a
        .sign_event(
            chat_unsigned.to_sign_request(&pk_a, ticket_a.generation),
            &pk_a,
            ticket_a.generation,
            Duration::from_secs(2),
        )
        .await
    {
        SignOutcome::Signed { event, .. } => event,
        other => panic!("expected signed chat event, got {other:?}"),
    };
    relay_1.publish(&chat_event, &mut audit);
    chat.ingest_events(chat_sub, &[chat_event], now, &mutes, &HashSet::new());
    assert_eq!(chat.messages.len(), 1);
    assert!(chat_drafts.clear_draft_if_unchanged(&lc_key, "Hello live!"));

    // 5) Own confirmed Illegal report (kind 1984) hard-blocks author on Profile & DirectLink.
    let mut reports_a = ReportsState::new(Some(pk_a.clone()));
    let rep_unsigned = build_report_event(
        &ReportTarget::Video {
            video_ref: bad_video.video_ref(),
        },
        ReportReason::Illegal,
        "illegal test content",
    )
    .unwrap();
    let rep_event = match signer_a
        .sign_event(
            rep_unsigned.to_sign_request(&pk_a, ticket_a.generation),
            &pk_a,
            ticket_a.generation,
            Duration::from_secs(2),
        )
        .await
    {
        SignOutcome::Signed { event, .. } => event,
        other => panic!("expected signed report, got {other:?}"),
    };
    relay_1.publish(&rep_event, &mut audit);
    assert!(reports_a.apply_confirmed_report(&rep_event));
    policy.self_reported_illegal_pubkeys = reports_a.self_reported_illegal_pubkeys();
    policy.nsfw_filter = NsfwFilter::Show;
    policy.age_confirmed = true;
    let bad_input = VideoModerationInput {
        event_id: &bad_video.id,
        pubkey: &bad_video.pubkey,
        tags: &bad_video.tags,
        content_warning: None,
        alias_ids: &[],
    };
    assert!(matches!(
        policy.evaluate_video(&bad_input, ModerationSurface::Profile),
        ModerationDecision::Block { .. }
    ));
    assert!(matches!(
        policy.evaluate_video(&bad_input, ModerationSurface::DirectLink),
        ModerationDecision::Block { .. }
    ));

    // 6) Account B sees zero leaked personal state from Account A.
    let _ticket_b = session.activate_account(&pk_b);
    mutes.switch_to_account(&pk_b);
    reports_a.switch_to_account(Some(pk_b.clone()));
    let mut notifications = NotificationsState::new();
    notifications.switch_to_account(Some(pk_b.clone()));
    let lib_b = build_library_snapshot(
        Some(&pk_b),
        &history,
        &relay_1.events,
        &[],
        &[],
        &HashMap::new(),
    );
    assert!(lib_b.liked_video_keys.is_empty());
    assert!(lib_b.playlists.is_empty());
    assert!(reports_a.self_reported_illegal_pubkeys().is_empty());
    assert_eq!(notifications.unread_count(), 0);
    assert_eq!(
        comment_drafts.get_draft(&CommentDraftKey {
            owner_pubkey: pk_b.clone(),
            video_key: video_ref.canonical_key(),
            parent_comment_id: None,
        }),
        ""
    );

    // 7) Restart persistence: WatchHistory position & TrustFilterConfig survive round-trip.
    let hist_json = serde_json::to_string(&history).unwrap();
    let restored_hist: WatchHistory = serde_json::from_str(&hist_json).unwrap();
    assert_eq!(restored_hist.resume_position(&video.id), Some(120.0));

    let mut trust_cfg = TrustFilterConfig::default();
    assert_eq!(trust_cfg.request_disable(), DisableAttempt::NeedsWarning);
    trust_cfg.confirm_disable();
    let trust_json = trust_cfg.serialize_config().unwrap();
    let restored_trust = TrustFilterConfig::deserialize_config(&trust_json).unwrap();
    assert!(!restored_trust.enabled);
    assert!(restored_trust.warning_acknowledged);

    // Discovery feed respects trust toggle & hard blocks.
    let mut disc = DiscoveryFeedState::new(DiscoverySource::Home);
    disc.append_page(vec![video.clone(), bad_video.clone()], None, true);
    let mut scores = HashMap::new();
    scores.insert(
        pk_creator.clone(),
        TrustScore {
            pubkey: pk_creator.clone(),
            personal: Some(0.8),
            global: Some(0.5),
            updated_at: now,
            from_snapshot: false,
        },
    );
    let visible = disc.visible_items(
        &policy,
        &mutes,
        &TrustFilterConfig::default(),
        Some(&pk_b),
        &HashSet::new(),
        &scores,
    );
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].id, video.id);

    // Verify comment tree ignores non-matching threads cleanly.
    let comments_check = build_comment_tree(&video_ref, &relay_1.events, &mutes, &HashSet::new());
    assert_eq!(comments_check.len(), 1);

    // 8) Strict audit check: ONLY allowed consumer kinds were published.
    let allowed_kinds: HashSet<u16> = [10020, 1111, 7, 1984, 1311].into_iter().collect();
    let forbidden_kinds: HashSet<u16> = [9734, 9735, 21, 22, 34235, 34236, 30311]
        .into_iter()
        .collect();
    assert!(!audit.is_empty());
    for entry in &audit {
        assert!(
            allowed_kinds.contains(&entry.kind),
            "unexpected published kind {} to {}",
            entry.kind,
            entry.target
        );
        assert!(!forbidden_kinds.contains(&entry.kind));
        assert!(!entry.event_id.is_empty());
        assert!(entry.target.ends_with(".invalid"));
    }
}
