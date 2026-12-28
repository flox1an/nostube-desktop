use super::{
    audio, cached, store, subscription_filters,
    sync::{self, Plan},
    videos,
};
use crate::{
    BrowseMode, FETCH_VIDEO_LIMIT, NosTubeApp, SEARCH_RESULT_LIMIT,
    community::{
        comments::build_comment_tree, follows::parse_follow_set_events,
        subscriptions::SubscriptionsPageResult,
    },
    nostr_feed::{self, SearchOptions},
};
use gpui::{Context, Task};
use nostr_sdk::prelude::{Event, Filter, Kind, PublicKey, SingleLetterTag};
use std::{
    collections::{BTreeSet, HashSet},
    time::{Duration, Instant},
};

/// Minimum gap between two view reloads triggered by background sync. During an
/// initial sync events arrive continuously; reloading at most once per second keeps
/// the UI responsive instead of re-querying every 180 ms.
const RELOAD_MIN_INTERVAL: Duration = Duration::from_secs(1);
const RELOAD_DEBOUNCE: Duration = Duration::from_millis(180);

/// What one burst of stored events touched, so only views that can show them reload.
#[derive(Default)]
struct ChangeBatch {
    missed: bool,
    kinds: BTreeSet<u16>,
    authors: HashSet<String>,
    /// Values of single-letter tags (`e`, `a`, `E`, `A`, ...): what the events point at.
    refs: HashSet<String>,
}

impl ChangeBatch {
    fn add(&mut self, event: &Event) {
        self.kinds.insert(event.kind.as_u16());
        self.authors.insert(event.pubkey.to_hex());
        for tag in event.tags.iter() {
            if let [name, value, ..] = tag.as_slice()
                && name.len() == 1
            {
                self.refs.insert(value.clone());
            }
        }
    }

    fn has_kind(&self, list: &[u16]) -> bool {
        self.missed || list.iter().any(|k| self.kinds.contains(k))
    }

    fn feed(&self) -> bool {
        self.has_kind(&[5, 21, 22, 34235, 34236])
    }

    fn audio(&self) -> bool {
        self.has_kind(&[31337, 34139, 36787])
    }

    /// Own reactions, lists and deletions, or new videos from followed channels.
    fn account(&self, owner: Option<&str>, followed: &[String]) -> bool {
        if self.missed {
            return true;
        }
        let own =
            owner.is_some_and(|o| self.authors.contains(o)) && self.has_kind(&[5, 7, 10020, 30005]);
        let followed_video = self.has_kind(&[21, 22, 34235, 34236])
            && followed.iter().any(|pk| self.authors.contains(pk));
        own || followed_video
    }

    /// Comments or reactions referencing the open video, or any deletion: a kind 5
    /// that removes a comment points at the comment id, not at the video.
    fn comments(&self, video_keys: &[String]) -> bool {
        self.has_kind(&[5])
            || (self.has_kind(&[1, 7, 1111]) && video_keys.iter().any(|k| self.refs.contains(k)))
    }

    /// Anything published by the open author page.
    fn author(&self, author: Option<&str>) -> bool {
        self.missed
            || (self.has_kind(&[0, 5, 21, 22, 30005, 34235, 34236])
                && author.is_some_and(|a| self.authors.contains(a)))
    }
}
use tokio::sync::watch;

#[derive(Default)]
pub struct LocalState {
    plan: Option<watch::Sender<Plan>>,
    listener: Option<Task<()>>,
    feed: Option<Task<()>>,
    audio: Option<Task<()>>,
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
            let mut last_reload: Option<Instant> = None;
            loop {
                let first = changes.recv().await;
                if matches!(first, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                    break;
                }
                let throttle = last_reload
                    .map(|at| RELOAD_MIN_INTERVAL.saturating_sub(at.elapsed()))
                    .unwrap_or_default();
                cx.background_executor()
                    .timer(RELOAD_DEBOUNCE.max(throttle))
                    .await;
                let mut batch = ChangeBatch {
                    missed: first.is_err(),
                    ..ChangeBatch::default()
                };
                let mut profiles = Vec::new();
                let mut next = first.ok();
                loop {
                    if let Some(e) = next.take() {
                        batch.add(&e);
                        if e.kind == Kind::Metadata {
                            profiles.push(e);
                        }
                    }
                    match changes.try_recv() {
                        Ok(e) => next = Some(e),
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                            batch.missed = true
                        }
                        Err(_) => break,
                    }
                }
                last_reload = Some(Instant::now());
                if this
                    .update(cx, |app, cx| {
                        let mut changed = false;
                        for profile in
                            nostr_feed::latest_profiles(profiles.iter().map(|e| &**e)).into_values()
                        {
                            app.remember_profile(profile);
                            changed = true;
                        }
                        if batch.feed() {
                            app.read_local_feed(cx);
                        }
                        if batch.audio() {
                            app.read_local_audio(cx);
                        }
                        let owner = app.session_state.scope.pubkey().map(str::to_string);
                        if batch.account(owner.as_deref(), &app.community.follows.followed_pubkeys)
                        {
                            app.read_local_account(cx);
                        }
                        let video_keys: Vec<String> = app
                            .selected_video
                            .as_ref()
                            .map(|v| {
                                let vref = v.video_ref();
                                std::iter::once(v.id.clone())
                                    .chain(vref.address())
                                    .collect()
                            })
                            .unwrap_or_default();
                        if batch.comments(&video_keys) {
                            app.read_local_comments(cx);
                        }
                        if batch.author(app.active_author_pubkey.as_deref()) {
                            app.read_local_author(cx);
                        }
                        // The reads above notify when their results land.
                        if changed {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// Comments are only visible in the player and in shorts.
    pub(crate) fn video_on_stage(&self) -> bool {
        matches!(
            self.main_view_mode,
            crate::MainViewMode::Player | crate::MainViewMode::Shorts
        )
    }

    pub(crate) fn audio_on_stage(&self) -> bool {
        matches!(
            self.main_view_mode,
            crate::MainViewMode::AudioGrid
                | crate::MainViewMode::AudioArtist
                | crate::MainViewMode::AudioAlbum
                | crate::MainViewMode::AudioPlayer
        )
    }

    pub(crate) fn update_sync(&self) {
        let Some(tx) = &self.local.plan else { return };
        let relays = self
            .session_state
            .relay_plan(&self.settings.relays)
            .read_relays;
        let mut audio_relays = relays.clone();
        for extra in crate::audio::AUDIO_DISCOVERY_RELAYS {
            if !audio_relays.iter().any(|r| r.eq_ignore_ascii_case(extra)) {
                audio_relays.push((*extra).to_string());
            }
        }
        let plan = Plan {
            relays,
            audio_relays,
            owner: self.session_state.scope.pubkey().map(str::to_string),
            authors: self.community.follows.followed_pubkeys.clone(),
            video: self
                .selected_video
                .as_ref()
                .filter(|_| self.video_on_stage())
                .filter(|v| crate::is_hex_event_id(&v.id))
                .map(|v| v.video_ref()),
            audio_active: self.audio_on_stage(),
            inactive: self.window_inactive,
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

    /// Projects audio events newly synced into the local relay (`events.sqlite3`) into the
    /// SQLite audio catalog index (`audio_catalog.sqlite`) and refreshes the live view.
    pub(crate) fn read_local_audio(&mut self, cx: &mut Context<Self>) {
        if self.local.plan.is_none() {
            return;
        }
        let servers = self.settings.active_blossom_servers();
        let task = self.runtime.spawn(async move {
            let events = cached(audio().limit(1500)).await;
            if events.is_empty() {
                return None;
            }
            let mut tracks = Vec::new();
            let mut albums = Vec::new();
            for ev in &events {
                match ev.kind.as_u16() {
                    crate::audio::KIND_MUSIC_TRACK | crate::audio::KIND_AUDIO_TRACK => {
                        if let Some(track) = crate::audio::parse_audio_event(ev, &servers)
                            && !track.is_preview()
                        {
                            tracks.push(track);
                        }
                    }
                    crate::audio::KIND_MUSIC_COLLECTION => {
                        if let Some(album) = crate::audio::parse_album_event(ev) {
                            albums.push(album);
                        }
                    }
                    _ => {}
                }
            }
            if tracks.is_empty() && albums.is_empty() {
                return None;
            }
            tokio::task::spawn_blocking(move || {
                let mut db = crate::audio::catalog_db::AudioCatalogDb::open_default().ok()?;
                let _ = db.upsert_tracks(&tracks);
                let _ = db.upsert_albums(&albums);
                db.snapshot().ok()
            })
            .await
            .ok()
            .flatten()
        });
        self.local.audio = Some(cx.spawn(async move |this, cx| {
            let Ok(Some(snapshot)) = task.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                app.audio.catalog = snapshot;
                app.audio.db_loaded = true;
                app.refresh_audio_search(cx);
                cx.notify();
            });
        }));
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
                page.videos.retain(|v| !app.is_hidden_video(v));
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
                    app.community.subscriptions.items = Default::default();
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
        let hide_nsfw = self.settings.nsfw_filter.hides();
        let task = self
            .runtime
            .spawn(async move { nostr_feed::cached_catalog(&fetch, hide_nsfw).await });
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
                app.remember_profile(std::sync::Arc::new(catalog.profile.clone()));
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

#[cfg(test)]
mod change_batch_tests {
    use super::ChangeBatch;

    fn batch(kinds: &[u16], authors: &[&str], refs: &[&str]) -> ChangeBatch {
        ChangeBatch {
            missed: false,
            kinds: kinds.iter().copied().collect(),
            authors: authors.iter().map(|s| s.to_string()).collect(),
            refs: refs.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn unrelated_reactions_do_not_reload_comments_or_account() {
        let b = batch(&[7], &["stranger"], &["other-video"]);
        assert!(!b.comments(&["open-video".into()]));
        assert!(!b.account(Some("me"), &["friend".into()]));
        assert!(!b.feed());
        assert!(!b.author(Some("creator")));
    }

    #[test]
    fn relevant_events_trigger_matching_views() {
        assert!(batch(&[1111], &["x"], &["open-video"]).comments(&["open-video".into()]));
        assert!(batch(&[7], &["me"], &[]).account(Some("me"), &[]));
        assert!(batch(&[34235], &["friend"], &[]).account(None, &["friend".into()]));
        assert!(batch(&[21], &["creator"], &[]).author(Some("creator")));
        assert!(batch(&[21], &["x"], &[]).feed());
    }

    #[test]
    fn comment_deletions_reload_comments_without_referencing_the_video() {
        let deletion = batch(&[5], &["commenter"], &["comment-id"]);
        assert!(deletion.comments(&["open-video".into()]));
    }

    #[test]
    fn lagged_receiver_reloads_everything() {
        let b = ChangeBatch {
            missed: true,
            ..ChangeBatch::default()
        };
        assert!(b.feed() && b.account(None, &[]) && b.comments(&[]) && b.author(None));
    }
}
