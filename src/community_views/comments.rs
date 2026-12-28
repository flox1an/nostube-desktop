use super::*;
use crate::accent;
use crate::components::primitives::emoji_panel::{EmojiPick, emoji_panel};
use crate::icons::Icon;
use crate::is_local_video_item;

impl NosTubeApp {
    pub(crate) fn load_video_community_data(&mut self, video: &VideoItem, cx: &mut Context<Self>) {
        let video_ref = video.video_ref();
        let video_key = video_ref.canonical_key();
        let generation = self.community.comments.switch_video(video_key);
        self.community.comment_events.clear();
        self.community.comment_loading = true;
        self.community.comment_reply_parent = None;
        // The id of a local file is its path, which no relay must learn.
        if is_local_video_item(video) {
            self.community.comment_loading = false;
            return;
        }
        self.community.index_videos(std::slice::from_ref(video));
        self.load_zap_total(crate::app::zaps::video_zap_target(video), cx);

        let author_relays = self.cached_author_relays(&video.pubkey);
        let relays = crate::community::outbox::comment_read_relays(
            None,
            author_relays.as_ref(),
            &self.settings.active_relays(),
        );
        self.resolve_author_relays(vec![video.pubkey.clone()], cx);
        let ticket = self.session_state.current_ticket();
        let ref_clone = video_ref.clone();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = fetch_comments_and_reactions(ref_clone, relays).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !this.session_state.is_current(&ticket)
                    || this.community.comments.generation != generation
                {
                    return;
                }
                this.community.comment_loading = false;
                if crate::local_relay::store().is_some() {
                    this.read_local_comments(cx);
                    cx.notify();
                    return;
                }
                if let Ok((comment_events, reaction_events)) = res {
                    let blocked = this
                        .community
                        .moderation_policy
                        .self_reported_illegal_pubkeys
                        .clone();
                    let tree = build_comment_tree(
                        &video_ref,
                        &comment_events,
                        &this.community.mutes,
                        &blocked,
                    );
                    this.community.comment_events = comment_events;
                    this.community.comments.apply_if_current(
                        &video_ref.canonical_key(),
                        generation,
                        tree,
                    );
                    this.community
                        .reactions
                        .ingest_events(&video_ref, reaction_events);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Pinned header actions (Like/Dislike, Follow, Share, Mehr→Mute/Report) for `render_info_sidebar`.
    fn info_save_button(&self, video: &VideoItem, cx: &mut Context<Self>) -> AnyElement {
        let saved = &self.library.saved;
        let kept = saved.is_later(video) || saved.entry(video).is_some();
        let video = video.clone();
        crate::components::icon_toggle_button(
            "action-save-btn",
            crate::icons::Icon::Bookmark,
            14.0,
            kept,
            Some(tr(self.settings.language, "library.save_title").into()),
            cx.listener(move |this, _, _, cx| this.open_save_dialog(video.clone(), cx)),
        )
    }

    pub(crate) fn render_info_pinned_actions(
        &self,
        video: &VideoItem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let video_ref = video.video_ref();
        let owner = self.session_state.scope.pubkey();
        let blocked = &self
            .community
            .moderation_policy
            .self_reported_illegal_pubkeys;
        let summary = self.community.reactions.summary(&video_ref, owner, blocked);
        let is_followed = is_following(&self.community.follows, &video.pubkey);
        let is_muted = self.community.mutes.is_muted(&video.pubkey);
        let can_author_act = is_real_author_pubkey(&video.pubkey);

        let follow_delivery = owner
            .and_then(|pk| self.community.delivery.get(&format!("follow:{pk}")))
            .map(|op| match &op.phase {
                OperationPhase::Signing => tr(lang, "delivery.signing"),
                OperationPhase::Sending => tr(lang, "delivery.sending"),
                OperationPhase::Confirmed => tr(lang, "delivery.confirmed"),
                OperationPhase::PartialFailure => tr(lang, "delivery.partial"),
                OperationPhase::Failed => tr(lang, "delivery.failed"),
                OperationPhase::Rejected { .. } => tr(lang, "delivery.rejected"),
                OperationPhase::Timeout => tr(lang, "delivery.timeout"),
                OperationPhase::Cancelled => tr(lang, "common.cancel"),
            });

        let reaction_phase = self
            .community
            .delivery
            .get(&format!("react:{}", video_ref.canonical_key()))
            .map(|op| &op.phase);
        let reaction_in_flight = matches!(
            reaction_phase,
            Some(OperationPhase::Signing | OperationPhase::Sending)
        );
        let reaction_status_label = reaction_phase.and_then(|phase| match phase {
            OperationPhase::Signing => Some(tr(lang, "delivery.signing")),
            OperationPhase::Sending => Some(tr(lang, "delivery.sending")),
            OperationPhase::Failed => Some(tr(lang, "delivery.failed")),
            OperationPhase::Timeout => Some(tr(lang, "delivery.timeout")),
            OperationPhase::Rejected { .. } => Some(tr(lang, "delivery.rejected")),
            _ => None,
        });

        let video_for_like = video.clone();
        let video_for_dislike = video.clone();
        let video_for_share = video.clone();
        let author_for_follow = video.pubkey.clone();
        let author_for_mute = video.pubkey.clone();
        let report_target = ReportTarget::Video {
            video_ref: video_ref.clone(),
        };

        let decision = self
            .community
            .moderation_policy
            .evaluate_video(&video.into(), ModerationSurface::DirectLink);

        div()
            .flex()
            .flex_col()
            .gap_2()
            .pt_2()
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .when(matches!(decision, ModerationDecision::Block { .. }), |el| {
                el.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(rgba(0xef444428))
                        .text_xs()
                        .text_color(rgb(0xfca5a5))
                        .child(tr(lang, "mod.blocked_author")),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id("action-like-btn")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(
                                if summary.user_reaction == Some(ReactionPolarity::Upvote)
                                    || reaction_in_flight
                                {
                                    rgba(accent::tint(0x33))
                                } else {
                                    rgb(BG_BUTTON)
                                },
                            )
                            .border_1()
                            .border_color(if reaction_in_flight {
                                rgb(accent::border())
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .cursor_pointer()
                            .text_xs()
                            .text_color(if reaction_in_flight {
                                rgb(accent::text())
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.submit_reaction(
                                    video_for_like.clone(),
                                    ReactionPolarity::Upvote,
                                    cx,
                                );
                            }))
                            .child(crate::icons::icon(crate::icons::Icon::ThumbsUp, 13.0))
                            .child(if reaction_in_flight {
                                "…".to_string()
                            } else {
                                format!("{}", summary.upvotes)
                            }),
                    )
                    .child(
                        div()
                            .id("action-dislike-btn")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(
                                if summary.user_reaction == Some(ReactionPolarity::Downvote) {
                                    rgba(0xef444433)
                                } else {
                                    rgb(BG_BUTTON)
                                },
                            )
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.submit_reaction(
                                    video_for_dislike.clone(),
                                    ReactionPolarity::Downvote,
                                    cx,
                                );
                            }))
                            .child(crate::icons::icon(crate::icons::Icon::ThumbsDown, 13.0))
                            .child(format!("{}", summary.downvotes)),
                    )
                    .children(crate::app::zaps::video_zap_target(video).map(|target| {
                        self.render_zap_button(
                            "action-zap-btn",
                            target,
                            crate::app::zaps::ZapButtonStyle::Row,
                            cx,
                        )
                    }))
                    .when(!is_local_video_item(video), |el| {
                        el.child(
                            div()
                                .id("action-share-btn")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(BG_BUTTON))
                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_share_dialog(video_for_share.clone(), cx);
                                }))
                                .child(tr(lang, "info.share")),
                        )
                    })
                    .child(self.info_save_button(video, cx))
                    .child(self.cast_button("action-cast-btn", cx))
                    .when(can_author_act, |el| {
                        el.child(div().ml_auto().child(crate::components::subscribe_button(
                            "action-follow-btn",
                            lang,
                            is_followed,
                            crate::components::SubscribeButtonSize::Compact,
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_follow_author(author_for_follow.clone(), cx);
                            }),
                        )))
                    })
                    .child(
                        div()
                            .id("action-more-toggle")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(if self.info_more_menu_open {
                                rgba(accent::tint(0x24))
                            } else {
                                rgb(BG_BUTTON)
                            })
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.info_more_menu_open = !this.info_more_menu_open;
                                cx.notify();
                            }))
                            .child(tr(lang, "info.more"))
                            .child(crate::icons::icon(crate::icons::Icon::ChevronDown, 12.0)),
                    ),
            )
            .when(self.info_more_menu_open, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(BG_BUTTON))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .when(can_author_act, |el| {
                            el.child(
                                div()
                                    .id("action-mute-btn")
                                    .py_0p5()
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_mute_author(author_for_mute.clone(), cx);
                                    }))
                                    .child(if is_muted {
                                        tr(lang, "mod.unmute")
                                    } else {
                                        tr(lang, "mod.mute")
                                    }),
                            )
                        })
                        .child(
                            div()
                                .id("action-report-btn")
                                .py_0p5()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .hover(|s| s.text_color(rgb(0xfca5a5)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.info_more_menu_open = false;
                                    this.community.report_dialog_target =
                                        Some(report_target.clone());
                                    this.community.report_dialog_reason = ReportReason::Spam;
                                    cx.notify();
                                }))
                                .child(tr(lang, "mod.report")),
                        ),
                )
            })
            .when_some(follow_delivery, |el, label| {
                el.child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(label))
            })
            .when_some(reaction_status_label, |el, label| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(if reaction_in_flight {
                            rgb(accent::text())
                        } else {
                            rgb(0xfca5a5)
                        })
                        .child(label),
                )
            })
            .when(
                matches!(self.community.mutes.sync_state(), MuteSyncState::LocalOnly) && is_muted,
                |el| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(tr(lang, "mod.muted")),
                    )
                },
            )
            .into_any_element()
    }

    /// Threaded comments tab body inside `render_info_sidebar`.
    pub(crate) fn render_comments_tab(
        &self,
        video: &VideoItem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let video_ref = video.video_ref();
        let owner = self.session_state.scope.pubkey();
        let highlighted_id = self.community.highlighted_comment_id.as_deref();
        let mut comment_els = Vec::new();
        // UX-005: Surface the target reply thread first so it is visible immediately without manual scrolling.
        if let Some(target_id) = highlighted_id {
            let mut target_roots = Vec::new();
            let mut other_roots = Vec::new();
            for node in &self.community.comments.tree {
                if find_comment_node(std::slice::from_ref(node), target_id).is_some() {
                    target_roots.push(node.clone());
                } else {
                    other_roots.push(node.clone());
                }
            }
            if !target_roots.is_empty() {
                flatten_comments(
                    self,
                    &target_roots,
                    highlighted_id,
                    &mut comment_els,
                    lang,
                    cx,
                );
                flatten_comments(
                    self,
                    &other_roots,
                    highlighted_id,
                    &mut comment_els,
                    lang,
                    cx,
                );
            } else {
                flatten_comments(
                    self,
                    &self.community.comments.tree,
                    highlighted_id,
                    &mut comment_els,
                    lang,
                    cx,
                );
            }
        } else {
            flatten_comments(
                self,
                &self.community.comments.tree,
                None,
                &mut comment_els,
                lang,
                cx,
            );
        }

        let draft_text = owner
            .map(|pk| {
                self.community
                    .comment_drafts
                    .get_draft(&CommentDraftKey {
                        owner_pubkey: pk.to_string(),
                        video_key: video_ref.canonical_key(),
                        parent_comment_id: self
                            .community
                            .comment_reply_parent
                            .as_ref()
                            .map(|(id, _)| id.clone()),
                    })
                    .to_string()
            })
            .unwrap_or_default();

        let focused = matches!(self.community.active_input, ActiveCommunityInput::Comment);

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(if owner.is_none() {
                div()
                    .id("comment-guest-signin")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgba(accent::tint(0x1f)))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(accent::text()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_login_panel_for(Some(LoginReason::Comment), cx);
                    }))
                    .child(tr(lang, "comments.guest_hint"))
                    .into_any_element()
            } else {
                let comment_in_flight = self.comment_in_flight();
                let can_send = !comment_in_flight && !draft_text.trim().is_empty();
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when_some(
                        self.community.comment_reply_parent.clone(),
                        |el, (_, key)| {
                            let label = self.profile_labels(&key, None).0;
                            el.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .text_color(rgb(accent::text()))
                                    .child(self.link_to_profile(
                                        "comment-reply-author",
                                        &key,
                                        tf(lang, "comments.replying_to", &[&label]),
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .id("cancel-comment-reply")
                                            .cursor_pointer()
                                            .text_color(rgb(TEXT_MUTED))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.community.comment_reply_parent = None;
                                                cx.notify();
                                            }))
                                            .child(tr(lang, "comments.cancel_reply")),
                                    ),
                            )
                        },
                    )
                    .child({
                        let mut buf = self.community.comment_editor.clone();
                        buf.sync_text(&draft_text);
                        if comment_in_flight {
                            crate::ui_controls::text_input_disabled(
                                "comment-input-box",
                                &buf,
                                tr(lang, "comments.placeholder"),
                                true,
                            )
                        } else {
                            crate::ui_controls::text_input(
                                "comment-input-box",
                                &buf,
                                tr(lang, "comments.placeholder"),
                                focused,
                                true,
                            )
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.blur_community_input(ActiveCommunityInput::Comment, cx);
                            }))
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.search_focused = false;
                                    this.community.active_input = ActiveCommunityInput::Comment;
                                    this.focus_handle.focus(window, cx);
                                    cx.notify();
                                },
                            ))
                        }
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.render_comment_emoji_button(comment_in_flight, cx))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("comment-send-btn")
                                    .flex_shrink_0()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .map(|el| {
                                        if can_send {
                                            el.bg(rgb(accent::fill()))
                                                .hover(|s| s.bg(rgb(accent::hover())))
                                                .cursor_pointer()
                                                .text_color(rgb(accent::on_fill()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.submit_comment(cx);
                                                }))
                                        } else {
                                            el.bg(rgb(BG_BUTTON))
                                                .opacity(0.6)
                                                .cursor_default()
                                                .text_color(rgb(TEXT_MUTED))
                                        }
                                    })
                                    .child(if comment_in_flight {
                                        tr(lang, "delivery.sending").to_string()
                                    } else {
                                        format!("{} ⌘↵", tr(lang, "comments.send"))
                                    }),
                            ),
                    )
                    .children(
                        (!comment_in_flight)
                            .then_some(self.comment_emoji_category)
                            .flatten()
                            .map(|category| {
                                let app = cx.entity();
                                emoji_panel(category, move |pick, window, cx| {
                                    app.update(cx, |this, cx| {
                                        this.pick_comment_emoji(pick, window, cx)
                                    });
                                })
                            }),
                    )
                    .into_any_element()
            })
            .child(
                if self.community.comment_loading && comment_els.is_empty() {
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr(lang, "comments.loading"))
                        .into_any_element()
                } else if comment_els.is_empty() {
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr(lang, "comments.empty"))
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .children(comment_els)
                        .into_any_element()
                },
            )
            .into_any_element()
    }

    /// Whether a comment for the currently selected video is being signed or sent.
    pub(crate) fn comment_in_flight(&self) -> bool {
        let Some(video) = &self.selected_video else {
            return false;
        };
        let key = format!("comment:{}", video.video_ref().canonical_key());
        self.community
            .delivery
            .get(&key)
            .is_some_and(|op| matches!(op.phase, OperationPhase::Signing | OperationPhase::Sending))
    }

    fn render_comment_emoji_button(&self, disabled: bool, cx: &Context<Self>) -> AnyElement {
        let open = !disabled && self.comment_emoji_category.is_some();
        let tip: SharedString = tr(self.settings.language, "live.chat_emoji").into();
        div()
            .id("comment-emoji")
            .p_1()
            .rounded_md()
            .text_color(rgb(if open { accent::text() } else { TEXT_MUTED }))
            .when(disabled, |el| el.opacity(0.5).cursor_default())
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .when(open, |el| el.bg(rgba(accent::tint(0x33))))
                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                    .tooltip(move |_, cx| Self::tooltip_view(tip.clone(), cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.comment_emoji_category = match this.comment_emoji_category {
                            Some(_) => None,
                            None => Some(0),
                        };
                        cx.notify();
                    }))
            })
            .child(crate::icons::icon(Icon::Smile, 16.0))
            .into_any_element()
    }

    /// Puts an emoji at the caret of the comment input. The panel stays open for more.
    fn pick_comment_emoji(
        &mut self,
        pick: EmojiPick,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.comment_in_flight() {
            return;
        }
        match pick {
            EmojiPick::Category(category) => self.comment_emoji_category = Some(category),
            EmojiPick::Emoji(emoji) => {
                self.search_focused = false;
                self.community.active_input = ActiveCommunityInput::Comment;
                self.with_community_editor(|editor| {
                    editor.commit_text(None, emoji, crate::text_edit::MULTILINE);
                });
                self.focus_handle.focus(window, cx);
            }
        }
        cx.notify();
    }

    /// Whether the comment or chat input has the caret and an account to write with.
    pub(crate) fn community_input_ready(&self) -> bool {
        self.session_state.scope.pubkey().is_some()
            && match self.community.active_input {
                ActiveCommunityInput::None => false,
                ActiveCommunityInput::Comment => {
                    self.selected_video.is_some() && !self.comment_in_flight()
                }
                ActiveCommunityInput::LiveChat => !self.chat_in_flight(),
            }
    }

    /// Edits the comment or chat input that has the caret and keeps its draft in step.
    pub(crate) fn with_community_editor<R>(
        &mut self,
        edit: impl FnOnce(&mut crate::text_edit::TextEditBuffer) -> R,
    ) -> Option<R> {
        let owner_pubkey = self.session_state.scope.pubkey()?.to_string();
        let community = &mut self.community;
        match community.active_input {
            ActiveCommunityInput::None => None,
            ActiveCommunityInput::Comment => {
                let key = CommentDraftKey {
                    owner_pubkey,
                    video_key: self.selected_video.as_ref()?.video_ref().canonical_key(),
                    parent_comment_id: community
                        .comment_reply_parent
                        .as_ref()
                        .map(|(id, _)| id.clone()),
                };
                let editor = &mut community.comment_editor;
                editor.sync_text(community.comment_drafts.get_draft(&key));
                let result = edit(editor);
                community.comment_drafts.set_draft(key, editor.text.clone());
                Some(result)
            }
            ActiveCommunityInput::LiveChat => {
                let key = crate::live::chat::LiveChatDraftKey {
                    owner_pubkey,
                    stream_address: community.live_chat.stream_address.clone(),
                };
                let editor = &mut community.live_chat_editor;
                editor.sync_text(community.live_chat_drafts.get_draft(&key));
                let result = edit(editor);
                community
                    .live_chat_drafts
                    .set_draft(key, editor.text.clone());
                Some(result)
            }
        }
    }

    pub(crate) fn handle_community_text_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::text_edit::{MULTILINE, TextKeyOutcome};
        let active = self.community.active_input;
        if active == ActiveCommunityInput::None {
            return false;
        }
        let outcome = self.with_community_editor(|editor| {
            crate::components::primitives::text_input::apply_key(editor, event, MULTILINE, cx)
        });
        match outcome {
            // Chat and comments are multi-line: Enter adds a line, Cmd/Ctrl+Enter sends.
            Some(TextKeyOutcome::Submit) if active == ActiveCommunityInput::Comment => {
                self.submit_comment(cx);
            }
            Some(TextKeyOutcome::Submit) => self.submit_live_chat(cx),
            Some(TextKeyOutcome::Cancel) => {
                self.community.active_input = ActiveCommunityInput::None;
            }
            Some(_) => {}
            None if event.keystroke.key == "escape" => {
                self.community.active_input = ActiveCommunityInput::None;
            }
            None => return false,
        }
        cx.notify();
        true
    }
}

fn flatten_comments(
    app: &NosTubeApp,
    nodes: &[CommentNode],
    highlighted_id: Option<&str>,
    out: &mut Vec<AnyElement>,
    lang: crate::i18n::Language,
    cx: &mut Context<NosTubeApp>,
) {
    for node in nodes {
        let indent = (node.depth.min(6) as f32) * 12.0;
        let is_highlighted = highlighted_id == Some(node.id.as_str());
        let reply_id = node.id.clone();
        let reply_author = node.pubkey.clone();
        out.push(
            div()
                .id(SharedString::from(format!("comment-{}", node.id)))
                .ml(px(indent))
                .py_2()
                .when(is_highlighted, |el| {
                    el.px_2()
                        .rounded_md()
                        .bg(rgba(accent::tint(0x2e)))
                        .border_1()
                        .border_color(rgb(accent::border()))
                })
                .when(!is_highlighted, |el| {
                    el.border_t_1().border_color(rgb(BORDER_SUBTLE))
                })
                .flex()
                .flex_col()
                .gap_1()
                .when(is_highlighted, |el| {
                    el.child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(accent::text()))
                            .child(tr(lang, "notif.jump_target_label")),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(app.profile_link("comment-author", &node.pubkey, None, 24., cx))
                        .child(
                            div()
                                .id(SharedString::from(format!("reply-{}", node.id)))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.community.comment_reply_parent =
                                        Some((reply_id.clone(), reply_author.clone()));
                                    this.community.active_input = ActiveCommunityInput::Comment;
                                    this.focus_handle.focus(window, cx);
                                    cx.notify();
                                }))
                                .child(tr(lang, "comments.reply")),
                        ),
                )
                .child({
                    let (content, pictures) = app.inline_images(
                        &format!("comment-{}", node.id),
                        &node.content,
                        &node.pubkey,
                        app.selected_video
                            .as_ref()
                            .map(|video| video.pubkey.as_str()),
                        cx,
                    );
                    div()
                        .pl(px(30.))
                        .text_sm()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(app.render_rich_text(
                            SharedString::from(format!("comment-body-{}", node.id)),
                            &content,
                            false,
                            cx,
                        ))
                        .children(pictures)
                })
                .into_any_element(),
        );
        flatten_comments(app, &node.replies, highlighted_id, out, lang, cx);
    }
}
