#![allow(dead_code)]

//! In-memory delivery tracking for signed community actions.
//!
//! Tracks each action through signing, relay broadcast, and per-relay
//! confirmation states so the UI can distinguish signing, sending, confirmed,
//! partial failure, rejected, timeout, and cancelled outcomes. There is no
//! persistent automatic retry queue; retries are explicitly triggered and reuse
//! the exact same signed event ID only for unconfirmed relay targets.

use std::collections::{HashMap, HashSet};

use nostr_sdk::prelude::Event;

use crate::nip46::{CommunityAction, SignOutcome};

/// Per-relay delivery state for a signed community event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayDeliveryState {
    Pending,
    Confirmed,
    Rejected { reason: String },
    Timeout,
    Failed { reason: String },
}

impl RelayDeliveryState {
    pub fn is_confirmed(&self) -> bool {
        matches!(self, Self::Confirmed)
    }

    pub fn is_pending(&self) -> bool {
        matches!(self, Self::Pending)
    }
}

/// Overall lifecycle phase for a tracked community action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationPhase {
    Signing,
    Sending,
    Confirmed,
    PartialFailure,
    Failed,
    Rejected { reason: String },
    Timeout,
    Cancelled,
}

/// Delivery status for a single target relay within a [`DeliveryOperation`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayDeliveryStatus {
    pub relay_url: String,
    pub state: RelayDeliveryState,
    pub attempts: u32,
}

/// One community action tracked from signing request through relay outcomes.
#[derive(Debug, Clone)]
pub struct DeliveryOperation {
    pub key: String,
    pub action: CommunityAction,
    pub event_id: Option<String>,
    pub signed_event: Option<Event>,
    pub phase: OperationPhase,
    pub relays: Vec<RelayDeliveryStatus>,
    pub session_generation: u64,
    pub seq: u64,
}

impl DeliveryOperation {
    /// Returns `true` once at least one relay has confirmed the event.
    pub fn is_confirmed(&self) -> bool {
        self.relays.iter().any(|relay| relay.state.is_confirmed())
    }

    /// Returns only relay URLs whose state is not [`RelayDeliveryState::Confirmed`].
    /// Already-confirmed relays are never re-sent on retry.
    pub fn retry_targets(&self) -> Vec<String> {
        self.relays
            .iter()
            .filter(|relay| !relay.state.is_confirmed())
            .map(|relay| relay.relay_url.clone())
            .collect()
    }

    /// Number of target relays that have not confirmed delivery.
    pub fn unresolved_count(&self) -> usize {
        self.relays
            .iter()
            .filter(|relay| !relay.state.is_confirmed())
            .count()
    }
}

/// In-memory tracker for active and unconfirmed community delivery operations.
#[derive(Debug, Default)]
pub struct DeliveryTracker {
    operations: HashMap<String, DeliveryOperation>,
    in_flight_keys: HashSet<String>,
    next_seq: u64,
}

impl DeliveryTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Begins a signing operation for `key`. Returns `false` if the same `key`
    /// is already in flight so double-clicks only sign once.
    pub fn begin_signing(
        &mut self,
        key: impl Into<String>,
        action: CommunityAction,
        session_generation: u64,
    ) -> bool {
        let key = key.into();
        if !self.in_flight_keys.insert(key.clone()) {
            return false;
        }

        self.next_seq = self.next_seq.saturating_add(1);
        let seq = self.next_seq;
        self.operations.insert(
            key.clone(),
            DeliveryOperation {
                key,
                action,
                event_id: None,
                signed_event: None,
                phase: OperationPhase::Signing,
                relays: Vec::new(),
                session_generation,
                seq,
            },
        );
        true
    }

    /// Attaches the signed event to an existing operation and initializes every
    /// unique target relay as [`RelayDeliveryState::Pending`].
    pub fn attach_signed(
        &mut self,
        key: &str,
        event: Event,
        relay_urls: &[String],
    ) -> Result<(), &'static str> {
        let op = self
            .operations
            .get_mut(key)
            .ok_or("unknown delivery operation")?;

        if relay_urls.is_empty() {
            return Err("no target relays specified");
        }

        let mut seen = HashSet::new();
        let relays = relay_urls
            .iter()
            .filter(|url| seen.insert(url.as_str()))
            .map(|url| RelayDeliveryStatus {
                relay_url: url.clone(),
                state: RelayDeliveryState::Pending,
                attempts: 1,
            })
            .collect();

        op.event_id = Some(event.id.to_hex());
        op.signed_event = Some(event);
        op.relays = relays;
        op.phase = OperationPhase::Sending;
        self.in_flight_keys.insert(key.to_owned());
        Ok(())
    }

    /// Applies a non-signed [`SignOutcome`] to the operation and releases its
    /// in-flight lock so the user can retry explicitly.
    pub fn apply_sign_outcome_failure(&mut self, key: &str, outcome: &SignOutcome) {
        let phase = match outcome {
            SignOutcome::Rejected { reason } => OperationPhase::Rejected {
                reason: reason.clone(),
            },
            SignOutcome::Timeout => OperationPhase::Timeout,
            SignOutcome::Cancelled | SignOutcome::AccountChanged => OperationPhase::Cancelled,
            SignOutcome::PermissionMissing { action } => OperationPhase::Rejected {
                reason: format!("missing permission: {}", action.permission_string()),
            },
            SignOutcome::VerificationFailed { .. } => OperationPhase::Failed,
            SignOutcome::Signed { .. } => return,
        };

        self.in_flight_keys.remove(key);
        if let Some(op) = self.operations.get_mut(key) {
            op.phase = phase;
        }
    }

    /// Records a delivery result for one target relay and recomputes the
    /// operation's overall [`OperationPhase`].
    pub fn record_relay_result(&mut self, key: &str, relay_url: &str, state: RelayDeliveryState) {
        let Some(op) = self.operations.get_mut(key) else {
            return;
        };
        let Some(relay) = op.relays.iter_mut().find(|r| r.relay_url == relay_url) else {
            return;
        };

        relay.state = state;
        op.phase = compute_phase(&op.relays);

        if !op.relays.iter().any(|r| r.state.is_pending()) {
            self.in_flight_keys.remove(key);
        }
    }

    /// Prepares an explicit retry reusing the exact same signed [`Event`] and
    /// targeting only relays that have not yet confirmed delivery.
    pub fn prepare_retry(&mut self, key: &str) -> Option<(Event, Vec<String>)> {
        let op = self.operations.get_mut(key)?;
        let event = op.signed_event.clone()?;
        let targets = op.retry_targets();
        if targets.is_empty() {
            return None;
        }

        for relay in &mut op.relays {
            if !relay.state.is_confirmed() {
                relay.state = RelayDeliveryState::Pending;
                relay.attempts += 1;
            }
        }

        op.phase = OperationPhase::Sending;
        self.in_flight_keys.insert(key.to_owned());
        Some((event, targets))
    }

    /// Clears in-flight locks and removes tracked operations belonging to stale
    /// session generations.
    pub fn invalidate_generation(&mut self, current_generation: u64) {
        self.operations.retain(|key, op| {
            let keep = op.session_generation == current_generation;
            if !keep {
                self.in_flight_keys.remove(key);
            }
            keep
        });
    }

    pub fn get(&self, key: &str) -> Option<&DeliveryOperation> {
        self.operations.get(key)
    }

    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

    /// Returns all tracked operations ordered newest-first.
    pub fn all_operations(&self) -> Vec<&DeliveryOperation> {
        let mut ops: Vec<&DeliveryOperation> = self.operations.values().collect();
        ops.sort_by_key(|op| std::cmp::Reverse(op.seq));
        ops
    }

    /// Removes a finished or failed operation from the tracker.
    pub fn dismiss(&mut self, key: &str) {
        if !self.in_flight_keys.contains(key) {
            self.operations.remove(key);
        }
    }

    /// Removes all fully confirmed operations from the tracker.
    pub fn dismiss_confirmed(&mut self) {
        self.operations.retain(|key, op| {
            self.in_flight_keys.contains(key) || op.phase != OperationPhase::Confirmed
        });
    }

    /// Returns `(in_flight, problems, confirmed)` counts for the header indicator.
    pub fn summary(&self) -> (usize, usize, usize) {
        let mut in_flight = 0;
        let mut problems = 0;
        let mut confirmed = 0;
        for op in self.operations.values() {
            match op.phase {
                OperationPhase::Signing | OperationPhase::Sending => in_flight += 1,
                OperationPhase::Confirmed => confirmed += 1,
                OperationPhase::PartialFailure
                | OperationPhase::Failed
                | OperationPhase::Rejected { .. }
                | OperationPhase::Timeout
                | OperationPhase::Cancelled => problems += 1,
            }
        }
        (in_flight, problems, confirmed)
    }

    /// Returns all tracked operations that have not yet received at least one
    /// relay confirmation.
    pub fn unconfirmed_operations(&self) -> Vec<&DeliveryOperation> {
        self.operations
            .values()
            .filter(|op| !op.is_confirmed())
            .collect()
    }
}

fn compute_phase(relays: &[RelayDeliveryStatus]) -> OperationPhase {
    if relays.is_empty() {
        return OperationPhase::Failed;
    }

    let confirmed = relays.iter().filter(|r| r.state.is_confirmed()).count();
    let pending = relays.iter().filter(|r| r.state.is_pending()).count();

    if confirmed == relays.len() {
        OperationPhase::Confirmed
    } else if pending > 0 {
        OperationPhase::Sending
    } else if confirmed > 0 {
        OperationPhase::PartialFailure
    } else if relays
        .iter()
        .all(|r| matches!(r.state, RelayDeliveryState::Timeout))
    {
        OperationPhase::Timeout
    } else if relays
        .iter()
        .all(|r| matches!(r.state, RelayDeliveryState::Rejected { .. }))
    {
        let reason = relays
            .iter()
            .find_map(|r| match &r.state {
                RelayDeliveryState::Rejected { reason } => Some(reason.clone()),
                _ => None,
            })
            .unwrap_or_default();
        OperationPhase::Rejected { reason }
    } else {
        OperationPhase::Failed
    }
}

#[cfg(test)]
mod tests {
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
}
