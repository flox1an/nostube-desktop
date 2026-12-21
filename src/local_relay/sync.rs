//! All upstream activity is read-only. A changed plan cancels its predecessor.
use super::{Store, subscription_filters, videos};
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
    pub owner: Option<String>,
    pub authors: Vec<String>,
    pub video: Option<VideoRef>,
}

impl Plan {
    fn idle(&self) -> bool {
        self.owner.is_none() && self.video.is_none()
    }
    fn restart_for(&self, next: &Self) -> bool {
        self.owner != next.owner
            || self.relays != next.relays
            || self.authors != next.authors
            || self.idle() != next.idle()
    }
}

pub(super) async fn worker(db: Arc<Store>, mut rx: watch::Receiver<Plan>) {
    loop {
        let plan = rx.borrow_and_update().clone();
        let client = Client::builder().database(db.clone()).build();
        let changes = rx.clone();
        let closed = tokio::select! {
            changed=rx.wait_for(|next| plan.restart_for(next))=>changed.is_err(),
            _=run(&db,&client,&plan,changes)=>false,
        };
        client.shutdown().await;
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

async fn run(db: &Store, client: &Client, plan: &Plan, changes: watch::Receiver<Plan>) {
    if plan.relays.is_empty() || plan.idle() {
        return std::future::pending().await;
    }
    for relay in &plan.relays {
        let _ = client.add_relay(relay).await;
    }
    client.connect().await;
    tokio::join!(
        follow_video(client, changes),
        background(db, client, plan),
        global_video_sync(client),
    );
}

async fn global_video_sync(client: &Client) {
    // Live subscription for newly published horizontal videos and shorts (21, 22, 34235, 34236).
    let _ = client
        .subscribe(videos().since(Timestamp::now()).limit(100))
        .await;

    let mut first = true;
    loop {
        tokio::time::sleep(Duration::from_secs(if first { 5 } else { 900 })).await;
        first = false;
        let now = Timestamp::now().as_secs();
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
    loop {
        let video = changes.borrow_and_update().video.clone();
        let mut ids = Vec::new();
        if let Some(video) = video {
            for filter in interaction_filters(&video) {
                if let Ok(output) = client.subscribe(filter.limit(100)).await {
                    ids.push(output.value);
                }
            }
        }
        if changes.changed().await.is_err() {
            break;
        }
        for id in ids {
            let _ = client.unsubscribe(&id).await;
        }
    }
}

async fn background(db: &Store, client: &Client, plan: &Plan) {
    let Some(owner) = plan
        .owner
        .as_ref()
        .and_then(|key| PublicKey::from_hex(key).ok())
    else {
        return std::future::pending().await;
    };
    let own = videos().author(owner);
    for f in [
        own.clone().limit(100),
        Filter::new()
            .author(owner)
            .kinds([0, 5, 10020, 30005].map(Kind::from_u16))
            .limit(100),
        Filter::new()
            .pubkey(owner)
            .kinds([1, 7, 1111].map(Kind::from_u16))
            .limit(150),
    ] {
        let _ = client.subscribe(f).await;
    }
    let groups = subscription_filters(&plan.authors);
    // Keep a bounded number of long-lived subscriptions. Rotate through the rest.
    for f in groups.iter().take(6) {
        let _ = client.subscribe(f.clone()).await;
    }
    let mut tick = 0usize;
    loop {
        tokio::time::sleep(Duration::from_secs(if tick == 0 { 5 } else { 90 })).await;
        let now = Timestamp::now().as_secs();
        let recent = Timestamp::from(now.saturating_sub(24 * 3600));
        let repair = Timestamp::from(now.saturating_sub(7 * 24 * 3600));
        let filter = groups
            .get(tick % groups.len().max(1))
            .cloned()
            .unwrap_or_else(|| own.clone());
        // Overlap even when the previous fetch failed. Never infer completeness from a timestamp.
        let _ = client
            .fetch_events(filter.clone().since(recent).limit(200))
            .timeout(Duration::from_secs(6))
            .await;
        if tick.is_multiple_of(4) {
            let mut range = if tick.is_multiple_of(8) {
                own.clone()
            } else {
                groups
                    .get((tick / 8) % groups.len().max(1))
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
        // Catch reactions that do not mention the creator in a p tag.
        if let Ok(items) = db.query(own.clone().limit(500)).await {
            let pages = items.len().div_ceil(25).max(1);
            let mut ids = Vec::new();
            let mut addresses = Vec::new();
            for e in items.iter().skip(tick % pages * 25).take(25) {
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
        tick = tick.wrapping_add(1);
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
        assert!(watching.restart_for(&idle));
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
}
