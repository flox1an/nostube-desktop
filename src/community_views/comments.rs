use super::*;

impl NosTubeApp {
    pub(crate) fn load_video_community_data(&mut self, video: &VideoItem, cx: &mut Context<Self>) {
        let video_ref = video.video_ref();
        let video_key = video_ref.canonical_key();
        let generation = self.community.comments.switch_video(video_key);
        self.community.comment_events.clear();
        self.community.comment_loading = true;
        self.community.comment_reply_parent = None;
        self.community.index_videos(std::slice::from_ref(video));

        let relays = self
            .session_state
            .relay_plan(&self.settings.relays)
            .read_relays;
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

        let decision = self.community.moderation_policy.evaluate_video(
            &VideoModerationInput {
                event_id: &video.id,
                pubkey: &video.pubkey,
                tags: &video.tags,
                content_warning: video.content_warning.as_deref(),
                alias_ids: &video.alias_ids,
            },
            ModerationSurface::DirectLink,
        );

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
                                    rgba(0x8b5cf633)
                                } else {
                                    rgb(BG_BUTTON)
                                },
                            )
                            .border_1()
                            .border_color(if reaction_in_flight {
                                rgb(BORDER_VIOLET)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .cursor_pointer()
                            .text_xs()
                            .text_color(if reaction_in_flight {
                                rgb(ACCENT_VIOLET_TEXT)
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
                    .child(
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
                                let public_ref = NosTubeApp::public_video_ref(&video_for_share);
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(public_ref));
                                this.set_notice(
                                    tr(this.settings.language, "notice.link_copied"),
                                    cx,
                                );
                            }))
                            .child(tr(lang, "info.share")),
                    )
                    .when(can_author_act, |el| {
                        el.child(
                            div()
                                .id("action-follow-btn")
                                .ml_auto()
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .bg(if is_followed {
                                    rgb(BG_BUTTON)
                                } else {
                                    rgb(ACCENT_VIOLET)
                                })
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_follow_author(author_for_follow.clone(), cx);
                                }))
                                .child(if is_followed {
                                    tr(lang, "subs.following")
                                } else {
                                    tr(lang, "subs.follow")
                                }),
                        )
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
                                rgba(0x8b5cf624)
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
                            rgb(ACCENT_VIOLET_TEXT)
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
                    .bg(rgba(0x8b5cf61f))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(ACCENT_VIOLET_TEXT))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_login_panel_for(Some(LoginReason::Comment), cx);
                    }))
                    .child(tr(lang, "comments.guest_hint"))
                    .into_any_element()
            } else {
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
                                    .text_color(rgb(ACCENT_VIOLET_TEXT))
                                    .child(tf(lang, "comments.replying_to", &[&label]))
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
                    .child(
                        div()
                            .id("comment-input-box")
                            .px_2()
                            .py_1p5()
                            .rounded_md()
                            .bg(rgb(0x0e0e15))
                            .border_1()
                            .border_color(if focused {
                                rgb(ACCENT_VIOLET)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .cursor_pointer()
                            .text_xs()
                            .text_color(if draft_text.is_empty() {
                                rgb(TEXT_MUTED)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.search_focused = false;
                                this.community.active_input = ActiveCommunityInput::Comment;
                                this.focus_handle.focus(window, cx);
                                cx.notify();
                            }))
                            .child(if draft_text.is_empty() {
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(if focused {
                                        format!("| {}", tr(lang, "comments.placeholder"))
                                    } else {
                                        tr(lang, "comments.placeholder").to_string()
                                    })
                                    .into_any_element()
                            } else if focused {
                                let mut buf = self.community.comment_editor.clone();
                                buf.sync_text(&draft_text);
                                render_editor_content(&buf).into_any_element()
                            } else {
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(draft_text)
                                    .into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .id("comment-send-btn")
                            .self_end()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(ACCENT_VIOLET))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_comment(cx);
                            }))
                            .child(format!("{} ⌘↵", tr(lang, "comments.send"))),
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

    pub(crate) fn handle_community_text_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        cmd_or_ctrl: bool,
        shift: bool,
        alt: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let active = self.community.active_input;
        if active == ActiveCommunityInput::None {
            return false;
        }
        if key == "escape" {
            self.community.active_input = ActiveCommunityInput::None;
            cx.notify();
            return true;
        }
        if key == "enter" && cmd_or_ctrl {
            match active {
                ActiveCommunityInput::Comment => self.submit_comment(cx),
                ActiveCommunityInput::LiveChat => self.submit_live_chat(cx),
                ActiveCommunityInput::None => {}
            }
            return true;
        }

        let clipboard = if cmd_or_ctrl && key == "v" {
            cx.read_from_clipboard().and_then(|item| item.text())
        } else {
            None
        };

        let apply_key = |buf: &mut crate::text_edit::TextEditBuffer| -> bool {
            if cmd_or_ctrl {
                match key {
                    "a" => {
                        buf.select_all();
                        true
                    }
                    "z" => {
                        buf.undo();
                        true
                    }
                    "v" => {
                        if let Some(pasted) = clipboard.as_deref() {
                            buf.insert_str(pasted);
                        }
                        true
                    }
                    "left" => {
                        buf.move_home(shift);
                        true
                    }
                    "right" => {
                        buf.move_end(shift);
                        true
                    }
                    _ => true,
                }
            } else if alt {
                match key {
                    "left" => {
                        buf.move_word_left(shift);
                        true
                    }
                    "right" => {
                        buf.move_word_right(shift);
                        true
                    }
                    _ => true,
                }
            } else {
                match key {
                    "left" => {
                        buf.move_left(shift);
                        true
                    }
                    "right" => {
                        buf.move_right(shift);
                        true
                    }
                    "home" => {
                        buf.move_home(shift);
                        true
                    }
                    "end" => {
                        buf.move_end(shift);
                        true
                    }
                    "backspace" => {
                        buf.backspace();
                        true
                    }
                    "delete" => {
                        buf.delete();
                        true
                    }
                    "space" => {
                        buf.insert_str(" ");
                        true
                    }
                    "enter" => {
                        buf.insert_str("\n");
                        true
                    }
                    _ => {
                        if let Some(ch) = key_char {
                            buf.insert_str(ch);
                        }
                        true
                    }
                }
            }
        };

        match active {
            ActiveCommunityInput::None => false,
            ActiveCommunityInput::Comment => {
                let (Some(video), Some(owner)) = (
                    self.selected_video.as_ref(),
                    self.session_state.scope.pubkey(),
                ) else {
                    return false;
                };
                let dk = CommentDraftKey {
                    owner_pubkey: owner.to_string(),
                    video_key: video.video_ref().canonical_key(),
                    parent_comment_id: self
                        .community
                        .comment_reply_parent
                        .as_ref()
                        .map(|(id, _)| id.clone()),
                };
                let current = self.community.comment_drafts.get_draft(&dk).to_string();
                self.community.comment_editor.sync_text(&current);
                apply_key(&mut self.community.comment_editor);
                let updated = self.community.comment_editor.text.clone();
                self.community.comment_drafts.set_draft(dk, updated);
                cx.notify();
                true
            }
            ActiveCommunityInput::LiveChat => {
                let Some(owner) = self.session_state.scope.pubkey() else {
                    return false;
                };
                let dk = crate::live::chat::LiveChatDraftKey {
                    owner_pubkey: owner.to_string(),
                    stream_address: self.community.live_chat.stream_address.clone(),
                };
                let current = self.community.live_chat_drafts.get_draft(&dk).to_string();
                self.community.live_chat_editor.sync_text(&current);
                apply_key(&mut self.community.live_chat_editor);
                let updated = self.community.live_chat_editor.text.clone();
                self.community.live_chat_drafts.set_draft(dk, updated);
                cx.notify();
                true
            }
        }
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
                        .bg(rgba(0x8b5cf62e))
                        .border_1()
                        .border_color(rgb(BORDER_VIOLET))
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
                            .text_color(rgb(ACCENT_VIOLET_TEXT))
                            .child(tr(lang, "notif.jump_target_label")),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(app.profile_identity(&node.pubkey, None, 24.))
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
                .child(
                    div()
                        .pl(px(30.))
                        .text_sm()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(node.content.clone()),
                )
                .into_any_element(),
        );
        flatten_comments(app, &node.replies, highlighted_id, out, lang, cx);
    }
}
