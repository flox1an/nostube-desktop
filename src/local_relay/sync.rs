//! All upstream activity is read-only. A changed plan cancels its predecessor.
use super::{Store, audio, subscription_filters, videos};
use crate::{
    community::{comments::build_comment_filters, reactions::build_reaction_filters},
    video_ref::VideoRef,
};
use nostr_database::NostrDatabase;
use nostr_sdk::prelude::*;
use std::{sync::Arc, time::Duration};
use tokio::sync::watch;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Plan {
    pub relays: Vec<String>,
    /// Relays queried by the Negentropy audio sync (`relays` plus audio discovery relays).
    pub audio_relays: Vec<String>,
    pub owner: Option<String>,
    pub authors: Vec<String>,
    /// Only set while the video is on stage (comments are visible).
    pub video: Option<VideoRef>,
    /// True while an audio view is open, so guests also get Negentropy audio sync.
    pub audio_active: bool,
    /// No window of the app is active. Slows the repair schedule, never restarts.
    pub inactive: bool,
}

/// How long a guest client outlives its video, so list/player switches reuse it.
const IDLE_GRACE: Duration = Duration::from_secs(120);

impl Plan {
    fn idle(&self) -> bool {
        self.owner.is_none() && self.video.is_none() && !self.audio_active
    }
    /// Going idle does not restart; `worker` closes the client after `IDLE_GRACE`.
    fn restart_for(&self, next: &Self) -> bool {
        self.owner != next.owner
            || self.relays != next.relays
            || self.audio_relays != next.audio_relays
            || self.authors != next.authors
            || (self.idle() && !next.idle())
    }
}

/// Repair jobs of `background` and `global_video_sync`.
#[derive(Clone, Copy)]
enum Job {
    /// One follow group without a live subscription (index 6 and up).
    RestFetch,
    /// One group with a live subscription; safety net after a relay CLOSED.
    LiveFetch,
    Negentropy,
    /// Likes from others on own videos.
    Likes,
    Global,
}

const JOBS: [Job; 4] = [Job::RestFetch, Job::LiveFetch, Job::Negentropy, Job::Likes];
/// Follow groups that get a long-lived subscription.
const LIVE_GROUPS: usize = 6;
const FIRST_RUN_SECS: u64 = 5;

/// Seconds between two runs of a job.
fn period(job: Job, inactive: bool) -> u64 {
    let (active, idle) = match job {
        Job::RestFetch | Job::Likes => (90, 600),
        Job::LiveFetch => (600, 3600),
        Job::Negentropy => (360, 3600),
        Job::Global => (900, 3600),
    };
    if inactive { idle } else { active }
}

/// Seconds until a job is due. `last` is its last start (wall clock, so sleep
/// counts), `None` before the first run. A clock set back never blocks a job.
fn due_in(last: Option<u64>, started: u64, now: u64, period: u64) -> u64 {
    match last {
        None if now < started => 0,
        None => (started + FIRST_RUN_SECS)
            .saturating_sub(now)
            .min(FIRST_RUN_SECS),
        Some(last) if last > now => 0,
        Some(last) => (last + period).saturating_sub(now),
    }
}

/// Round-robin pick from `from..to`; `None` when the range is empty.
fn pick(counter: usize, from: usize, to: usize) -> Option<usize> {
    (to > from).then(|| from + counter % (to - from))
}

/// Waits until `remaining(inactive, now)` is zero. Plan changes only recompute the
/// rest of the wait, they never restart it.
async fn wait_due(changes: &mut watch::Receiver<Plan>, remaining: impl Fn(bool, u64) -> u64) {
    loop {
        let inactive = changes.borrow_and_update().inactive;
        let wait = remaining(inactive, Timestamp::now().as_secs());
        if wait == 0 {
            return;
        }
        tokio::select! {
            _=tokio::time::sleep(Duration::from_secs(wait))=>{}
            changed=changes.changed()=>if changed.is_err() {
                return std::future::pending().await;
            },
        }
    }
}

/// Resolves true when the sender is gone, false when the client should be replaced.
async fn replaced(rx: &mut watch::Receiver<Plan>, plan: &Plan) -> bool {
    let mut idle_since: Option<tokio::time::Instant> = None;
    loop {
        let next = rx.borrow_and_update().clone();
        if plan.restart_for(&next) {
            return false;
        }
        let grace = if next.idle() && !plan.idle() {
            Some(*idle_since.get_or_insert_with(tokio::time::Instant::now) + IDLE_GRACE)
        } else {
            idle_since = None;
            None
        };
        tokio::select! {
            changed=rx.changed()=>if changed.is_err() {
                return true;
            },
            _=async {
                match grace {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            }=>return false,
        }
    }
}

pub(super) async fn worker(db: Arc<Store>, mut rx: watch::Receiver<Plan>) {
    loop {
        let plan = rx.borrow_and_update().clone();
        let client = Client::builder().database(db.clone()).build();
        let audio_client = Client::builder().database(db.clone()).build();
        let changes = rx.clone();
        let closed = tokio::select! {
            closed=replaced(&mut rx,&plan)=>closed,
            _=run(&db,&client,&audio_client,&plan,changes)=>false,
        };
        client.shutdown().await;
        audio_client.shutdown().await;
        if closed {
            break;
        }
    }
}

pub(crate) fn interaction_filters(video: &VideoRef) -> Vec<Filter> {
    build_comment_filters(video)
        .into_iter()
        .chain(build_reaction_filters(video))
        .filter(|f| {
            !f.kinds
                .as_ref()
                .is_some_and(|k| k.contains(&Kind::from_u16(5)))
        })
        .map(|mut f| {
            f.limit.get_or_insert(500);
            f
        })
        .collect()
}

async fn run(
    db: &Store,
    client: &Client,
    audio_client: &Client,
    plan: &Plan,
    changes: watch::Receiver<Plan>,
) {
    if plan.relays.is_empty() || plan.idle() {
        return std::future::pending().await;
    }
    for relay in &plan.relays {
        let _ = client.add_relay(relay).await;
    }
    for relay in &plan.audio_relays {
        let _ = audio_client.add_relay(relay).await;
    }
    client.connect().await;
    if !plan.audio_relays.is_empty() {
        audio_client.connect().await;
    }
    tokio::join!(
        follow_video(client, changes.clone()),
        background(db, client, plan, changes.clone()),
        global_video_sync(client, changes.clone()),
        global_audio_sync(audio_client, !plan.audio_relays.is_empty(), changes),
    );
}

async fn global_audio_sync(client: &Client, enabled: bool, mut changes: watch::Receiver<Plan>) {
    if !enabled {
        return std::future::pending().await;
    }
    // Live subscription for newly published audio tracks and albums (31337, 34139, 36787).
    let _ = client
        .subscribe(audio().since(Timestamp::now()).limit(100))
        .await;

    let started = Timestamp::now().as_secs();
    let mut last = None;
    loop {
        wait_due(&mut changes, |inactive, now| {
            due_in(last, started, now, period(Job::Global, inactive))
        })
        .await;
        let now = Timestamp::now().as_secs();
        last = Some(now);
        let window_start = Timestamp::from(now.saturating_sub(30 * 24 * 3600));
        let opts = SyncOptions::default()
            .direction(SyncDirection::Down)
            .initial_timeout(Duration::from_secs(3))
            .idle_timeout(Duration::from_secs(5));
        let _ = tokio::time::timeout(Duration::from_secs(20), async {
            client.sync(audio().since(window_start)).opts(opts).await
        })
        .await;
    }
}

async fn global_video_sync(client: &Client, mut changes: watch::Receiver<Plan>) {
    // Live subscription for newly published horizontal videos and shorts (21, 22, 34235, 34236).
    let _ = client
        .subscribe(videos().since(Timestamp::now()).limit(100))
        .await;

    let started = Timestamp::now().as_secs();
    let mut last = None;
    loop {
        wait_due(&mut changes, |inactive, now| {
            due_in(last, started, now, period(Job::Global, inactive))
        })
        .await;
        let now = Timestamp::now().as_secs();
        last = Some(now);
        let window_start = Timestamp::from(now.saturating_sub(7 * 24 * 3600));
        let opts = SyncOptions::default()
            .direction(SyncDirection::Down)
            .initial_timeout(Duration::from_secs(3))
            .idle_timeout(Duration::from_secs(5));
        let _ = tokio::time::timeout(Duration::from_secs(20), async {
            client.sync(videos().since(window_start)).opts(opts).await
        })
        .await;
    }
}

// Keep the upstream sockets and the repair schedule alive when switching videos.
async fn follow_video(client: &Client, mut changes: watch::Receiver<Plan>) {
    let mut current: Option<VideoRef> = None;
    let mut id = None;
    loop {
        let video = changes.borrow_and_update().video.clone();
        if video != current {
            if let Some(id) = id.take() {
                let _ = client.unsubscribe(&id).await;
            }
            if let Some(video) = &video {
                let filters = interaction_filters(video)
                    .into_iter()
                    .map(|f| f.limit(100))
                    .collect::<Vec<_>>();
                id = client.subscribe(filters).await.ok().map(|o| o.value);
            }
            current = video;
        }
        if changes.changed().await.is_err() {
            break;
        }
    }
}

async fn background(db: &Store, client: &Client, plan: &Plan, mut changes: watch::Receiver<Plan>) {
    let Some(owner) = plan
        .owner
        .as_ref()
        .and_then(|key| PublicKey::from_hex(key).ok())
    else {
        return std::future::pending().await;
    };
    let own = videos().author(owner);
    let _ = client
        .subscribe(vec![
            own.clone().limit(100),
            Filter::new()
                .author(owner)
                .kinds([0, 5, 10020, 30005].map(Kind::from_u16))
                .limit(100),
            Filter::new()
                .pubkey(owner)
                .kinds([1, 7, 1111].map(Kind::from_u16))
                .limit(150),
        ])
        .await;
    let groups = subscription_filters(&plan.authors);
    // Keep a bounded number of long-lived subscriptions, in one REQ. Rotate through the rest.
    let live = groups.len().min(LIVE_GROUPS);
    if live > 0 {
        let _ = client.subscribe(groups[..live].to_vec()).await;
    }
    let started = Timestamp::now().as_secs();
    let mut last = [None; JOBS.len()];
    let mut counters = [0usize; JOBS.len()];
    loop {
        wait_due(&mut changes, |inactive, now| {
            JOBS.iter()
                .zip(last)
                .map(|(job, last)| due_in(last, started, now, period(*job, inactive)))
                .min()
                .unwrap_or(0)
        })
        .await;
        let inactive = changes.borrow().inactive;
        for (i, job) in JOBS.iter().enumerate() {
            let now = Timestamp::now().as_secs();
            if due_in(last[i], started, now, period(*job, inactive)) > 0 {
                continue;
            }
            last[i] = Some(now);
            let n = counters[i];
            counters[i] = n.wrapping_add(1);
            let recent = Timestamp::from(now.saturating_sub(24 * 3600));
            let repair = Timestamp::from(now.saturating_sub(7 * 24 * 3600));
            match job {
                Job::RestFetch | Job::LiveFetch => {
                    let index = if matches!(job, Job::RestFetch) {
                        pick(n, LIVE_GROUPS, groups.len())
                    } else {
                        pick(n, 0, live)
                    };
                    // Without a live group the own videos are the safety net.
                    let filter = match index {
                        Some(index) => groups[index].clone(),
                        None if matches!(job, Job::LiveFetch) => own.clone(),
                        None => continue,
                    };
                    // Overlap even when the previous fetch failed. Never infer completeness from a timestamp.
                    let _ = client
                        .fetch_events(filter.since(recent).limit(200))
                        .timeout(Duration::from_secs(6))
                        .await;
                }
                Job::Negentropy => {
                    let mut range = if n.is_multiple_of(2) {
                        own.clone()
                    } else {
                        groups
                            .get((n / 2) % groups.len().max(1))
                            .cloned()
                            .unwrap_or_else(|| own.clone())
                    };
                    range.limit = None;
                    let opts = SyncOptions::default()
                        .direction(SyncDirection::Down)
                        .initial_timeout(Duration::from_secs(3))
                        .idle_timeout(Duration::from_secs(5));
                    let _ = tokio::time::timeout(Duration::from_secs(20), async {
                        client.sync(range.since(repair)).opts(opts).await
                    })
                    .await;
                }
                Job::Likes => fetch_foreign_likes(db, client, &own, n).await,
                Job::Global => {}
            }
        }
    }
}

/// Catch reactions that do not mention the creator in a p tag.
async fn fetch_foreign_likes(db: &Store, client: &Client, own: &Filter, round: usize) {
    if let Ok(items) = db.query(own.clone().limit(500)).await {
        let pages = items.len().div_ceil(25).max(1);
        let mut ids = Vec::new();
        let mut addresses = Vec::new();
        for e in items.iter().skip(round % pages * 25).take(25) {
            ids.push(e.id);
            if e.kind.is_addressable() {
                addresses.push(format!(
                    "{}:{}:{}",
                    e.kind.as_u16(),
                    e.pubkey.to_hex(),
                    e.tags.identifier().unwrap_or_default()
                ));
            }
        }
        let reactions = Filter::new().kind(Kind::from_u16(7)).limit(250);
        if !ids.is_empty() {
            let _ = client
                .fetch_events(reactions.clone().events(ids))
                .timeout(Duration::from_secs(6))
                .await;
        }
        if !addresses.is_empty() {
            let _ = client
                .fetch_events(
                    reactions.custom_tags(SingleLetterTag::from_char('a').unwrap(), addresses),
                )
                .timeout(Duration::from_secs(6))
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(n: u8) -> VideoRef {
        VideoRef::new(format!("{n:064x}"), "a".repeat(64), 21, None)
    }

    #[test]
    fn switching_video_keeps_background_schedule() {
        let mut plan = Plan {
            owner: Some("a".repeat(64)),
            ..Default::default()
        };
        for next in [Some(video(1)), Some(video(2)), None] {
            let mut changed = plan.clone();
            changed.video = next;
            assert!(!plan.restart_for(&changed));
            plan = changed;
        }
    }

    #[test]
    fn guests_connect_only_for_an_active_video() {
        let idle = Plan::default();
        let watching = Plan {
            video: Some(video(1)),
            ..Default::default()
        };
        assert!(idle.idle());
        assert!(!watching.idle());
        assert!(idle.restart_for(&watching));
        // Going idle keeps the client for the grace period.
        assert!(!watching.restart_for(&idle));
        assert!(!watching.restart_for(&Plan {
            video: Some(video(2)),
            ..Default::default()
        }));
    }

    #[test]
    fn account_relay_and_follow_changes_replace_the_plan() {
        let p = Plan {
            owner: Some("a".repeat(64)),
            ..Default::default()
        };
        assert!(p.restart_for(&Plan::default()));
        assert!(p.restart_for(&Plan {
            owner: Some("b".repeat(64)),
            ..p.clone()
        }));
        assert!(p.restart_for(&Plan {
            relays: vec!["wss://example.invalid".into()],
            ..p.clone()
        }));
        assert!(p.restart_for(&Plan {
            authors: vec!["b".repeat(64)],
            ..p.clone()
        }));
    }

    #[test]
    fn interaction_queries_are_bounded_and_scoped_to_video_and_aliases() {
        let mut v = video(1);
        v.alias_ids.push(video(2).event_id);
        let filters = interaction_filters(&v);
        assert_eq!(filters.len(), 3);
        for f in filters {
            assert!(f.limit.is_some());
            assert!(!f.kinds.unwrap().contains(&Kind::from_u16(5)));
            let values = f.generic_tags.values().next().unwrap();
            assert!(values.contains(&v.event_id));
            assert!(values.contains(&v.alias_ids[0]));
        }
    }

    #[test]
    fn invalid_follows_do_not_create_global_subscriptions() {
        assert!(subscription_filters(&[]).is_empty());
        assert!(subscription_filters(&["bad".into()]).is_empty());
        let keys: Vec<_> = (0..121).map(|i| format!("{i:064x}")).collect();
        let sizes: Vec<_> = subscription_filters(&keys)
            .into_iter()
            .map(|f| f.authors.unwrap().len())
            .collect();
        assert_eq!(sizes, vec![50, 50, 21]);
    }

    #[test]
    fn inactivity_never_restarts() {
        let p = Plan {
            owner: Some("a".repeat(64)),
            ..Default::default()
        };
        let quiet = Plan {
            inactive: true,
            ..p.clone()
        };
        assert!(!p.restart_for(&quiet));
        assert!(!quiet.restart_for(&p));
    }

    #[test]
    fn jobs_run_first_after_five_seconds() {
        assert_eq!(due_in(None, 1000, 1000, 90), 5);
        assert_eq!(due_in(None, 1000, 1003, 90), 2);
        assert_eq!(due_in(None, 1000, 1010, 90), 0);
    }

    #[test]
    fn due_time_counts_from_the_last_run() {
        assert_eq!(due_in(Some(1000), 0, 1030, 90), 60);
        assert_eq!(due_in(Some(1000), 0, 1090, 90), 0);
        assert_eq!(due_in(Some(1000), 0, 5000, 90), 0);
    }

    #[test]
    fn clock_set_back_does_not_block() {
        assert_eq!(due_in(None, 1000, 500, 90), 0);
        assert_eq!(due_in(Some(5000), 0, 1000, 3600), 0);
    }

    #[test]
    fn inactive_window_slows_down_and_catches_up_at_most_at_active_pace() {
        for job in JOBS {
            assert!(period(job, true) > period(job, false));
        }
        assert_eq!(period(Job::Global, false), 900);
        assert_eq!(period(Job::Global, true), 3600);
        // Last ran 300 s ago: not due while inactive, due as soon as active again.
        let (last, now) = (Some(1000), 1300);
        assert_eq!(due_in(last, 0, now, period(Job::RestFetch, true)), 300);
        assert_eq!(due_in(last, 0, now, period(Job::RestFetch, false)), 0);
        // Right after a run it is not due again sooner than the active period.
        assert_eq!(due_in(Some(now), 0, now, period(Job::RestFetch, false)), 90);
    }

    #[test]
    fn group_rotation_stays_in_its_range() {
        assert_eq!(pick(0, 6, 6), None);
        assert_eq!(pick(3, 0, 0), None);
        assert_eq!(pick(0, 6, 9), Some(6));
        assert_eq!(pick(4, 6, 9), Some(7));
        assert_eq!(pick(7, 0, 3), Some(1));
    }
}
