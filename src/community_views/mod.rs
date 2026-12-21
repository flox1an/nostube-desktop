//! GPUI views and interactive actions for Nostube Native – Community v1.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, FontWeight, ObjectFit, SharedString, div, img, prelude::*, px, rgb, rgba,
};
use tokio::sync::oneshot;

use crate::community::comments::{
    CommentDraftKey, CommentNode, build_comment_event, build_comment_tree,
};
use crate::community::delivery::{OperationPhase, RelayDeliveryState};
use crate::community::follows::{
    ContactImportPreview, FollowChange, FollowsStatus, apply_confirmed_follow_event,
    build_follow_set_update, is_following, parse_follow_set_events, parse_kind3_contacts,
};
use crate::community::library::build_library_snapshot;
use crate::community::reactions::{ReactionPolarity, build_reaction_event};
use crate::community::subscriptions::SubscriptionsPageResult;
use crate::community_ui::{
    ActiveCommunityInput, fetch_account_community_lists, fetch_available_presets,
    fetch_comments_and_reactions, fetch_kind3_events, fetch_live_chat, fetch_live_streams,
    fetch_subscriptions_videos_simple, now_unix_secs, publish_event_per_relay,
};
use crate::i18n::{tf, tr};
use crate::live::chat::build_live_chat_message;
use crate::live::model::{LiveStream, LiveStreamStatus};
use crate::moderation::mutes::MuteSyncState;
use crate::moderation::policy::{ModerationDecision, ModerationSurface, VideoModerationInput};
use crate::moderation::reports::{ReportReason, ReportTarget, build_report_event};
use crate::moderation::trust::DisableAttempt;
use crate::nip46::{Nip46Session, SignOutcome, SignRequest, sign_event_with_session};
use crate::nostr_feed::VideoItem;
use crate::{
    ACCENT_VIOLET, ACCENT_VIOLET_HOVER, ACCENT_VIOLET_TEXT, ActiveQueue, BG_BUTTON,
    BG_BUTTON_HOVER, BG_CARD, BG_CARD_HOVER, BG_CHROME, BG_ELEVATED, BG_SIDEBAR, BORDER_SUBTLE,
    BORDER_VIOLET, BrowseMode, LiveStatusFilter, LoginReason, MainViewMode, NosTubeApp,
    PlaybackState, RightSidebarTab, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
    is_real_author_pubkey, truncate_chars,
};

/// Minimum logical viewport width at which the BrowseGrid feed search box moves
/// inline into the persistent community navigation bar.
pub(crate) const COMPACT_NAV_SEARCH_MIN_WIDTH: f32 = 1100.0;

/// Which single slot renders the BrowseGrid `"grid-search"` input.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrowseSearchPlacement {
    /// Inline inside the persistent community navigation bar (right side).
    InlineNav,
    /// Separate header row at the top of `render_browse_grid`.
    SeparateHeader,
}

/// Whether the BrowseGrid feed search box should be placed inline inside the
/// persistent community navigation bar instead of in a separate header row.
pub(crate) fn use_inline_nav_search(is_browse_feed: bool, viewport_width: f32) -> bool {
    is_browse_feed && viewport_width >= COMPACT_NAV_SEARCH_MIN_WIDTH
}

/// Selects the unique slot for `"grid-search"` inside `MainViewMode::BrowseGrid`.
#[cfg(test)]
pub(crate) fn browse_search_placement(
    is_browse_feed: bool,
    viewport_width: f32,
) -> BrowseSearchPlacement {
    if use_inline_nav_search(is_browse_feed, viewport_width) {
        BrowseSearchPlacement::InlineNav
    } else {
        BrowseSearchPlacement::SeparateHeader
    }
}

/// Whether `render_browse_grid` should render its separate header row.
/// Returns `false` for the normal wide BrowseGrid feed so only the native title bar
/// and community navigation bar occupy the top chrome (exactly two header rows).
pub(crate) fn should_show_browse_header(is_browse_feed: bool, viewport_width: f32) -> bool {
    !use_inline_nav_search(is_browse_feed, viewport_width)
}

/// Returns `(in_nav_bar, in_browse_header)` visibility for the `"grid-search"` field.
#[cfg(test)]
pub(crate) fn visible_grid_search_slots(
    main_is_browse_grid: bool,
    is_feed_mode: bool,
    viewport_width: f32,
) -> (bool, bool) {
    if !main_is_browse_grid {
        return (false, false);
    }
    match browse_search_placement(is_feed_mode, viewport_width) {
        BrowseSearchPlacement::InlineNav => (true, false),
        BrowseSearchPlacement::SeparateHeader => (false, true),
    }
}

mod actions;
mod comments;
mod live;
mod overlays;
mod pages;
mod subscriptions;

impl NosTubeApp {
    pub(crate) fn on_community_account_activated(&mut self, pubkey: &str, cx: &mut Context<Self>) {
        let ticket = self.session_state.current_ticket();
        self.community.activate_account(pubkey, ticket.generation);
        self.private_mutes_decrypted_for = None;
        self.update_sync();
        self.read_local_account(cx);
        self.read_local_comments(cx);
        let relays = self
            .session_state
            .relay_plan(&self.settings.relays)
            .read_relays;
        let pk = pubkey.to_string();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = fetch_account_community_lists(pk, relays).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !this.session_state.is_current(&ticket) {
                    return;
                }
                let Some(owner) = this.session_state.scope.pubkey().map(str::to_string) else {
                    return;
                };
                match res {
                    Ok((
                        follows_ev,
                        mutes_ev,
                        reports_ev,
                        playlists_ev,
                        reactions_ev,
                        deletions_ev,
                    )) => {
                        if !follows_ev.is_empty() || this.community.follows.raw_event.is_none() {
                            this.community.follows = parse_follow_set_events(&owner, &follows_ev);
                        }
                        this.community.mutes.apply_account_events(&owner, &mutes_ev);
                        this.decrypt_private_mutes(cx);
                        this.community.reports.ingest_events(&reports_ev);
                        this.community
                            .moderation_policy
                            .self_reported_illegal_pubkeys =
                            this.community.reports.self_reported_illegal_pubkeys();
                        this.community.own_playlists = playlists_ev;
                        this.community.own_reactions = reactions_ev;
                        this.community.own_deletions = deletions_ev;
                        this.update_sync();
                        this.read_local_account(cx);
                        this.read_local_comments(cx);
                        if matches!(this.main_view_mode, MainViewMode::Subscriptions) {
                            this.load_subscriptions_feed(cx);
                        }
                    }
                    Err(_) if this.community.follows.raw_event.is_some() => {}
                    Err(err) => {
                        this.community.follows =
                            crate::community::follows::FollowsSnapshot::error(owner, err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn on_community_logout(&mut self) {
        let generation = self.session_state.generation;
        self.community.logout(generation);
        self.private_mutes_decrypted_for = None;
    }

    pub(crate) fn load_moderation_presets(&mut self, cx: &mut Context<Self>) {
        if self.community.presets_loading {
            return;
        }
        self.community.presets_loading = true;
        self.community.presets_error = None;

        let mut relays: Vec<String> = self.settings.active_relays();
        for url in crate::moderation::preset::PRESET_DISCOVERY_RELAYS {
            if !relays.iter().any(|r| r.trim_end_matches('/') == *url) {
                relays.push((*url).to_string());
            }
        }
        let user_pubkey = self.session_state.scope.pubkey().map(ToOwned::to_owned);

        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = fetch_available_presets(relays, user_pubkey).await;
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.community.presets_loading = false;
                match res {
                    Ok(presets) => {
                        this.community.available_presets = presets;
                        this.community.presets_error = None;
                        this.apply_active_preset_from_available(cx);
                    }
                    Err(err) => {
                        this.community.presets_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn apply_active_preset_from_available(&mut self, cx: &mut Context<Self>) {
        let target = crate::moderation::preset::effective_preset_pubkey(
            self.settings.preset_pubkey.as_deref(),
        );
        let chosen = self
            .community
            .available_presets
            .iter()
            .find(|p| p.pubkey == target)
            .or_else(|| {
                self.community
                    .available_presets
                    .iter()
                    .find(|p| p.pubkey == crate::moderation::preset::DEFAULT_PRESET_PUBKEY)
            })
            .cloned();

        self.community.moderation_policy.nsfw_filter = self.settings.nsfw_filter;
        match chosen {
            Some(preset) => {
                self.community.moderation_policy.preset = Some(preset);
                self.community.moderation_policy.preset_status =
                    crate::moderation::preset::PresetStatus::Loaded;
            }
            None => {
                self.community.moderation_policy.preset_status =
                    crate::moderation::preset::PresetStatus::Unavailable {
                        reason: "No moderation preset loaded".to_string(),
                    };
            }
        }
        let mut policy = self.community.moderation_policy.clone();
        policy.nsfw_filter = self.settings.nsfw_filter;
        self.videos.retain(|video| {
            let input = VideoModerationInput {
                event_id: &video.id,
                pubkey: &video.pubkey,
                tags: &video.tags,
                content_warning: video.content_warning.as_deref(),
                alias_ids: &video.alias_ids,
            };
            !matches!(
                policy.evaluate_video(&input, ModerationSurface::Feed),
                ModerationDecision::Block { .. } | ModerationDecision::Hide { .. }
            )
        });
        cx.notify();
    }

    pub(crate) fn select_moderation_preset(
        &mut self,
        pubkey: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.apply_settings_change(true, cx, |s, _, _| {
            s.preset_pubkey = pubkey;
        });
        self.apply_active_preset_from_available(cx);
        let has_active = self.community.moderation_policy.preset.is_some();
        if !has_active {
            self.load_moderation_presets(cx);
        }
        cx.notify();
    }

    /// Decrypts the private part of the user's mute list through the remote signer, once
    /// per list version, so privately muted authors are hidden too.
    pub(crate) fn decrypt_private_mutes(&mut self, cx: &mut Context<Self>) {
        let Some(ciphertext) = self.community.mutes.encrypted_private_part() else {
            return;
        };
        // One signer request per ciphertext and session (a refusal is not retried).
        if self.private_mutes_decrypted_for.as_deref() == Some(ciphertext.as_str()) {
            return;
        }
        let Some(session) = self.account_session.clone() else {
            return;
        };
        self.private_mutes_decrypted_for = Some(ciphertext.clone());
        let source = ciphertext.clone();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let result =
                crate::nip46::decrypt_own_content(&session, &ciphertext, Duration::from_secs(30))
                    .await;
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match result {
                Ok(plaintext) => {
                    if this.community.mutes.apply_private_part(&source, &plaintext) > 0 {
                        cx.notify();
                    }
                }
                Err(err) => {
                    eprintln!("[mutes] could not decrypt private mute list: {err:#}");
                }
            });
        })
        .detach();
    }

    /// Whether a video list should hide `video` because its author is on the user's
    /// mute list (public and decrypted private entries). Applied when lists render, so
    /// muting someone hides their videos at once. Author pages are exempt: opening a
    /// profile is deliberate (see `MuteListState::is_hidden_in_surface`).
    pub(crate) fn is_muted_video(&self, video: &VideoItem) -> bool {
        self.community
            .mutes
            .is_hidden_in_surface(&video.pubkey, ModerationSurface::Feed)
    }

    pub(crate) fn is_video_allowed_by_moderation(&self, video: &VideoItem) -> bool {
        if self.is_muted_video(video) {
            return false;
        }
        let mut policy = self.community.moderation_policy.clone();
        policy.nsfw_filter = self.settings.nsfw_filter;
        let input = VideoModerationInput {
            event_id: &video.id,
            pubkey: &video.pubkey,
            tags: &video.tags,
            content_warning: video.content_warning.as_deref(),
            alias_ids: &video.alias_ids,
        };
        !matches!(
            policy.evaluate_video(&input, ModerationSurface::Feed),
            ModerationDecision::Block { .. } | ModerationDecision::Hide { .. }
        )
    }

    /// Returns the NSFW warning reason for `video` from `content_warning`, the active
    /// moderation preset (`nsfw_pubkeys`, `nsfw_event_ids`, `nsfw_tags`), or default NSFW tags.
    pub(crate) fn video_nsfw_warning(&self, video: &VideoItem) -> Option<String> {
        let mut policy = self.community.moderation_policy.clone();
        policy.nsfw_filter = self.settings.nsfw_filter;
        let input = VideoModerationInput {
            event_id: &video.id,
            pubkey: &video.pubkey,
            tags: &video.tags,
            content_warning: video.content_warning.as_deref(),
            alias_ids: &video.alias_ids,
        };
        match policy.evaluate_video(&input, ModerationSurface::Feed) {
            ModerationDecision::Warn { reason } | ModerationDecision::Hide { reason } => {
                Some(reason)
            }
            _ => None,
        }
    }

    /// Whether `pubkey` is marked as NSFW by the active moderation preset.
    pub(crate) fn is_author_nsfw(&self, pubkey: &str) -> bool {
        let mut policy = self.community.moderation_policy.clone();
        policy.nsfw_filter = self.settings.nsfw_filter;
        matches!(
            policy.evaluate_author(pubkey),
            ModerationDecision::Warn { .. } | ModerationDecision::Hide { .. }
        )
    }

    pub(crate) fn handle_trust_toggle_click(&mut self, cx: &mut Context<Self>) {
        if self.community.trust_config.enabled {
            match self.community.trust_config.request_disable() {
                DisableAttempt::NeedsWarning => {
                    self.community.trust_warning_open = true;
                }
                DisableAttempt::ImmediateDisable => {
                    self.community.save_persisted();
                }
            }
        } else {
            self.community.trust_config.enable();
            self.community.save_persisted();
        }
        cx.notify();
    }

    pub(crate) fn toggle_mute_author(&mut self, pubkey: String, cx: &mut Context<Self>) {
        if self.community.mutes.is_muted(&pubkey) {
            self.community.mutes.unmute_local(&pubkey);
        } else {
            self.community.mutes.mute_local(&pubkey);
        }
        self.community.save_persisted();
        cx.notify();
    }

    /// Persistent Community navigation bar placed directly below the top bar.
    ///
    /// Note: callers that have access to `window` should prefer
    /// [`Self::render_community_nav_bar_with_width`] so wide BrowseGrid feeds
    /// place `"grid-search"` inline in this bar.
    #[allow(dead_code)]
    pub(crate) fn render_community_nav_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        self.render_community_nav_bar_with_width(0.0, cx)
    }

    /// Persistent Community navigation bar placed directly below the top bar.
    /// At `viewport_width >= COMPACT_NAV_SEARCH_MIN_WIDTH` on the BrowseGrid feed,
    /// renders the `"grid-search"` box inline on the right side so the top chrome
    /// stays at exactly two rows including the native title bar.
    pub(crate) fn render_community_nav_bar_with_width(
        &self,
        viewport_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let unread = self.community.notifications.unread_count();
        let has_playback = self.selected_video.is_some() || self.is_live_mode();
        let shrink_hint = tr(lang, "nav.shrink_hint").to_string();
        let is_browse_feed = matches!(self.main_view_mode, MainViewMode::BrowseGrid)
            && matches!(self.browse_mode, BrowseMode::Feed);
        let inline_search = use_inline_nav_search(is_browse_feed, viewport_width);
        let show_cached_badge =
            inline_search && self.local.showing_cache && !self.videos.is_empty();
        let notif_label = if unread > 0 {
            let count = unread.to_string();
            tf(lang, "nav.notifications_count", &[&count])
        } else {
            tr(lang, "nav.notifications").to_string()
        };

        let make_tab = |id: &'static str, label: String, active: bool| {
            div()
                .id(id)
                .flex_shrink_0()
                .whitespace_nowrap()
                .px_2p5()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .text_xs()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .bg(if active {
                    rgba(0x8b5cf62e)
                } else {
                    rgba(0x00000000)
                })
                .border_1()
                .border_color(if active {
                    rgb(BORDER_VIOLET)
                } else {
                    rgba(0x00000000)
                })
                .text_color(if active {
                    rgb(ACCENT_VIOLET_TEXT)
                } else {
                    rgb(TEXT_SECONDARY)
                })
                .hover(|s| s.bg(rgba(0xffffff12)))
                .child(label)
        };

        let signed_in = self.session_state.scope.pubkey().is_some();

        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_shrink_0()
            .w_full()
            .h(px(36.0))
            .px_3()
            .bg(rgb(BG_CHROME))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_shrink_0()
                    .gap_1()
                    .child(
                        make_tab(
                            "nav-tab-feed",
                            tr(lang, "nav.feed").to_string(),
                            matches!(self.main_view_mode, MainViewMode::BrowseGrid),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !matches!(this.main_view_mode, MainViewMode::BrowseGrid) {
                                this.enter_gallery(MainViewMode::BrowseGrid, cx);
                            } else if !matches!(this.browse_mode, BrowseMode::Feed) {
                                this.show_feed(cx);
                            }
                        })),
                    )
                    .when(signed_in, |el| {
                        el.child(
                            make_tab(
                                "nav-tab-subs",
                                tr(lang, "nav.subscriptions").to_string(),
                                matches!(self.main_view_mode, MainViewMode::Subscriptions),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !matches!(this.main_view_mode, MainViewMode::Subscriptions) {
                                    this.push_nav_snapshot();
                                    this.open_subscriptions_view(cx);
                                }
                            })),
                        )
                    })
                    .child(
                        make_tab(
                            "nav-tab-live",
                            tr(lang, "nav.live").to_string(),
                            matches!(self.main_view_mode, MainViewMode::Live),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !matches!(this.main_view_mode, MainViewMode::Live) {
                                this.push_nav_snapshot();
                                this.open_live_view(cx);
                            }
                        })),
                    )
                    .child(
                        make_tab(
                            "nav-tab-shorts",
                            tr(lang, "nav.shorts").to_string(),
                            matches!(self.main_view_mode, MainViewMode::ShortsGrid),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !matches!(this.main_view_mode, MainViewMode::ShortsGrid) {
                                this.push_nav_snapshot();
                                this.open_shorts_view(cx);
                            }
                        })),
                    )
                    .child(
                        make_tab(
                            "nav-tab-library",
                            tr(lang, "nav.library").to_string(),
                            matches!(self.main_view_mode, MainViewMode::Library),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !matches!(this.main_view_mode, MainViewMode::Library) {
                                this.push_nav_snapshot();
                                this.open_library_view(cx);
                            }
                        })),
                    )
                    .child(
                        make_tab(
                            "nav-tab-history",
                            tr(lang, "history.title").to_string(),
                            matches!(self.main_view_mode, MainViewMode::History),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !matches!(this.main_view_mode, MainViewMode::History) {
                                this.push_nav_snapshot();
                                this.open_history_view(cx);
                            }
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .when(show_cached_badge, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr(lang, "relay.cached")),
                        )
                    })
                    .when(inline_search, |el| {
                        el.child(
                            div()
                                .w(px(320.0))
                                .max_w(px(340.0))
                                .min_w(px(220.0))
                                .flex_shrink(1.0)
                                .child(self.render_search_box("grid-search", cx)),
                        )
                    })
                    .when(signed_in, |el| {
                        let active = matches!(self.main_view_mode, MainViewMode::Notifications);
                        el.child(
                            div()
                                .id("nav-tab-notif")
                                .flex()
                                .flex_row()
                                .items_center()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .gap_1()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(if active {
                                    rgba(0x8b5cf62e)
                                } else {
                                    rgba(0x00000000)
                                })
                                .border_1()
                                .border_color(if active {
                                    rgb(BORDER_VIOLET)
                                } else {
                                    rgba(0x00000000)
                                })
                                .hover(|s| s.bg(rgba(0xffffff12)))
                                .text_xs()
                                .text_color(if active {
                                    rgb(ACCENT_VIOLET_TEXT)
                                } else {
                                    rgb(TEXT_SECONDARY)
                                })
                                .tooltip(move |_, cx| {
                                    NosTubeApp::tooltip_view(notif_label.clone(), cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !matches!(this.main_view_mode, MainViewMode::Notifications) {
                                        this.push_nav_snapshot();
                                        this.open_notifications_view(cx);
                                    }
                                }))
                                .child(crate::icons::icon(crate::icons::Icon::Bell, 14.0))
                                .when(unread > 0, |el| el.child(format!("{unread}"))),
                        )
                    })
                    // Both buttons return to a playing video; without one they lead nowhere.
                    .when(has_playback, |el| {
                        el.child(
                            div()
                                .id("nav-shrink-btn")
                                .flex()
                                .flex_row()
                                .items_center()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .gap_1()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xffffff12)))
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .tooltip(move |_, cx| {
                                    NosTubeApp::tooltip_view(shrink_hint.clone(), cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shrink_to_sidebar(cx);
                                }))
                                .child(crate::icons::icon(crate::icons::Icon::PanelLeft, 14.0))
                                .child(tr(lang, "nav.shrink")),
                        )
                        .child(
                            div()
                                .id("nav-back-to-player-btn")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(rgba(0x8b5cf624))
                                .hover(|s| s.bg(rgba(0x8b5cf636)))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(ACCENT_VIOLET_TEXT))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.exit_gallery_to_player(cx);
                                }))
                                .child(tr(lang, "nav.back_to_playback")),
                        )
                    }),
            )
            .into_any_element()
    }

    pub(crate) fn community_comment_count(&self) -> usize {
        count_comments(&self.community.comments.tree)
    }

    pub(crate) fn open_notification_target(
        &mut self,
        notification_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some((video_key, comment_id)) =
            self.community.notifications.open_target(&notification_id)
        else {
            return;
        };
        self.community.index_videos(&self.videos);
        if let Some(video) = self.community.known_videos.get(&video_key).cloned() {
            self.community.notification_error = None;
            self.community.highlighted_comment_id = Some(comment_id.clone());
            self.community.pending_comment_scroll = Some(comment_id);
            self.community.notification_return_pending = true;
            self.open_video_internal(video, ActiveQueue::GlobalFeed, cx);
            self.show_info_sidebar = true;
            self.right_sidebar_tab = RightSidebarTab::Comments;
        } else {
            self.community.notification_error = Some((notification_id, video_key));
            let lang = self.settings.language;
            self.set_notice(tr(lang, "notif.missing_video_detail"), cx);
        }
        self.community.save_persisted();
        cx.notify();
    }
}

fn find_comment_node<'a>(nodes: &'a [CommentNode], id: &str) -> Option<&'a CommentNode> {
    for n in nodes {
        if n.id == id {
            return Some(n);
        }
        if let Some(found) = find_comment_node(&n.replies, id) {
            return Some(found);
        }
    }
    None
}

fn count_comments(nodes: &[CommentNode]) -> usize {
    nodes.iter().map(|n| 1 + count_comments(&n.replies)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_nav_search_respects_1100px_threshold() {
        assert!(!use_inline_nav_search(true, 0.0));
        assert!(!use_inline_nav_search(true, 900.0));
        assert!(!use_inline_nav_search(true, 1099.0));
        assert!(!use_inline_nav_search(true, 1099.9));
        assert!(use_inline_nav_search(true, COMPACT_NAV_SEARCH_MIN_WIDTH));
        assert!(use_inline_nav_search(true, 1100.0));
        assert!(use_inline_nav_search(true, 1280.0));
    }

    #[test]
    fn search_and_tag_modes_keep_separate_header_at_all_widths() {
        for width in [900.0, 1099.0, 1100.0, 1280.0, 1920.0] {
            assert!(!use_inline_nav_search(false, width));
            assert_eq!(
                browse_search_placement(false, width),
                BrowseSearchPlacement::SeparateHeader
            );
            assert!(should_show_browse_header(false, width));
        }
    }

    #[test]
    fn browse_grid_renders_exactly_one_grid_search_across_width_changes() {
        for is_feed_mode in [true, false] {
            for width in [640.0, 900.0, 1099.0, 1100.0, 1280.0, 1600.0] {
                let (in_nav, in_header) = visible_grid_search_slots(true, is_feed_mode, width);
                assert_ne!(
                    in_nav, in_header,
                    "expected exactly one grid-search slot for is_feed_mode={is_feed_mode}, width={width}"
                );
            }
        }
    }

    #[test]
    fn wide_feed_hides_separate_browse_header_for_two_row_chrome() {
        assert!(!should_show_browse_header(true, 1100.0));
        assert!(!should_show_browse_header(true, 1280.0));
        assert!(should_show_browse_header(true, 1099.0));
        assert!(should_show_browse_header(true, 900.0));
    }

    #[test]
    fn non_browse_grid_views_show_no_grid_search_slots() {
        for is_feed_mode in [true, false] {
            for width in [900.0, 1100.0, 1280.0] {
                assert_eq!(
                    visible_grid_search_slots(false, is_feed_mode, width),
                    (false, false)
                );
            }
        }
    }
}
