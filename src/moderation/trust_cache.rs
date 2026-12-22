//! Personal trust scores on disk, and which of them to ask the service for next.
//!
//! As in the web app, an expired score stays visible until a newer one replaces it.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::relatr::Answer;
use super::trust::{MAX_BATCH_SIZE, MIN_BATCH_INTERVAL_SECS};

const DAY_SECS: u64 = 24 * 60 * 60;
/// Age at which a score is asked for again.
const TTL_SECS: u64 = DAY_SECS;
/// Age at which an entry that nobody asked for again is dropped.
const MAX_AGE_SECS: u64 = 30 * DAY_SECS;
/// How many expired scores are renewed after the start without being on screen.
const START_REFRESH: usize = 100;
const MAX_ATTEMPTS: u8 = 3;
const FAILURE_PAUSE: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    /// `None` if the service has no score for the account.
    score: Option<f64>,
    /// When the service answered, in Unix seconds.
    at: u64,
}

impl Entry {
    fn is_older_than(&self, secs: u64, now: u64) -> bool {
        // A clock that was wrong once must not keep an entry fresh for years.
        self.at.abs_diff(now) >= secs
    }
}

/// Rendering only records demand ([`Self::get`]); the app loop sends one bounded batch at
/// a time.
#[derive(Default)]
pub struct PersonalScores {
    entries: HashMap<String, Entry>,
    missing: RefCell<BTreeSet<String>>,
    /// Has an old answer to show meanwhile, so it waits behind `missing`.
    expired: RefCell<BTreeSet<String>>,
    /// Answers without a score.
    attempts: HashMap<String, u8>,
    /// Given up on for this run, because the service refused to answer.
    refused: HashSet<String>,
    in_flight: bool,
    not_before: Option<Instant>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn cache_path() -> Option<PathBuf> {
    Some(crate::paths::data_dir()?.join("trust_scores.json"))
}

impl PersonalScores {
    /// Reads the scores of earlier runs and queues recently expired ones for renewal.
    pub fn load() -> Self {
        let entries = cache_path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default();
        Self::with_entries(entries, unix_now())
    }

    fn with_entries(mut entries: HashMap<String, Entry>, now: u64) -> Self {
        entries.retain(|_, entry| !entry.is_older_than(MAX_AGE_SECS, now));
        let mut expired: Vec<_> = entries
            .iter()
            .filter(|(_, entry)| entry.score.is_some() && entry.is_older_than(TTL_SECS, now))
            .collect();
        expired.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.at));
        let expired = expired
            .into_iter()
            .take(START_REFRESH)
            .map(|(pubkey, _)| pubkey.clone())
            .collect();
        Self {
            entries,
            expired: RefCell::new(expired),
            ..Default::default()
        }
    }

    pub fn save(&self) {
        if let Some(path) = cache_path()
            && let Ok(json) = serde_json::to_vec(&self.entries)
        {
            crate::persist::write_in_background(path, json);
        }
    }

    /// The last known score of `pubkey`, asking for it if it is unknown or expired.
    pub fn get(&self, pubkey: &str) -> Option<f64> {
        self.get_at(pubkey, unix_now())
    }

    fn get_at(&self, pubkey: &str, now: u64) -> Option<f64> {
        let entry = self.entries.get(pubkey);
        if entry.is_none_or(|entry| entry.is_older_than(TTL_SECS, now)) {
            let queue = if entry.is_none() {
                &self.missing
            } else {
                &self.expired
            };
            if !queue.borrow().contains(pubkey) {
                queue.borrow_mut().insert(pubkey.to_owned());
            }
        }
        entry?.score
    }

    /// The next accounts to ask for; empty while a request runs or the pause after it lasts.
    /// Never contains `own_pubkey`, which would tell the service who asks.
    pub fn take_batch(&mut self, own_pubkey: Option<&str>, now: Instant) -> Vec<String> {
        self.take_batch_at(own_pubkey, now, unix_now())
    }

    fn take_batch_at(&mut self, own_pubkey: Option<&str>, now: Instant, unix: u64) -> Vec<String> {
        if self.in_flight || self.not_before.is_some_and(|at| now < at) {
            return Vec::new();
        }
        let (entries, refused) = (&self.entries, &self.refused);
        let mut batch = Vec::new();
        for queue in [&mut self.missing, &mut self.expired] {
            let queue = queue.get_mut();
            // Rendering goes on asking while the answer is under way.
            queue.retain(|pubkey| {
                own_pubkey != Some(pubkey.as_str())
                    && !refused.contains(pubkey)
                    && entries
                        .get(pubkey)
                        .is_none_or(|entry| entry.is_older_than(TTL_SECS, unix))
            });
            while batch.len() < MAX_BATCH_SIZE
                && let Some(pubkey) = queue.pop_first()
            {
                batch.push(pubkey);
            }
        }
        self.in_flight = !batch.is_empty();
        batch
    }

    /// Forgets who is still to be asked for, once nobody wants to see scores any more.
    pub fn clear_demand(&mut self) {
        self.missing.get_mut().clear();
        self.expired.get_mut().clear();
    }

    /// Stores the answer to `batch`; `None` if the service could not be reached. Accounts
    /// without a score are asked for again, up to [`MAX_ATTEMPTS`] answers in total, and
    /// then left alone until the entry expires.
    pub fn finish_batch(&mut self, batch: Vec<String>, answer: Option<Answer>, now: Instant) {
        self.finish_batch_at(batch, answer, now, unix_now());
    }

    fn finish_batch_at(
        &mut self,
        batch: Vec<String>,
        answer: Option<Answer>,
        now: Instant,
        unix: u64,
    ) {
        self.in_flight = false;
        let pause = if answer.is_some() {
            Duration::from_secs(MIN_BATCH_INTERVAL_SECS)
        } else {
            FAILURE_PAUSE
        };
        self.not_before = Some(now + pause);
        // Being offline says nothing about the accounts.
        let Some(answer) = answer else {
            for pubkey in &batch {
                self.get_at(pubkey, unix);
            }
            return;
        };
        let (found, refused) = match answer {
            Answer::Scores(found) => (found.into_iter().collect(), false),
            Answer::Refused => (HashMap::new(), true),
        };
        for pubkey in batch {
            let score = found.get(&pubkey).copied();
            if score.is_none() {
                let attempts = self.attempts.entry(pubkey.clone()).or_default();
                *attempts += 1;
                if *attempts < MAX_ATTEMPTS {
                    self.get_at(&pubkey, unix);
                    continue;
                }
            }
            self.attempts.remove(&pubkey);
            if refused {
                self.refused.insert(pubkey);
                continue;
            }
            // Without a new score, the old one is still the best guess.
            let score = score.or_else(|| self.entries.get(&pubkey)?.score);
            self.entries.insert(pubkey, Entry { score, at: unix });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;
    const PAUSE: Duration = Duration::from_secs(MIN_BATCH_INTERVAL_SECS);

    fn entry(score: Option<f64>, age: u64) -> Entry {
        Entry {
            score,
            at: NOW - age,
        }
    }

    #[test]
    fn batches_are_bounded_and_paused() {
        let mut scores = PersonalScores::default();
        let start = Instant::now();
        for i in 0..25 {
            assert_eq!(scores.get_at(&format!("{i:02}"), NOW), None);
        }
        let first = scores.take_batch_at(None, start, NOW);
        assert_eq!(first.len(), MAX_BATCH_SIZE);
        assert!(
            scores.take_batch_at(None, start, NOW).is_empty(),
            "one at a time"
        );

        // Rendering asks again while the answer is under way; a stranger is ignored.
        scores.get_at("01", NOW);
        let mut found: Vec<_> = first.iter().map(|k| (k.clone(), 0.5)).collect();
        found.push(("stranger".into(), 1.0));
        scores.finish_batch_at(first, Some(Answer::Scores(found)), start, NOW);
        assert_eq!(scores.get_at("01", NOW), Some(0.5));
        assert_eq!(scores.get_at("stranger", NOW), None);
        assert!(scores.take_batch_at(None, start, NOW).is_empty(), "pause");
        let second = scores.take_batch_at(None, start + PAUSE, NOW);
        assert_eq!(second, ["20", "21", "22", "23", "24", "stranger"]);
    }

    #[test]
    fn accounts_without_a_score_rest_until_the_next_day() {
        let mut scores = PersonalScores::default();
        let mut now = Instant::now();
        let mut asked = 0;
        for _ in 0..10 {
            scores.get_at("aa", NOW);
            let batch = scores.take_batch_at(None, now, NOW);
            asked += batch.len();
            scores.finish_batch_at(batch, Some(Answer::Scores(Vec::new())), now, NOW);
            now += PAUSE;
        }
        assert_eq!(asked, usize::from(MAX_ATTEMPTS));
        scores.get_at("aa", NOW + TTL_SECS);
        assert_eq!(scores.take_batch_at(None, now, NOW + TTL_SECS), ["aa"]);
    }

    #[test]
    fn expired_scores_stay_visible_and_wait_behind_unknown_ones() {
        let entries = HashMap::from([
            ("aa".to_string(), entry(Some(0.8), TTL_SECS)),
            ("bb".to_string(), entry(Some(0.6), TTL_SECS - 1)),
        ]);
        let mut scores = PersonalScores::with_entries(entries, NOW);
        assert_eq!(scores.get_at("aa", NOW), Some(0.8));
        assert_eq!(scores.get_at("bb", NOW), Some(0.6));
        assert_eq!(scores.get_at("cc", NOW), None);
        let start = Instant::now();
        let batch = scores.take_batch_at(None, start, NOW);
        assert_eq!(batch, ["cc", "aa"]);
        let found = vec![("cc".to_string(), 0.1), ("aa".to_string(), 0.2)];
        scores.finish_batch_at(batch, Some(Answer::Scores(found)), start, NOW);
        assert_eq!(scores.get_at("aa", NOW), Some(0.2));
        assert!(scores.take_batch_at(None, start + PAUSE, NOW).is_empty());
    }

    #[test]
    fn start_renews_expired_scores_and_drops_ancient_ones() {
        let mut entries: HashMap<_, _> = (0..150)
            .map(|i| (format!("{i:03}"), entry(Some(0.5), TTL_SECS + i)))
            .collect();
        entries.insert("ancient".into(), entry(Some(0.5), MAX_AGE_SECS));
        entries.insert("unscored".into(), entry(None, TTL_SECS));
        let scores = PersonalScores::with_entries(entries, NOW);
        let queued = scores.expired.borrow();
        assert_eq!(queued.len(), START_REFRESH);
        assert_eq!(queued.last().unwrap(), "099", "newest first");
        assert!(!scores.entries.contains_key("ancient"));
    }

    #[test]
    fn outages_do_not_use_up_attempts() {
        let mut scores = PersonalScores::default();
        let mut now = Instant::now();
        for _ in 0..5 {
            scores.get_at("aa", NOW);
            assert_eq!(scores.take_batch_at(None, now, NOW), ["aa"]);
            scores.finish_batch_at(vec!["aa".into()], None, now, NOW);
            let soon = now + Duration::from_secs(30);
            assert!(scores.take_batch_at(None, soon, NOW).is_empty());
            now += FAILURE_PAUSE;
        }
        scores.get_at("aa", NOW);
        scores.clear_demand();
        assert!(scores.take_batch_at(None, now, NOW).is_empty());
    }

    #[test]
    fn a_failed_start_refresh_is_tried_again() {
        let entries = HashMap::from([("aa".to_string(), entry(Some(0.8), TTL_SECS))]);
        let mut scores = PersonalScores::with_entries(entries, NOW);
        let start = Instant::now();
        let batch = scores.take_batch_at(None, start, NOW);
        scores.finish_batch_at(batch, None, start, NOW);
        assert_eq!(
            scores.take_batch_at(None, start + FAILURE_PAUSE, NOW),
            ["aa"]
        );
    }

    #[test]
    fn refusals_are_not_remembered_as_answers() {
        let entries = HashMap::from([("aa".to_string(), entry(Some(0.8), TTL_SECS))]);
        let mut scores = PersonalScores::with_entries(entries.clone(), NOW);
        let mut now = Instant::now();
        let mut asked = 0;
        for _ in 0..10 {
            assert_eq!(scores.get_at("aa", NOW), Some(0.8));
            let batch = scores.take_batch_at(None, now, NOW);
            asked += batch.len();
            scores.finish_batch_at(batch, Some(Answer::Refused), now, NOW);
            now += PAUSE;
        }
        assert_eq!(asked, usize::from(MAX_ATTEMPTS));
        assert_eq!(scores.entries, entries);
    }

    #[test]
    fn the_own_account_is_never_asked_for() {
        let entries = HashMap::from([("me".to_string(), entry(Some(0.8), TTL_SECS))]);
        let mut scores = PersonalScores::with_entries(entries, NOW);
        scores.get_at("aa", NOW);
        let batch = scores.take_batch_at(Some("me"), Instant::now(), NOW);
        assert_eq!(batch, ["aa"]);
    }

    #[test]
    fn entries_survive_a_restart() {
        let entries = HashMap::from([
            ("aa".to_string(), entry(Some(0.8), 5)),
            ("bb".to_string(), entry(None, 5)),
        ]);
        let json = serde_json::to_vec(&entries).unwrap();
        let read: HashMap<String, Entry> = serde_json::from_slice(&json).unwrap();
        assert_eq!(read, entries);
    }
}
