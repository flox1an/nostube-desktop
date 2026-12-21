#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

/// Minimum personalized trust score (0.0–1.0) required to pass the trust filter.
/// Fixed policy threshold — not user-configurable.
pub const PERSONAL_TRUST_THRESHOLD: f64 = 0.40;

/// Minimum global NosTube trust score (0.0–1.0) required to pass the trust filter.
/// Fixed policy threshold — not user-configurable.
pub const GLOBAL_TRUST_THRESHOLD: f64 = 0.20;

/// Maximum number of author pubkeys sent in a single trust-score refresh batch.
pub const MAX_BATCH_SIZE: usize = 20;

/// Minimum interval (in seconds) between consecutive trust-score refresh batches.
pub const MIN_BATCH_INTERVAL_SECS: u64 = 10;

/// Feed or UI surface evaluated against the trust filter.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum TrustSurface {
    Home,
    Shorts,
    Category,
    Tag,
    Recommendations,
    Search,
    Subscriptions,
    Profile,
    DirectLink,
    Chat,
}

impl TrustSurface {
    /// Returns `true` for discovery surfaces where the trust filter applies.
    pub fn uses_trust_filter(self) -> bool {
        matches!(
            self,
            Self::Home | Self::Shorts | Self::Category | Self::Tag | Self::Recommendations
        )
    }

    /// Returns `true` for surfaces where the trust filter cannot be turned off.
    pub fn is_always_enforced(self) -> bool {
        matches!(self, Self::Recommendations)
    }

    /// Returns whether the trust filter is effectively active for this surface.
    pub fn is_active(self, config: &TrustFilterConfig) -> bool {
        self.uses_trust_filter() && (config.enabled || self.is_always_enforced())
    }
}

/// Cached or freshly fetched trust score for a single author pubkey.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrustScore {
    pub pubkey: String,
    pub personal: Option<f64>,
    pub global: Option<f64>,
    pub updated_at: u64,
    pub from_snapshot: bool,
}

/// Persisted toggle and first-disable warning acknowledgement state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustFilterConfig {
    pub enabled: bool,
    pub warning_acknowledged: bool,
}

impl Default for TrustFilterConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            warning_acknowledged: false,
        }
    }
}

/// Outcome of attempting to disable the trust filter.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DisableAttempt {
    ImmediateDisable,
    NeedsWarning,
}

impl TrustFilterConfig {
    /// Attempts to disable the filter.
    ///
    /// If the warning has not yet been acknowledged, keeps `enabled == true`
    /// and returns [`DisableAttempt::NeedsWarning`].
    pub fn request_disable(&mut self) -> DisableAttempt {
        if !self.enabled {
            return DisableAttempt::ImmediateDisable;
        }
        if !self.warning_acknowledged {
            return DisableAttempt::NeedsWarning;
        }
        self.enabled = false;
        DisableAttempt::ImmediateDisable
    }

    /// Confirms disabling the filter after the user acknowledged the warning.
    pub fn confirm_disable(&mut self) {
        self.warning_acknowledged = true;
        self.enabled = false;
    }

    /// Cancels the first-disable warning, leaving `enabled` and
    /// `warning_acknowledged` unchanged.
    pub fn cancel_disable(&mut self) {}

    /// Re-enables the trust filter.
    pub fn enable(&mut self) {
        self.enabled = true;
    }

    /// Serializes this configuration to JSON for local persistence.
    pub fn serialize_config(&self) -> Result<String, serde_json::Error> {
        serialize_config(self)
    }

    /// Deserializes a configuration from JSON.
    pub fn deserialize_config(json: &str) -> Result<Self, serde_json::Error> {
        deserialize_config(json)
    }
}

/// Serializes [`TrustFilterConfig`] to JSON.
pub fn serialize_config(config: &TrustFilterConfig) -> Result<String, serde_json::Error> {
    serde_json::to_string(config)
}

/// Deserializes [`TrustFilterConfig`] from JSON.
pub fn deserialize_config(json: &str) -> Result<TrustFilterConfig, serde_json::Error> {
    serde_json::from_str(json)
}

/// Reason an author did not pass the trust filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrustFilterReason {
    PersonalTooLow,
    GlobalTooLow,
    BothTooLow,
    MissingPersonalScore,
    MissingGlobalScore,
    MissingBothScores,
}

/// Decision returned by [`evaluate_trust`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrustDecision {
    Pass,
    FilteredOut { reason: TrustFilterReason },
    Unavailable { reason: String },
}

impl TrustDecision {
    pub fn is_pass(&self) -> bool {
        matches!(self, Self::Pass)
    }
}

/// Pure trust-filter decision matching `useTrustFilter.tsx`.
///
/// Rule when active:
/// - Exempt surfaces (`Search`, `Subscriptions`, `Profile`, `DirectLink`, `Chat`) pass.
/// - On toggleable surfaces when `config.enabled == false`, unknown authors pass.
/// - `Recommendations` is always enforced even when `config.enabled == false`.
/// - The current user (`owner_pubkey`) and followed authors (`followed_pubkeys`)
///   always pass the trust check (hard blocks remain enforced in `ModerationPolicy`).
/// - Otherwise both `personal >= 0.40` AND `global >= 0.20` are required.
/// - Missing/unknown scores do not pass while active.
pub fn evaluate_trust(
    pubkey: &str,
    surface: TrustSurface,
    config: &TrustFilterConfig,
    owner_pubkey: Option<&str>,
    followed_pubkeys: &HashSet<String>,
    score: Option<&TrustScore>,
) -> TrustDecision {
    if !surface.is_active(config) {
        return TrustDecision::Pass;
    }

    if owner_pubkey == Some(pubkey) || followed_pubkeys.contains(pubkey) {
        return TrustDecision::Pass;
    }

    let Some(score) = score else {
        return TrustDecision::Unavailable {
            reason: "Trust score unavailable while trust filter is active".to_string(),
        };
    };

    match (score.personal, score.global) {
        (None, None) => TrustDecision::FilteredOut {
            reason: TrustFilterReason::MissingBothScores,
        },
        (None, Some(_)) => TrustDecision::FilteredOut {
            reason: TrustFilterReason::MissingPersonalScore,
        },
        (Some(_), None) => TrustDecision::FilteredOut {
            reason: TrustFilterReason::MissingGlobalScore,
        },
        (Some(personal), Some(global)) => {
            let personal_ok = personal.is_finite() && personal >= PERSONAL_TRUST_THRESHOLD;
            let global_ok = global.is_finite() && global >= GLOBAL_TRUST_THRESHOLD;
            match (personal_ok, global_ok) {
                (true, true) => TrustDecision::Pass,
                (false, true) => TrustDecision::FilteredOut {
                    reason: TrustFilterReason::PersonalTooLow,
                },
                (true, false) => TrustDecision::FilteredOut {
                    reason: TrustFilterReason::GlobalTooLow,
                },
                (false, false) => TrustDecision::FilteredOut {
                    reason: TrustFilterReason::BothTooLow,
                },
            }
        }
    }
}

/// Replaceable trust-score transport adapter (e.g. Relatr or test double).
pub trait TrustScoreProvider: Send + Sync {
    fn fetch_scores(&self, pubkeys: &[String]) -> Result<Vec<TrustScore>, String>;
}

/// In-memory trust-score cache with bundled snapshot fallback and batch throttling.
///
/// Lookup order mirrors `useTrustScore`:
/// 1. Local cache
/// 2. Bundled snapshot (always treated as stale)
/// 3. Batched refresh (max [`MAX_BATCH_SIZE`] pubkeys, min [`MIN_BATCH_INTERVAL_SECS`] apart)
pub struct TrustScoreCache {
    local_cache: HashMap<String, TrustScore>,
    snapshot: HashMap<String, TrustScore>,
    last_batch_at: Option<u64>,
    generation: u64,
    last_error: Option<String>,
}

impl Default for TrustScoreCache {
    fn default() -> Self {
        Self::new()
    }
}

impl TrustScoreCache {
    pub fn new() -> Self {
        Self {
            local_cache: HashMap::new(),
            snapshot: HashMap::new(),
            last_batch_at: None,
            generation: 0,
            last_error: None,
        }
    }

    /// Loads bundled snapshot entries. Every entry is marked `from_snapshot: true`
    /// so it is always treated as stale and eligible for background refresh.
    pub fn load_snapshot(&mut self, entries: impl IntoIterator<Item = TrustScore>) {
        self.snapshot.clear();
        for mut entry in entries {
            entry.from_snapshot = true;
            self.snapshot.insert(entry.pubkey.clone(), entry);
        }
    }

    /// Returns a score using lookup order: local cache -> bundled snapshot.
    pub fn get(&self, pubkey: &str) -> Option<&TrustScore> {
        self.local_cache
            .get(pubkey)
            .or_else(|| self.snapshot.get(pubkey))
    }

    /// Returns `true` if `pubkey` is missing, comes from the bundled snapshot,
    /// or its local cached value is older than `ttl_secs`.
    pub fn is_stale(&self, pubkey: &str, now: u64, ttl_secs: u64) -> bool {
        match self.get(pubkey) {
            None => true,
            Some(entry) if entry.from_snapshot => true,
            Some(entry) => now.saturating_sub(entry.updated_at) >= ttl_secs,
        }
    }

    /// Current generation counter used to discard late responses.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Advances and returns the generation counter (e.g. when disabling the filter
    /// or switching accounts).
    pub fn advance_generation(&mut self) -> u64 {
        self.generation = self.generation.saturating_add(1);
        self.generation
    }

    /// Most recent provider error, if any, so the UI can explain missing scores.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Stores a fresh local score, overwriting any existing entry even if lower.
    pub fn insert_local(&mut self, mut score: TrustScore) {
        score.from_snapshot = false;
        self.local_cache.insert(score.pubkey.clone(), score);
    }

    /// Applies batch results only if the filter is still enabled and the generation matches.
    ///
    /// Returns `true` if applied, or `false` if ignored as stale/disabled.
    pub fn apply_batch_result(
        &mut self,
        expected_generation: u64,
        filter_enabled: bool,
        results: Vec<TrustScore>,
    ) -> bool {
        if !filter_enabled || expected_generation != self.generation {
            return false;
        }
        for score in results {
            self.insert_local(score);
        }
        true
    }

    /// Returns `true` when enough time has elapsed since the previous batch refresh.
    pub fn can_fetch_batch(&self, now: u64) -> bool {
        match self.last_batch_at {
            None => true,
            Some(last) => now.saturating_sub(last) >= MIN_BATCH_INTERVAL_SECS,
        }
    }

    /// Refreshes up to [`MAX_BATCH_SIZE`] missing/stale pubkeys from `provider`.
    ///
    /// - Ignores the request when `!filter_enabled` or `expected_generation != self.generation`.
    /// - Respects [`MIN_BATCH_INTERVAL_SECS`] between consecutive batches.
    /// - Keeps existing cached values on provider error and records `last_error`.
    /// - Accepts lower scores when a refresh succeeds.
    pub fn refresh_batch<P: TrustScoreProvider>(
        &mut self,
        provider: &P,
        requested: &[String],
        expected_generation: u64,
        filter_enabled: bool,
        now: u64,
        ttl_secs: u64,
    ) -> Result<usize, String> {
        if !filter_enabled || expected_generation != self.generation {
            return Ok(0);
        }
        if !self.can_fetch_batch(now) {
            return Ok(0);
        }

        let mut seen = HashSet::new();
        let mut batch = Vec::new();
        for pubkey in requested {
            if batch.len() >= MAX_BATCH_SIZE {
                break;
            }
            if !seen.insert(pubkey.as_str()) {
                continue;
            }
            if self.is_stale(pubkey, now, ttl_secs) {
                batch.push(pubkey.clone());
            }
        }

        if batch.is_empty() {
            return Ok(0);
        }

        self.last_batch_at = Some(now);
        match provider.fetch_scores(&batch) {
            Ok(results) => {
                let count = results.len();
                if self.apply_batch_result(expected_generation, filter_enabled, results) {
                    self.last_error = None;
                    Ok(count)
                } else {
                    Ok(0)
                }
            }
            Err(err) => {
                self.last_error = Some(err.clone());
                Err(err)
            }
        }
    }

    /// Clears local cached scores (e.g. on account switch) while retaining snapshot baseline.
    pub fn clear_local(&mut self) {
        self.local_cache.clear();
        self.last_batch_at = None;
        self.last_error = None;
        self.advance_generation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct MockProvider {
        calls: Arc<Mutex<Vec<Vec<String>>>>,
        response: Result<Vec<TrustScore>, String>,
    }

    impl MockProvider {
        fn ok(scores: Vec<TrustScore>) -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                response: Ok(scores),
            }
        }

        fn err(msg: &str) -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                response: Err(msg.to_string()),
            }
        }
    }

    impl TrustScoreProvider for MockProvider {
        fn fetch_scores(&self, pubkeys: &[String]) -> Result<Vec<TrustScore>, String> {
            self.calls.lock().unwrap().push(pubkeys.to_vec());
            self.response.clone()
        }
    }

    fn score(
        pubkey: &str,
        personal: Option<f64>,
        global: Option<f64>,
        updated_at: u64,
    ) -> TrustScore {
        TrustScore {
            pubkey: pubkey.to_string(),
            personal,
            global,
            updated_at,
            from_snapshot: false,
        }
    }

    #[test]
    fn surface_rules_match_spec() {
        for s in [
            TrustSurface::Home,
            TrustSurface::Shorts,
            TrustSurface::Category,
            TrustSurface::Tag,
            TrustSurface::Recommendations,
        ] {
            assert!(s.uses_trust_filter());
        }
        for s in [
            TrustSurface::Search,
            TrustSurface::Subscriptions,
            TrustSurface::Profile,
            TrustSurface::DirectLink,
            TrustSurface::Chat,
        ] {
            assert!(!s.uses_trust_filter());
        }
        assert!(TrustSurface::Recommendations.is_always_enforced());
        assert!(!TrustSurface::Home.is_always_enforced());
    }

    #[test]
    fn evaluate_trust_uses_and_thresholds_and_exact_boundaries() {
        let cfg = TrustFilterConfig::default();
        let followed = HashSet::new();

        // Exact boundary passes
        assert_eq!(
            evaluate_trust(
                "alice",
                TrustSurface::Home,
                &cfg,
                None,
                &followed,
                Some(&score("alice", Some(0.40), Some(0.20), 100))
            ),
            TrustDecision::Pass
        );

        // Personal below 40% fails even if global >= 20%
        assert_eq!(
            evaluate_trust(
                "alice",
                TrustSurface::Home,
                &cfg,
                None,
                &followed,
                Some(&score("alice", Some(0.399), Some(0.95), 100))
            ),
            TrustDecision::FilteredOut {
                reason: TrustFilterReason::PersonalTooLow
            }
        );

        // Global below 20% fails even if personal >= 40%
        assert_eq!(
            evaluate_trust(
                "alice",
                TrustSurface::Home,
                &cfg,
                None,
                &followed,
                Some(&score("alice", Some(0.95), Some(0.199), 100))
            ),
            TrustDecision::FilteredOut {
                reason: TrustFilterReason::GlobalTooLow
            }
        );

        // Both below
        assert_eq!(
            evaluate_trust(
                "alice",
                TrustSurface::Home,
                &cfg,
                None,
                &followed,
                Some(&score("alice", Some(0.10), Some(0.10), 100))
            ),
            TrustDecision::FilteredOut {
                reason: TrustFilterReason::BothTooLow
            }
        );
    }

    #[test]
    fn missing_scores_fail_when_active_and_pass_when_disabled_except_recommendations() {
        let on = TrustFilterConfig::default();
        let off = TrustFilterConfig {
            enabled: false,
            warning_acknowledged: true,
        };
        let followed = HashSet::new();

        assert!(matches!(
            evaluate_trust("unknown", TrustSurface::Home, &on, None, &followed, None),
            TrustDecision::Unavailable { .. }
        ));
        assert_eq!(
            evaluate_trust("unknown", TrustSurface::Home, &off, None, &followed, None),
            TrustDecision::Pass
        );
        assert!(matches!(
            evaluate_trust(
                "unknown",
                TrustSurface::Recommendations,
                &off,
                None,
                &followed,
                None
            ),
            TrustDecision::Unavailable { .. }
        ));
        assert_eq!(
            evaluate_trust("unknown", TrustSurface::Search, &on, None, &followed, None),
            TrustDecision::Pass
        );
    }

    #[test]
    fn owner_and_followed_authors_always_bypass_trust_score() {
        let cfg = TrustFilterConfig::default();
        let mut followed = HashSet::new();
        followed.insert("bob".to_string());

        assert_eq!(
            evaluate_trust(
                "me",
                TrustSurface::Recommendations,
                &cfg,
                Some("me"),
                &followed,
                None
            ),
            TrustDecision::Pass
        );
        assert_eq!(
            evaluate_trust(
                "bob",
                TrustSurface::Home,
                &cfg,
                Some("me"),
                &followed,
                Some(&score("bob", Some(0.0), Some(0.0), 1))
            ),
            TrustDecision::Pass
        );

        // Removing follow restores filtering
        followed.remove("bob");
        assert_eq!(
            evaluate_trust(
                "bob",
                TrustSurface::Home,
                &cfg,
                Some("me"),
                &followed,
                Some(&score("bob", Some(0.0), Some(0.0), 1))
            ),
            TrustDecision::FilteredOut {
                reason: TrustFilterReason::BothTooLow
            }
        );
    }

    #[test]
    fn first_disable_requires_warning_and_cancel_preserves_state() {
        let mut cfg = TrustFilterConfig::default();
        assert_eq!(cfg.request_disable(), DisableAttempt::NeedsWarning);
        assert!(cfg.enabled);
        assert!(!cfg.warning_acknowledged);

        cfg.cancel_disable();
        assert!(cfg.enabled);
        assert!(!cfg.warning_acknowledged);

        cfg.confirm_disable();
        assert!(!cfg.enabled);
        assert!(cfg.warning_acknowledged);

        cfg.enable();
        assert!(cfg.enabled);
        assert_eq!(cfg.request_disable(), DisableAttempt::ImmediateDisable);
        assert!(!cfg.enabled);
    }

    #[test]
    fn config_json_round_trip() {
        let original = TrustFilterConfig {
            enabled: false,
            warning_acknowledged: true,
        };
        let json = serialize_config(&original).unwrap();
        let parsed = deserialize_config(&json).unwrap();
        assert_eq!(parsed, original);
    }

    #[test]
    fn cache_lookup_order_snapshot_staleness_and_lower_score_override() {
        let mut cache = TrustScoreCache::new();
        cache.load_snapshot([score("alice", Some(0.9), Some(0.9), 100)]);

        let snap = cache.get("alice").unwrap();
        assert!(snap.from_snapshot);
        assert!(cache.is_stale("alice", 100, 86_400));

        // Fresh lower score overrides snapshot
        let generation = cache.generation();
        let provider = MockProvider::ok(vec![score("alice", Some(0.1), Some(0.1), 101)]);
        let updated = cache
            .refresh_batch(
                &provider,
                &["alice".to_string()],
                generation,
                true,
                101,
                86_400,
            )
            .unwrap();
        assert_eq!(updated, 1);

        let local = cache.get("alice").unwrap();
        assert!(!local.from_snapshot);
        assert_eq!(local.personal, Some(0.1));
        assert_eq!(local.global, Some(0.1));
        assert!(!cache.is_stale("alice", 105, 86_400));
    }

    #[test]
    fn cache_keeps_existing_values_on_error_and_records_reason() {
        let mut cache = TrustScoreCache::new();
        cache.insert_local(score("alice", Some(0.8), Some(0.5), 1));
        let generation = cache.generation();

        let provider = MockProvider::err("relay offline");
        let res = cache.refresh_batch(&provider, &["alice".to_string()], generation, true, 100, 10);
        assert!(res.is_err());
        assert_eq!(cache.last_error(), Some("relay offline"));
        assert_eq!(cache.get("alice").unwrap().personal, Some(0.8));
    }

    #[test]
    fn cache_enforces_batch_size_and_min_interval() {
        let mut cache = TrustScoreCache::new();
        let generation = cache.generation();
        let pubkeys: Vec<String> = (0..30).map(|i| format!("pk{i}")).collect();
        let provider = MockProvider::ok(Vec::new());

        cache
            .refresh_batch(&provider, &pubkeys, generation, true, 100, 60)
            .unwrap();
        assert_eq!(provider.calls.lock().unwrap().len(), 1);
        assert_eq!(provider.calls.lock().unwrap()[0].len(), MAX_BATCH_SIZE);

        // Within 10s interval -> skipped
        cache
            .refresh_batch(&provider, &pubkeys, generation, true, 109, 60)
            .unwrap();
        assert_eq!(provider.calls.lock().unwrap().len(), 1);

        // At 10s interval -> allowed
        cache
            .refresh_batch(&provider, &pubkeys, generation, true, 110, 60)
            .unwrap();
        assert_eq!(provider.calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn cache_ignores_late_responses_when_disabled_or_generation_changes() {
        let mut cache = TrustScoreCache::new();
        let old_gen = cache.generation();
        cache.advance_generation();

        assert!(!cache.apply_batch_result(
            old_gen,
            true,
            vec![score("alice", Some(0.9), Some(0.9), 10)]
        ));
        assert!(cache.get("alice").is_none());

        let current_gen = cache.generation();
        assert!(!cache.apply_batch_result(
            current_gen,
            false,
            vec![score("alice", Some(0.9), Some(0.9), 10)]
        ));
        assert!(cache.get("alice").is_none());
    }
}
