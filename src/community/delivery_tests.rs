use nostr_sdk::prelude::{Event, EventBuilder, FinalizeEvent, Keys, Kind};

use super::*;

fn sample_event(content: &str) -> Event {
    let keys = Keys::generate();
    EventBuilder::new(Kind::TextNote, content)
        .finalize(&keys)
        .expect("valid signed event")
}

#[test]
fn three_relays_partial_failure_tracks_only_unconfirmed_targets() {
    let mut tracker = DeliveryTracker::new();
    let relays = vec![
        "wss://relay-one.example".to_string(),
        "wss://relay-two.example".to_string(),
        "wss://relay-three.example".to_string(),
    ];

    assert!(tracker.begin_signing("op-1", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-1", sample_event("hello"), &relays)
        .expect("attach signed");

    tracker.record_relay_result(
        "op-1",
        "wss://relay-one.example",
        RelayDeliveryState::Confirmed,
    );
    assert_eq!(tracker.get("op-1").unwrap().phase, OperationPhase::Sending);

    tracker.record_relay_result(
        "op-1",
        "wss://relay-two.example",
        RelayDeliveryState::Failed {
            reason: "closed".to_string(),
        },
    );
    tracker.record_relay_result(
        "op-1",
        "wss://relay-three.example",
        RelayDeliveryState::Timeout,
    );

    let op = tracker.get("op-1").unwrap();
    assert!(op.is_confirmed());
    assert_eq!(op.phase, OperationPhase::PartialFailure);
    assert_eq!(op.unresolved_count(), 2);
    assert_eq!(
        op.retry_targets(),
        vec![
            "wss://relay-two.example".to_string(),
            "wss://relay-three.example".to_string(),
        ]
    );
}

#[test]
fn retry_reuses_event_id_and_leaves_confirmed_relay_untouched() {
    let mut tracker = DeliveryTracker::new();
    let event = sample_event("retry me");
    let expected_id = event.id;
    let relays = vec![
        "wss://relay-ok.example".to_string(),
        "wss://relay-err.example".to_string(),
        "wss://relay-timeout.example".to_string(),
    ];

    assert!(tracker.begin_signing("op-retry", CommunityAction::Reaction, 1));
    tracker
        .attach_signed("op-retry", event, &relays)
        .expect("attach signed");

    tracker.record_relay_result(
        "op-retry",
        "wss://relay-ok.example",
        RelayDeliveryState::Confirmed,
    );
    tracker.record_relay_result(
        "op-retry",
        "wss://relay-err.example",
        RelayDeliveryState::Failed {
            reason: "network error".to_string(),
        },
    );
    tracker.record_relay_result(
        "op-retry",
        "wss://relay-timeout.example",
        RelayDeliveryState::Timeout,
    );

    let (retry_event, retry_targets) = tracker.prepare_retry("op-retry").expect("retry plan");
    assert_eq!(retry_event.id, expected_id);
    assert_eq!(
        retry_targets,
        vec![
            "wss://relay-err.example".to_string(),
            "wss://relay-timeout.example".to_string(),
        ]
    );

    let op = tracker.get("op-retry").unwrap();
    assert_eq!(op.phase, OperationPhase::Sending);

    let ok_relay = op
        .relays
        .iter()
        .find(|r| r.relay_url == "wss://relay-ok.example")
        .unwrap();
    assert_eq!(ok_relay.state, RelayDeliveryState::Confirmed);
    assert_eq!(ok_relay.attempts, 1);

    let err_relay = op
        .relays
        .iter()
        .find(|r| r.relay_url == "wss://relay-err.example")
        .unwrap();
    assert_eq!(err_relay.state, RelayDeliveryState::Pending);
    assert_eq!(err_relay.attempts, 2);
}

#[test]
fn double_click_begin_signing_only_signs_once() {
    let mut tracker = DeliveryTracker::new();
    assert!(tracker.begin_signing("same-key", CommunityAction::FollowSet, 3));
    assert!(!tracker.begin_signing("same-key", CommunityAction::FollowSet, 3));
    assert_eq!(
        tracker.get("same-key").unwrap().phase,
        OperationPhase::Signing
    );
}

#[test]
fn sign_outcome_failures_record_phase_and_release_in_flight_lock() {
    let cases = [
        (
            "rej",
            SignOutcome::Rejected {
                reason: "user denied".to_string(),
            },
            OperationPhase::Rejected {
                reason: "user denied".to_string(),
            },
        ),
        ("to", SignOutcome::Timeout, OperationPhase::Timeout),
        ("can", SignOutcome::Cancelled, OperationPhase::Cancelled),
    ];

    for (key, outcome, expected_phase) in cases {
        let mut tracker = DeliveryTracker::new();
        assert!(tracker.begin_signing(key, CommunityAction::Comment, 1));
        tracker.apply_sign_outcome_failure(key, &outcome);

        let op = tracker.get(key).unwrap();
        assert_eq!(op.phase, expected_phase);
        assert!(!op.is_confirmed());
        assert_eq!(tracker.unconfirmed_operations().len(), 1);

        // In-flight lock was released, so a fresh explicit attempt is allowed.
        assert!(tracker.begin_signing(key, CommunityAction::Comment, 1));
    }
}

#[test]
fn unconfirmed_operation_without_confirmations_stays_recoverable() {
    let mut tracker = DeliveryTracker::new();
    let event = sample_event("no ack yet");
    let expected_id = event.id;
    let relays = vec![
        "wss://relay-a.example".to_string(),
        "wss://relay-b.example".to_string(),
    ];

    assert!(tracker.begin_signing("op-fail", CommunityAction::MuteList, 2));
    tracker
        .attach_signed("op-fail", event, &relays)
        .expect("attach signed");
    tracker.record_relay_result(
        "op-fail",
        "wss://relay-a.example",
        RelayDeliveryState::Failed {
            reason: "offline".to_string(),
        },
    );
    tracker.record_relay_result(
        "op-fail",
        "wss://relay-b.example",
        RelayDeliveryState::Timeout,
    );

    let unconfirmed = tracker.unconfirmed_operations();
    assert_eq!(unconfirmed.len(), 1);
    assert_eq!(unconfirmed[0].key, "op-fail");
    assert_eq!(unconfirmed[0].phase, OperationPhase::Failed);
    assert!(!unconfirmed[0].is_confirmed());

    let (retry_event, targets) = tracker.prepare_retry("op-fail").expect("recoverable retry");
    assert_eq!(retry_event.id, expected_id);
    assert_eq!(targets, relays);
}

#[test]
fn invalidate_generation_removes_stale_entries_and_locks() {
    let mut tracker = DeliveryTracker::new();
    assert!(tracker.begin_signing("stale", CommunityAction::Comment, 1));
    assert!(tracker.begin_signing("current", CommunityAction::Comment, 2));

    tracker.invalidate_generation(2);

    assert!(tracker.get("stale").is_none());
    assert!(tracker.get("current").is_some());
    // Stale in-flight lock cleared; current lock preserved.
    assert!(tracker.begin_signing("stale", CommunityAction::Comment, 2));
    assert!(!tracker.begin_signing("current", CommunityAction::Comment, 2));
}

#[test]
fn all_operations_returns_newest_first_by_seq() {
    let mut tracker = DeliveryTracker::new();
    assert!(tracker.begin_signing("op-1", CommunityAction::Comment, 1));
    assert!(tracker.begin_signing("op-2", CommunityAction::Reaction, 1));
    assert!(tracker.begin_signing("op-3", CommunityAction::FollowSet, 1));

    let ops = tracker.all_operations();
    let keys: Vec<&str> = ops.iter().map(|op| op.key.as_str()).collect();
    assert_eq!(keys, vec!["op-3", "op-2", "op-1"]);
    assert!(ops[0].seq > ops[1].seq && ops[1].seq > ops[2].seq);
}

#[test]
fn dismiss_refuses_in_flight_and_removes_finished_operations() {
    let mut tracker = DeliveryTracker::new();
    let relay = vec!["wss://relay.example".to_string()];

    assert!(tracker.begin_signing("op-signing", CommunityAction::Comment, 1));
    assert!(tracker.begin_signing("op-sending", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-sending", sample_event("sending"), &relay)
        .expect("attach signed");

    assert!(tracker.begin_signing("op-confirmed", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-confirmed", sample_event("confirmed"), &relay)
        .expect("attach signed");
    tracker.record_relay_result(
        "op-confirmed",
        "wss://relay.example",
        RelayDeliveryState::Confirmed,
    );

    assert!(tracker.begin_signing("op-failed", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-failed", sample_event("failed"), &relay)
        .expect("attach signed");
    tracker.record_relay_result(
        "op-failed",
        "wss://relay.example",
        RelayDeliveryState::Failed {
            reason: "offline".to_string(),
        },
    );

    assert!(tracker.begin_signing("op-timeout", CommunityAction::Comment, 1));
    tracker.apply_sign_outcome_failure("op-timeout", &SignOutcome::Timeout);

    assert!(tracker.begin_signing("op-rejected", CommunityAction::Comment, 1));
    tracker.apply_sign_outcome_failure(
        "op-rejected",
        &SignOutcome::Rejected {
            reason: "denied".to_string(),
        },
    );

    for key in [
        "op-signing",
        "op-sending",
        "op-confirmed",
        "op-failed",
        "op-timeout",
        "op-rejected",
    ] {
        tracker.dismiss(key);
    }

    assert!(tracker.get("op-signing").is_some());
    assert!(tracker.get("op-sending").is_some());
    assert!(tracker.get("op-confirmed").is_none());
    assert!(tracker.get("op-failed").is_none());
    assert!(tracker.get("op-timeout").is_none());
    assert!(tracker.get("op-rejected").is_none());
}

#[test]
fn dismiss_confirmed_removes_only_fully_confirmed_operations() {
    let mut tracker = DeliveryTracker::new();
    let single_relay = vec!["wss://relay-a.example".to_string()];
    let two_relays = vec![
        "wss://relay-a.example".to_string(),
        "wss://relay-b.example".to_string(),
    ];

    assert!(tracker.begin_signing("op-signing", CommunityAction::Comment, 1));

    assert!(tracker.begin_signing("op-sending", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-sending", sample_event("sending"), &single_relay)
        .expect("attach signed");

    assert!(tracker.begin_signing("op-confirmed", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-confirmed", sample_event("confirmed"), &single_relay)
        .expect("attach signed");
    tracker.record_relay_result(
        "op-confirmed",
        "wss://relay-a.example",
        RelayDeliveryState::Confirmed,
    );

    assert!(tracker.begin_signing("op-partial", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-partial", sample_event("partial"), &two_relays)
        .expect("attach signed");
    tracker.record_relay_result(
        "op-partial",
        "wss://relay-a.example",
        RelayDeliveryState::Confirmed,
    );
    tracker.record_relay_result(
        "op-partial",
        "wss://relay-b.example",
        RelayDeliveryState::Failed {
            reason: "closed".to_string(),
        },
    );

    assert!(tracker.begin_signing("op-failed", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-failed", sample_event("failed"), &single_relay)
        .expect("attach signed");
    tracker.record_relay_result(
        "op-failed",
        "wss://relay-a.example",
        RelayDeliveryState::Failed {
            reason: "err".to_string(),
        },
    );

    assert!(tracker.begin_signing("op-timeout", CommunityAction::Comment, 1));
    tracker.apply_sign_outcome_failure("op-timeout", &SignOutcome::Timeout);

    assert!(tracker.begin_signing("op-rejected", CommunityAction::Comment, 1));
    tracker.apply_sign_outcome_failure(
        "op-rejected",
        &SignOutcome::Rejected {
            reason: "denied".to_string(),
        },
    );

    assert!(tracker.begin_signing("op-cancelled", CommunityAction::Comment, 1));
    tracker.apply_sign_outcome_failure("op-cancelled", &SignOutcome::Cancelled);

    tracker.dismiss_confirmed();

    assert!(tracker.get("op-confirmed").is_none());
    for key in [
        "op-signing",
        "op-sending",
        "op-partial",
        "op-failed",
        "op-timeout",
        "op-rejected",
        "op-cancelled",
    ] {
        assert!(tracker.get(key).is_some(), "{key} should be retained");
    }
}

#[test]
fn summary_counts_in_flight_problems_and_confirmed_across_mixed_states() {
    let mut tracker = DeliveryTracker::new();
    let single_relay = vec!["wss://relay-a.example".to_string()];
    let two_relays = vec![
        "wss://relay-a.example".to_string(),
        "wss://relay-b.example".to_string(),
    ];

    assert!(tracker.begin_signing("op-signing", CommunityAction::Comment, 1));

    assert!(tracker.begin_signing("op-sending", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-sending", sample_event("sending"), &single_relay)
        .expect("attach signed");

    assert!(tracker.begin_signing("op-confirmed", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-confirmed", sample_event("confirmed"), &single_relay)
        .expect("attach signed");
    tracker.record_relay_result(
        "op-confirmed",
        "wss://relay-a.example",
        RelayDeliveryState::Confirmed,
    );

    assert!(tracker.begin_signing("op-partial", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-partial", sample_event("partial"), &two_relays)
        .expect("attach signed");
    tracker.record_relay_result(
        "op-partial",
        "wss://relay-a.example",
        RelayDeliveryState::Confirmed,
    );
    tracker.record_relay_result(
        "op-partial",
        "wss://relay-b.example",
        RelayDeliveryState::Timeout,
    );

    assert!(tracker.begin_signing("op-failed", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-failed", sample_event("failed"), &single_relay)
        .expect("attach signed");
    tracker.record_relay_result(
        "op-failed",
        "wss://relay-a.example",
        RelayDeliveryState::Failed {
            reason: "err".to_string(),
        },
    );

    assert!(tracker.begin_signing("op-rejected", CommunityAction::Comment, 1));
    tracker.apply_sign_outcome_failure(
        "op-rejected",
        &SignOutcome::Rejected {
            reason: "denied".to_string(),
        },
    );

    assert!(tracker.begin_signing("op-timeout", CommunityAction::Comment, 1));
    tracker.apply_sign_outcome_failure("op-timeout", &SignOutcome::Timeout);

    assert!(tracker.begin_signing("op-cancelled", CommunityAction::Comment, 1));
    tracker.apply_sign_outcome_failure("op-cancelled", &SignOutcome::Cancelled);

    assert_eq!(tracker.summary(), (2, 5, 1));
}

#[test]
fn is_empty_transitions_across_lifecycle() {
    let mut tracker = DeliveryTracker::new();
    let relay = vec!["wss://relay.example".to_string()];
    assert!(tracker.is_empty());

    assert!(tracker.begin_signing("op-1", CommunityAction::Comment, 1));
    assert!(!tracker.is_empty());
    tracker
        .attach_signed("op-1", sample_event("one"), &relay)
        .expect("attach signed");
    tracker.record_relay_result("op-1", "wss://relay.example", RelayDeliveryState::Confirmed);
    tracker.dismiss("op-1");
    assert!(tracker.is_empty());

    assert!(tracker.begin_signing("op-2", CommunityAction::Reaction, 1));
    assert!(!tracker.is_empty());
    tracker
        .attach_signed("op-2", sample_event("two"), &relay)
        .expect("attach signed");
    tracker.record_relay_result("op-2", "wss://relay.example", RelayDeliveryState::Confirmed);
    tracker.dismiss_confirmed();
    assert!(tracker.is_empty());

    assert!(tracker.begin_signing("op-3", CommunityAction::MuteList, 1));
    assert!(!tracker.is_empty());
    tracker.invalidate_generation(2);
    assert!(tracker.is_empty());
}

#[test]
fn prepare_retry_returns_none_for_confirmed_or_unsigned_operations() {
    let mut tracker = DeliveryTracker::new();
    let relay = vec!["wss://relay.example".to_string()];

    assert!(tracker.begin_signing("op-unsigned", CommunityAction::Comment, 1));
    assert!(tracker.prepare_retry("op-unsigned").is_none());

    assert!(tracker.begin_signing("op-confirmed", CommunityAction::Comment, 1));
    tracker
        .attach_signed("op-confirmed", sample_event("done"), &relay)
        .expect("attach signed");
    tracker.record_relay_result(
        "op-confirmed",
        "wss://relay.example",
        RelayDeliveryState::Confirmed,
    );
    assert!(tracker.prepare_retry("op-confirmed").is_none());
}

#[test]
fn only_fully_confirmed_operations_disappear_by_themselves() {
    let mut tracker = DeliveryTracker::new();
    let relays = ["wss://a.example".to_string(), "wss://b.example".to_string()];
    for key in ["green", "partial", "open"] {
        assert!(tracker.begin_signing(key, CommunityAction::Comment, 1));
        tracker
            .attach_signed(key, sample_event(key), &relays)
            .unwrap();
        tracker.record_relay_result(key, &relays[0], RelayDeliveryState::Confirmed);
    }
    tracker.record_relay_result("green", &relays[1], RelayDeliveryState::Confirmed);
    tracker.record_relay_result("partial", &relays[1], RelayDeliveryState::Timeout);

    assert!(!tracker.expire_confirmed(Instant::now()));
    let later = Instant::now() + CONFIRMED_VISIBLE;
    assert!(tracker.expire_confirmed(later));
    assert!(tracker.get("green").is_none());
    assert!(tracker.get("partial").is_some() && tracker.get("open").is_some());
    assert!(!tracker.expire_confirmed(later));
}

#[test]
fn unfinished_work_is_done_once_and_only_for_its_event() {
    let mut unfinished = Unfinished::default();
    unfinished.keep("chat", "first".into(), 1);
    assert_eq!(unfinished.take("chat", "other"), None);
    assert_eq!(unfinished.take("chat", "first"), Some(1));
    assert_eq!(unfinished.take("chat", "first"), None);

    unfinished.keep("chat", "second".into(), 2);
    unfinished.forget("chat");
    assert_eq!(unfinished.take("chat", "second"), None);
}
