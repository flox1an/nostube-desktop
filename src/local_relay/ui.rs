use super::{
    cached, store, subscription_filters,
    sync::{self, Plan},
    videos,
};
use crate::{
    BrowseMode, FETCH_VIDEO_LIMIT, MainViewMode, NosTubeApp, SEARCH_RESULT_LIMIT,
    community::{
        comments::build_comment_tree, follows::parse_follow_set_events,
        subscriptions::SubscriptionsPageResult,
    },
    nostr_feed::{self, SearchOptions},
};
use gpui::{Context, Task};
use nostr_sdk::prelude::{Event, Filter, Kind, PublicKey, SingleLetterTag};
use std::{collections::BTreeSet, time::Duration};
use tokio::sync::watch;

#[derive(Default)]
pub struct LocalState {
    plan: Option<watch::Sender<Plan>>,
    listener: Option<Task<()>>,
    feed: Option<Task<()>>,
    account: Option<Task<()>>,
    comments: Option<Task<()>>,
    author: Option<Task<()>>,
    pub showing_cache: bool,
}

impl NosTubeApp {
    pub(crate) fn start_local(&mut self, cx: &mut Context<Self>) {
        let Some(db) = store() else { return };
        let (tx, rx) = watch::channel(Plan::default());
        self.local.plan = Some(tx);
        let mut changes = db.changes.subscribe();
        self.runtime.spawn(sync::worker(db, rx));
        self.local.listener = Some(cx.spawn(async move |this, cx| {
            loop {
                let first = changes.recv().await;
                if matches!(first, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
                let mut kinds = BTreeSet::new();
                let mut profiles = Vec::new();
                let mut missed = first.is_err();
                let mut next = first.ok();
                loop {
                    if let Some(e) = next.take() {
                        kinds.insert(e.kind.as_u16());
                        if e.kind == Kind::Metadata {
                            profiles.push(e);
                        }
                    }
                    match changes.try_recv() {
                        Ok(e) => next = Some(e),
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                            missed = true
                        }
                        Err(_) => break,
                    }
                }
                if this
                    .update(cx, |app, cx| {
                        let has = |list: &[u16]| missed || list.iter().any(|k| kinds.contains(k));
                        for profile in
                            nostr_feed::latest_profiles(profiles.iter().map(|e| &**e)).into_values()
                        {
                            app.remember_profile(profile);
                        }
                        if has(&[5, 21, 22, 34235, 34236]) {
                            app.read_local_feed(cx);
                        }
                        if has(&[5, 7, 21, 22, 10020, 30005, 34235, 34236]) {
                            app.read_local_account(cx);
                        }
                        if has(&[1, 5, 7, 1111]) {
                            app.read_local_comments(cx);
                        }
                        if has(&[0, 5, 21, 22, 30005, 34235, 34236]) {
                            app.read_local_author(cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub(crate) fn update_sync(&self) {
        let Some(tx) = &self.local.plan else { return };
        let plan = Plan {
            relays: self
                .session_state
                .relay_plan(&self.settings.relays)
                .read_relays,
            owner: self.session_state.scope.pubkey().map(str::to_string),
            authors: self.community.follows.followed_pubkeys.clone(),
            video: self
                .selected_video
                .as_ref()
                .filter(|v| crate::is_hex_event_id(&v.id))
                .map(|v| v.video_ref()),
        };
        tx.send_if_modified(|old| {
            if *old == plan {
                false
            } else {
                *old = plan;
                true
            }
        });
    }

    pub(crate) fn read_local_feed(&mut self, cx: &mut Context<Self>) {
        if self.local.plan.is_none() {
            return;
        }
        let generation = self.list_generation;
        let feed = matches!(self.browse_mode, BrowseMode::Feed);
        if !feed && (!self.feed_loading || self.search_options != SearchOptions::default()) {
            return;
        }
        let filter = match &self.browse_mode {
            BrowseMode::Feed => Filter::new().kinds([21, 34235].map(Kind::from_u16)),
            BrowseMode::Search(q) => videos().search(q.clone()),
            BrowseMode::Tag(t) => {
                videos().custom_tag(SingleLetterTag::from_char('t').unwrap(), t.clone())
            }
        };
        let hide = self.settings.nsfw_filter.hides();
        let group = feed && self.settings.daily_grouping;
        let servers = self.settings.active_blossom_servers();
        let limit = if feed {
            self.videos.len().max(FETCH_VIDEO_LIMIT)
        } else {
            SEARCH_RESULT_LIMIT
        };
        let task = self.runtime.spawn(async move {
            use nostr_database::NostrDatabase;
            let events = store()?
                .query(filter.limit((limit * 8).clamp(200, 4000)))
                .await
                .ok()?;
            let events = events.into_iter().collect::<Vec<_>>();
            Some(nostr_feed::video_page(
                &events, limit, None, &servers, hide, group,
            ))
        });
        self.local.feed = Some(cx.spawn(async move |this, cx| {
            let Ok(Some(mut page)) = task.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if generation != app.list_generation
                    || (!feed && !app.feed_loading)
                    || (!feed && page.videos.is_empty())
                {
                    return;
                }
                use crate::moderation::policy::{
                    ModerationDecision, ModerationSurface, VideoModerationInput,
                };
                let surface = if feed {
                    ModerationSurface::Feed
                } else {
                    ModerationSurface::Search
                };
                page.videos.retain(|v| {
                    let input = VideoModerationInput {
                        event_id: &v.id,
                        pubkey: &v.pubkey,
                        tags: &v.tags,
                        content_warning: v.content_warning.as_deref(),
                        alias_ids: &v.alias_ids,
                    };
                    matches!(
                        app.community
                            .moderation_policy
                            .evaluate_video(&input, surface),
                        ModerationDecision::Allow | ModerationDecision::Warn { .. }
                    )
                });
                app.enqueue_video_thumbnails(&page.videos);
                app.videos = page.videos;
                app.local.showing_cache = app.feed_loading || app.feed_error.is_some();
                if feed {
                    app.feed_cursor_until = page.oldest_created_at.map(|ts| ts.saturating_sub(1));
                    app.feed_exhausted = page.exhausted;
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn read_local_account(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.session_state.scope.pubkey().map(str::to_string) else {
            return;
        };
        if self.local.plan.is_none() {
            return;
        }
        let Ok(pk) = PublicKey::from_hex(&owner) else {
            return;
        };
        let ticket = self.session_state.current_ticket();
        let servers = self.settings.active_blossom_servers();
        let task = self.runtime.spawn(async move {
            let fetch = |kind| {
                cached(
                    Filter::new()
                        .kind(Kind::from_u16(kind))
                        .author(pk)
                        .limit(100),
                )
            };
            let follows = parse_follow_set_events(&owner, &fetch(10020).await);
            let mut items = Vec::new();
            for filter in subscription_filters(&follows.followed_pubkeys) {
                items.extend(
                    cached(filter)
                        .await
                        .into_iter()
                        .filter_map(|e| nostr_feed::parse_video_event_public(&e, false, &servers)),
                );
            }
            (
                follows,
                items,
                fetch(30005).await,
                fetch(7).await,
                fetch(5).await,
            )
        });
        self.local.account = Some(cx.spawn(async move |this, cx| {
            let Ok((follows, items, playlists, reactions, deletions)) = task.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if !app.session_state.is_current(&ticket) {
                    return;
                }
                if follows.raw_event.is_some() || app.community.follows.raw_event.is_some() {
                    app.community.follows = follows;
                    app.community.subscriptions.items.clear();
                    app.community.subscriptions.merge_page(
                        SubscriptionsPageResult {
                            relay_url: "local".into(),
                            items,
                            next_until: None,
                            exhausted: true,
                            error: None,
                        },
                        &app.community.moderation_policy,
                    );
                    let visible = app.community.subscriptions.items.clone();
                    app.community.index_videos(&visible);
                    if matches!(app.main_view_mode, MainViewMode::Subscriptions) {
                        app.enqueue_video_thumbnails(&visible);
                    }
                }
                app.community.own_playlists = playlists;
                app.community.own_reactions = reactions;
                app.community.own_deletions = deletions;
                app.update_sync();
                cx.notify();
            });
        }));
    }

    pub(crate) fn read_local_author(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.active_author_pubkey.clone() else {
            return;
        };
        if self.local.plan.is_none() {
            return;
        }
        let fetch = key.clone();
        let task = self
            .runtime
            .spawn(async move { nostr_feed::cached_catalog(&fetch).await });
        self.local.author = Some(cx.spawn(async move |this, cx| {
            let Ok(Some(mut catalog)) = task.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if app.active_author_pubkey.as_ref() != Some(&key) {
                    return;
                }
                if let Some(old) = &app.author_catalog {
                    catalog.relays_used = old.relays_used.clone();
                }
                app.enqueue_author_media(&catalog);
                app.author_catalog = Some(catalog);
                app.author_loading = false;
                app.author_error = None;
                cx.notify();
            });
        }));
    }

    pub(crate) fn read_local_comments(&mut self, cx: &mut Context<Self>) {
        let Some(video) = self
            .selected_video
            .as_ref()
            .filter(|v| crate::is_hex_event_id(&v.id))
            .map(|v| v.video_ref())
        else {
            return;
        };
        if self.local.plan.is_none() {
            return;
        }
        let ticket = self.session_state.current_ticket();
        let generation = self.community.comments.generation;
        let filters = sync::interaction_filters(&video);
        let task = self.runtime.spawn(async move {
            let mut events = BTreeSet::new();
            for filter in filters {
                events.extend(cached(filter).await);
            }
            events
                .into_iter()
                .partition::<Vec<Event>, _>(|e| e.kind.as_u16() != 7)
        });
        self.local.comments = Some(cx.spawn(async move |this, cx| {
            let Ok((comments, reactions)) = task.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if !app.session_state.is_current(&ticket)
                    || generation != app.community.comments.generation
                {
                    return;
                }
                let c = &mut app.community;
                let tree = build_comment_tree(
                    &video,
                    &comments,
                    &c.mutes,
                    &c.moderation_policy.self_reported_illegal_pubkeys,
                );
                c.comment_events = comments;
                c.comments
                    .apply_if_current(&video.canonical_key(), generation, tree);
                if let Some(target_id) = c.pending_comment_scroll.clone()
                    && c.comments
                        .tree
                        .iter()
                        .any(|n| node_contains_id(n, &target_id))
                {
                    c.pending_comment_scroll = None;
                }
                c.reactions.replace_events(&video, reactions);
                cx.notify();
            });
        }));
    }
}

fn node_contains_id(node: &crate::community::comments::CommentNode, id: &str) -> bool {
    node.id == id || node.replies.iter().any(|r| node_contains_id(r, id))
}
