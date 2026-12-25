//! In-memory image cache shared by every view: loaded images with a soft byte budget
//! (least recently used first), the set of images being fetched, and failure memory
//! with backoff. Views request images while rendering; the app loop drains those
//! requests. Free of GPUI types so it can be unit-tested.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::time::{Duration, Instant};

/// Waits before retrying a failed image, by attempt. After the last one the image is
/// given up for the session (until [`ImageCache::clear_failures`]).
const RETRY_BACKOFF: [Duration; 3] = [
    Duration::from_secs(15),
    Duration::from_secs(60),
    Duration::from_secs(300),
];

struct Entry<T> {
    value: T,
    bytes: usize,
    last_used: Cell<u64>,
    /// When to fetch the image again; it stays on screen meanwhile. None = never.
    expires: Option<Instant>,
    /// Whether the app was already told that `expires` passed.
    announced: bool,
}

impl<T> Entry<T> {
    fn expired(&self, now: Instant) -> bool {
        self.expires.is_some_and(|at| at <= now)
    }
}

struct Failure {
    attempts: usize,
    /// None once the image is given up.
    retry_at: Option<Instant>,
    /// Whether the app was already told that `retry_at` passed.
    announced: bool,
}

pub(crate) struct ImageCache<K, T, R> {
    loaded: HashMap<K, Entry<T>>,
    bytes: usize,
    budget: usize,
    in_flight: HashSet<K>,
    failed: HashMap<K, Failure>,
    frame: u64,
    requested: RefCell<Vec<(K, R)>>,
}

impl<K: Clone + Eq + Hash, T: Clone, R> ImageCache<K, T, R> {
    pub(crate) fn new(budget_bytes: usize) -> Self {
        Self {
            loaded: HashMap::new(),
            bytes: 0,
            budget: budget_bytes,
            in_flight: HashSet::new(),
            failed: HashMap::new(),
            frame: 0,
            requested: RefCell::new(Vec::new()),
        }
    }

    /// Starts a new render frame. Images used in this or the previous frame are never
    /// evicted, so lists that render every card each frame do not reload in a loop.
    pub(crate) fn begin_frame(&mut self) {
        self.frame += 1;
        self.requested.get_mut().clear();
    }

    /// Layout can build off-screen cards. Only a visible card should refresh recency.
    pub(crate) fn peek(&self, key: &K) -> Option<T> {
        self.loaded.get(key).map(|entry| entry.value.clone())
    }

    pub(crate) fn can_request(&self, key: &K, now: Instant) -> bool {
        self.loaded.get(key).is_none_or(|entry| entry.expired(now))
            && !self.in_flight.contains(key)
            && self
                .failed
                .get(key)
                .is_none_or(|failure| failure.retry_at.is_some_and(|at| at <= now))
    }

    /// Whether the last attempt failed and nothing is loaded.
    pub(crate) fn has_failed(&self, key: &K) -> bool {
        !self.loaded.contains_key(key) && self.failed.contains_key(key)
    }

    /// The loaded image for `key`, marked as used in this frame.
    pub(crate) fn get(&self, key: &K) -> Option<T> {
        let entry = self.loaded.get(key)?;
        entry.last_used.set(self.frame);
        Some(entry.value.clone())
    }

    /// Records that a view wants `key` but it is not loaded, or expired. Ignored while it is being
    /// fetched or waiting out a failure backoff. `source` is built only when needed.
    pub(crate) fn request(&self, key: K, now: Instant, source: impl FnOnce() -> R) {
        if !self.can_request(&key, now) {
            return;
        }
        let mut requested = self.requested.borrow_mut();
        if requested.iter().any(|(k, _)| k == &key) {
            return;
        }
        requested.push((key, source()));
    }

    /// Takes the pending requests to fetch and marks them as being fetched.
    pub(crate) fn take_requests(&mut self) -> Vec<(K, R)> {
        let requests: Vec<(K, R)> = std::mem::take(self.requested.get_mut());
        let mut out = Vec::with_capacity(requests.len());
        for (key, source) in requests {
            if !self.in_flight.insert(key.clone()) {
                continue;
            }
            out.push((key, source));
        }
        out
    }

    /// Stores a fetch result, to be fetched again after `max_age` if given. A failure keeps
    /// the image that is already there. Returns images replaced, or evicted to stay within
    /// the budget; the caller must release them from the GPU (`Window::drop_image`).
    pub(crate) fn finish(
        &mut self,
        key: K,
        result: Option<(T, usize)>,
        max_age: Option<Duration>,
        now: Instant,
    ) -> Vec<T> {
        self.in_flight.remove(&key);
        let Some((value, bytes)) = result else {
            let failure = self.failed.entry(key).or_insert(Failure {
                attempts: 0,
                retry_at: None,
                announced: false,
            });
            failure.attempts += 1;
            // The preview of a running stream is never given up.
            let last_wait = max_age.and(RETRY_BACKOFF.last());
            failure.retry_at = RETRY_BACKOFF
                .get(failure.attempts - 1)
                .or(last_wait)
                .map(|wait| now + *wait);
            failure.announced = false;
            return Vec::new();
        };
        self.failed.remove(&key);
        let replaced = self.loaded.insert(
            key,
            Entry {
                value,
                bytes,
                last_used: Cell::new(self.frame),
                expires: max_age.map(|age| now + age),
                announced: false,
            },
        );
        self.bytes += bytes;
        let mut released = Vec::new();
        if let Some(old) = replaced {
            self.bytes -= old.bytes;
            released.push(old.value);
        }
        released.extend(self.evict_over_budget());
        released
    }

    pub(crate) fn evict_over_budget(&mut self) -> Vec<T> {
        let mut evicted = Vec::new();
        if self.bytes <= self.budget {
            return evicted;
        }
        let keep_from = self.frame.saturating_sub(1);
        let mut candidates: Vec<(u64, K)> = self
            .loaded
            .iter()
            .filter(|(_, e)| e.last_used.get() < keep_from)
            .map(|(k, e)| (e.last_used.get(), k.clone()))
            .collect();
        candidates.sort_by_key(|(used, _)| *used);
        for (_, key) in candidates {
            if self.bytes <= self.budget {
                break;
            }
            if let Some(entry) = self.loaded.remove(&key) {
                self.bytes -= entry.bytes;
                evicted.push(entry.value);
            }
        }
        evicted
    }

    /// True once when a failed image's retry time has passed or an image on screen expired,
    /// so a screen that does not re-render by itself can be redrawn and request it again.
    pub(crate) fn take_due_retry(&mut self, now: Instant) -> bool {
        let mut due = false;
        for failure in self.failed.values_mut() {
            if !failure.announced && failure.retry_at.is_some_and(|at| at <= now) {
                failure.announced = true;
                due = true;
            }
        }
        let on_screen_from = self.frame.saturating_sub(1);
        for entry in self.loaded.values_mut() {
            if !entry.announced && entry.expired(now) && entry.last_used.get() >= on_screen_from {
                entry.announced = true;
                due = true;
            }
        }
        due
    }

    /// Forgets failures, e.g. after settings changed which URLs are tried.
    pub(crate) fn clear_failures(&mut self) {
        self.failed.clear();
    }

    pub(crate) fn cancel_requests(&mut self) {
        self.requested.get_mut().clear();
        self.in_flight.clear();
    }

    #[cfg(test)]
    pub(crate) fn loaded_bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Cache = ImageCache<&'static str, u32, &'static str>;

    #[test]
    fn requests_are_deduplicated_and_marked_in_flight() {
        let mut cache = Cache::new(100);
        let now = Instant::now();
        cache.request("a", now, || "src-a");
        cache.request("a", now, || "src-a");
        assert_eq!(cache.take_requests(), vec![("a", "src-a")]);
        // In flight: not requested again.
        cache.request("a", now, || "src-a");
        assert!(cache.take_requests().is_empty());
        cache.finish("a", Some((1, 10)), None, now);
        assert_eq!(cache.get(&"a"), Some(1));
        cache.request("a", now, || "src-a");
        assert!(cache.take_requests().is_empty());
    }

    #[test]
    fn failures_back_off_and_then_give_up() {
        let mut cache = Cache::new(100);
        let start = Instant::now();
        let mut now = start;
        for wait in RETRY_BACKOFF {
            cache.request("a", now, || "src");
            assert_eq!(cache.take_requests().len(), 1);
            cache.finish("a", None, None, now);
            cache.request("a", now, || "src");
            assert!(cache.take_requests().is_empty(), "waits out the backoff");
            assert!(!cache.take_due_retry(now));
            now += wait;
            assert!(cache.take_due_retry(now), "announced once");
            assert!(!cache.take_due_retry(now));
        }
        // One more failure after the last backoff gives the image up.
        cache.request("a", now, || "src");
        assert_eq!(cache.take_requests().len(), 1);
        cache.finish("a", None, None, now);
        cache.request("a", now + Duration::from_secs(3600), || "src");
        assert!(cache.take_requests().is_empty(), "given up");
        cache.clear_failures();
        cache.request("a", now, || "src");
        assert_eq!(cache.take_requests().len(), 1);
    }

    #[test]
    fn expired_images_stay_visible_until_a_new_one_arrives() {
        const MAX_AGE: Duration = Duration::from_secs(300);
        let mut cache = Cache::new(100);
        let start = Instant::now();
        cache.request("live", start, || "src");
        cache.take_requests();
        cache.finish("live", Some((1, 10)), Some(MAX_AGE), start);
        assert!(!cache.can_request(&"live", start + MAX_AGE / 2));
        assert!(!cache.take_due_retry(start + MAX_AGE / 2));

        let later = start + MAX_AGE;
        assert!(cache.take_due_retry(later), "announced once");
        assert!(!cache.take_due_retry(later));
        cache.request("live", later, || "src");
        assert_eq!(cache.take_requests().len(), 1);
        assert_eq!(cache.get(&"live"), Some(1));

        // A failed refresh keeps the old image and waits before the next attempt.
        assert!(cache.finish("live", None, Some(MAX_AGE), later).is_empty());
        assert_eq!(cache.get(&"live"), Some(1));
        assert!(!cache.can_request(&"live", later));

        // It keeps trying, however long the network is gone.
        let mut retry = later + RETRY_BACKOFF[0];
        for _ in 0..10 {
            cache.request("live", retry, || "src");
            assert_eq!(cache.take_requests().len(), 1);
            cache.finish("live", None, Some(MAX_AGE), retry);
            retry += RETRY_BACKOFF[2];
        }
        cache.request("live", retry, || "src");
        assert_eq!(cache.take_requests().len(), 1);
        let released = cache.finish("live", Some((2, 20)), Some(MAX_AGE), retry);
        assert_eq!(released, vec![1], "the old image leaves the GPU");
        assert_eq!(cache.loaded_bytes(), 20);
        assert!(!cache.can_request(&"live", retry));
    }

    #[test]
    fn offscreen_layout_neither_dispatches_stale_requests_nor_pins_images() {
        let mut cache = Cache::new(1);
        let now = Instant::now();
        cache.request("gone", now, || "src");
        cache.begin_frame();
        assert!(cache.take_requests().is_empty());
        cache.request("a", now, || "src");
        cache.take_requests();
        assert!(cache.finish("a", Some((1, 2)), None, now).is_empty());
        cache.begin_frame();
        assert!(cache.evict_over_budget().is_empty());
        cache.begin_frame();
        assert_eq!(cache.peek(&"a"), Some(1));
        assert_eq!(cache.evict_over_budget(), vec![1]);
    }

    #[test]
    fn eviction_keeps_recently_used_images_and_frees_the_oldest() {
        let mut cache = Cache::new(25);
        let now = Instant::now();
        for (key, value) in [("a", 1), ("b", 2)] {
            cache.request(key, now, || "src");
            cache.take_requests();
            cache.finish(key, Some((value, 10)), None, now);
            cache.begin_frame();
            cache.begin_frame();
        }
        cache.get(&"a");
        // Over budget: "b" is the least recently used and not on screen.
        cache.begin_frame();
        cache.request("c", now, || "src");
        cache.take_requests();
        let evicted = cache.finish("c", Some((3, 10)), None, now);
        assert_eq!(evicted, vec![2]);
        assert_eq!(cache.loaded_bytes(), 20);
        assert_eq!(cache.get(&"b"), None);

        // Images used in the current or previous frame stay, even over budget.
        cache.get(&"a");
        cache.get(&"c");
        cache.request("d", now, || "src");
        cache.take_requests();
        assert!(cache.finish("d", Some((4, 10)), None, now).is_empty());
        assert_eq!(cache.loaded_bytes(), 30);
    }
}
