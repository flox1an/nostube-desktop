#![allow(dead_code)]

//! In-memory delivery tracking for signed community actions.
//!
//! Tracks each action through signing, relay broadcast, and per-relay
//! confirmation states so the UI can distinguish signing, sending, confirmed,
//! partial failure, rejected, timeout, and cancelled outcomes. There is no
//! persistent automatic retry queue; retries are explicitly triggered and reuse
//! the exact same signed event ID only for unconfirmed relay targets.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use nostr_sdk::prelude::Event;

use crate::nip46::{CommunityAction, SignOutcome};

/// How long an operation confirmed by all relays stays listed.
const CONFIRMED_VISIBLE: Duration = Duration::from_secs(5);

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
    /// When the last relay confirmed; `None` while anything is open or failed.
    pub confirmed_at: Option<Instant>,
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
                confirmed_at: None,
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
        op.confirmed_at = (op.phase == OperationPhase::Confirmed).then(Instant::now);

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

    /// Removes operations that all relays confirmed a while ago. Returns whether any went.
    pub fn expire_confirmed(&mut self, now: Instant) -> bool {
        let before = self.operations.len();
        self.operations.retain(|_, op| {
            op.confirmed_at
                .is_none_or(|at| now.saturating_duration_since(at) < CONFIRMED_VISIBLE)
        });
        self.operations.len() != before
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

/// What is left to do once a send that reached no relay succeeds on a retry.
pub struct Unfinished<F>(HashMap<String, (String, F)>);

impl<F> Default for Unfinished<F> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<F> Unfinished<F> {
    pub fn keep(&mut self, key: &str, event_id: String, finish: F) {
        self.0.insert(key.to_owned(), (event_id, finish));
    }

    /// Hands out the work for `key` once, if it belongs to this very event.
    pub fn take(&mut self, key: &str, event_id: &str) -> Option<F> {
        if self.0.get(key)?.0 != event_id {
            return None;
        }
        self.0.remove(key).map(|(_, finish)| finish)
    }

    pub fn forget(&mut self, key: &str) {
        self.0.remove(key);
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
#[path = "delivery_tests.rs"]
mod tests;
