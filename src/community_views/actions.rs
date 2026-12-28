use super::*;
use crate::is_local_video_item;

/// Applies an event that reached a relay: clears the draft, shows the comment, ...
pub(crate) type FinishDelivery =
    Box<dyn FnOnce(&mut NosTubeApp, nostr_sdk::prelude::Event, &mut Context<NosTubeApp>)>;

impl NosTubeApp {
    /// Sign a community event via NIP-46, track per-relay delivery, and invoke
    /// `on_confirmed` or `on_failed` on the GPUI thread.
    ///
    /// Returns `false` if `delivery.begin_signing` rejected the request (e.g., duplicate click).
    pub(crate) fn dispatch_signed_action(
        &mut self,
        session: Nip46Session,
        key: String,
        req: SignRequest,
        on_confirmed: impl FnOnce(&mut Self, nostr_sdk::prelude::Event, &mut Context<Self>) + 'static,
        on_failed: impl FnOnce(&mut Self, Option<&SignOutcome>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        let extra = if matches!(
            req.action,
            crate::nip46::CommunityAction::FollowSet | crate::nip46::CommunityAction::RelayList
        ) {
            self.metadata_bootstrap_relays()
        } else {
            Vec::new()
        };
        let write_relays = self.own_publish_relays(&extra);
        self.dispatch_signed_action_to(session, key, req, write_relays, on_confirmed, on_failed, cx)
    }

    pub(crate) fn dispatch_signed_action_to(
        &mut self,
        session: Nip46Session,
        key: String,
        req: SignRequest,
        write_relays: Vec<String>,
        on_confirmed: impl FnOnce(&mut Self, nostr_sdk::prelude::Event, &mut Context<Self>) + 'static,
        on_failed: impl FnOnce(&mut Self, Option<&SignOutcome>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        let ticket = self.session_state.current_ticket();
        let owner = session.user_pubkey.clone();
        if !self
            .community
            .delivery
            .begin_signing(key.clone(), req.action, ticket.generation)
        {
            return false;
        }
        self.unfinished_deliveries.forget(&key);
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = sign_event_with_session(
                &session,
                req,
                &owner,
                ticket.generation,
                Duration::from_secs(20),
            )
            .await;
            let _ = tx.send(outcome);
        });
        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !this.session_state.is_current(&ticket) {
                    return;
                }
                match outcome {
                    SignOutcome::Signed { event, .. } => {
                        let _ = this.community.delivery.attach_signed(
                            &key,
                            event.clone(),
                            &write_relays,
                        );
                        let (ptx, prx) = oneshot::channel();
                        let ev_clone = event.clone();
                        let relays = write_relays.clone();
                        this.runtime.spawn(async move {
                            let res = publish_event_per_relay(ev_clone, relays).await;
                            let _ = ptx.send(res);
                        });
                        let key_inner = key.clone();
                        cx.spawn(async move |this, cx| {
                            let Ok(results) = prx.await else {
                                return;
                            };
                            let _ = this.update(cx, |this, cx| {
                                if !this.session_state.is_current(&ticket) {
                                    return;
                                }
                                for (url, st) in results {
                                    this.community
                                        .delivery
                                        .record_relay_result(&key_inner, &url, st);
                                }
                                if this
                                    .community
                                    .delivery
                                    .get(&key_inner)
                                    .is_some_and(|op| op.is_confirmed())
                                {
                                    on_confirmed(this, event, cx);
                                } else {
                                    this.unfinished_deliveries.keep(
                                        &key_inner,
                                        event.id.to_hex(),
                                        Box::new(on_confirmed),
                                    );
                                    on_failed(this, None, cx);
                                }
                                cx.notify();
                            });
                        })
                        .detach();
                    }
                    other => {
                        this.community
                            .delivery
                            .apply_sign_outcome_failure(&key, &other);
                        on_failed(this, Some(&other), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub(crate) fn toggle_follow_author(&mut self, target_pubkey: String, cx: &mut Context<Self>) {
        let Some(session) = self.account_session.clone() else {
            self.open_login_panel_for(Some(LoginReason::Follow), cx);
            return;
        };
        let ticket = self.session_state.current_ticket();
        let owner = session.user_pubkey.clone();
        let currently = is_following(&self.community.follows, &target_pubkey);
        let change = if currently {
            FollowChange::Unfollow(target_pubkey.clone())
        } else {
            FollowChange::Follow(target_pubkey.clone())
        };
        let unsigned = match build_follow_set_update(&self.community.follows, change) {
            Ok(u) => u,
            Err(err) => {
                self.set_notice(format!("{err:?}"), cx);
                return;
            }
        };
        let key = format!("follow:{owner}");
        let req = unsigned.to_sign_request(&owner, ticket.generation);
        self.dispatch_signed_action(
            session,
            key,
            req,
            |this, event, cx| {
                apply_confirmed_follow_event(&mut this.community.follows, &event);
                this.load_subscriptions_feed(cx);
            },
            |this, outcome, cx| {
                if let Some(other) = outcome {
                    this.set_notice(format!("{other:?}"), cx);
                }
            },
            cx,
        );
    }

    pub(crate) fn submit_reaction(
        &mut self,
        video: VideoItem,
        polarity: ReactionPolarity,
        cx: &mut Context<Self>,
    ) {
        if is_local_video_item(&video) {
            return;
        }
        let Some(session) = self.account_session.clone() else {
            self.open_login_panel_for(Some(LoginReason::Reaction), cx);
            return;
        };
        let ticket = self.session_state.current_ticket();
        let owner = session.user_pubkey.clone();
        let video_ref = video.video_ref();
        let Ok(unsigned) = build_reaction_event(&video_ref, polarity) else {
            return;
        };
        let req = unsigned.to_sign_request(&owner, ticket.generation);
        let key = format!("react:{}", video_ref.canonical_key());
        let recipient_relays = self.cached_author_relays(&video.pubkey);
        let write_relays = crate::community::outbox::reaction_publish_relays(
            &self.settings.active_relays(),
            &self.session_state.own_outbox_relays(),
            recipient_relays.as_ref(),
            None,
        );
        self.resolve_author_relays(vec![video.pubkey.clone()], cx);
        let vr_ok = video_ref.clone();
        let vr_err = video_ref.clone();
        if self.dispatch_signed_action_to(
            session,
            key,
            req,
            write_relays,
            move |this, event, _| {
                this.community
                    .reactions
                    .confirm_event(&vr_ok, event.clone());
                this.community.own_reactions.push(event);
            },
            move |this, outcome, _| {
                let reason = match outcome {
                    Some(other) => format!("{other:?}"),
                    None => "relay_unconfirmed".to_string(),
                };
                this.community.reactions.reject_pending(&vr_err, reason);
            },
            cx,
        ) {
            self.community.reactions.begin_pending(&video_ref, polarity);
        }
    }

    /// Takes the focus from `input`, unless another input has it by now.
    pub(crate) fn blur_community_input(
        &mut self,
        input: ActiveCommunityInput,
        cx: &mut Context<Self>,
    ) {
        if self.community.active_input == input {
            self.community.active_input = ActiveCommunityInput::None;
            cx.notify();
        }
    }

    pub(crate) fn submit_comment(&mut self, cx: &mut Context<Self>) {
        if self.comment_in_flight() {
            return;
        }
        let Some(video) = self.selected_video.clone() else {
            return;
        };
        if is_local_video_item(&video) {
            return;
        }
        let Some(session) = self.account_session.clone() else {
            self.open_login_panel_for(Some(LoginReason::Comment), cx);
            return;
        };
        let ticket = self.session_state.current_ticket();
        let owner = session.user_pubkey.clone();
        let video_ref = video.video_ref();
        let parent_id = self
            .community
            .comment_reply_parent
            .as_ref()
            .map(|(id, _)| id.clone());
        let draft_key = CommentDraftKey {
            owner_pubkey: owner.clone(),
            video_key: video_ref.canonical_key(),
            parent_comment_id: parent_id.clone(),
        };
        let text = self
            .community
            .comment_drafts
            .get_draft(&draft_key)
            .to_string();
        let parent_node = parent_id
            .as_deref()
            .and_then(|pid| find_comment_node(&self.community.comments.tree, pid));
        let Ok(unsigned) = build_comment_event(&video_ref, parent_node, &text, false) else {
            return;
        };
        let req = unsigned.to_sign_request(&owner, ticket.generation);
        let key = format!("comment:{}", video_ref.canonical_key());
        let video_author_relays = self.cached_author_relays(&video.pubkey);
        let reply_to_author_relays =
            parent_node.and_then(|node| self.cached_author_relays(&node.pubkey));
        let mentioned_pubkeys: Vec<String> = unsigned
            .tags
            .iter()
            .filter(|tag| tag.first().map(String::as_str) == Some("p"))
            .filter_map(|tag| tag.get(1).cloned())
            .filter(|pk| pk != &video.pubkey && parent_node.is_none_or(|n| pk != &n.pubkey))
            .collect();
        let mentioned_owned: Vec<crate::community::outbox::AuthorRelayList> = mentioned_pubkeys
            .iter()
            .filter_map(|pk| self.cached_author_relays(pk))
            .collect();
        let mentioned_refs: Vec<&crate::community::outbox::AuthorRelayList> =
            mentioned_owned.iter().collect();
        let write_relays = crate::community::outbox::comment_publish_relays(
            &crate::community::outbox::CommentPublishInput {
                video_source_relay: None,
                own_outbox_relays: &self.session_state.own_outbox_relays(),
                configured_write_relays: &self.settings.active_relays(),
                video_author_relays: video_author_relays.as_ref(),
                reply_to_author_relays: reply_to_author_relays.as_ref(),
                mentioned_authors_relays: &mentioned_refs,
                private_relays: &self.settings.active_private_relays(),
            },
        );
        let sending = self.dispatch_signed_action_to(
            session,
            key,
            req,
            write_relays,
            move |this, event, _| {
                this.community
                    .comment_drafts
                    .clear_draft_if_unchanged(&draft_key, &text);
                // A retry may succeed long after another video was opened.
                let open = this
                    .selected_video
                    .as_ref()
                    .map(|v| v.video_ref().canonical_key());
                if open != Some(video_ref.canonical_key()) {
                    return;
                }
                let replying_to = this.community.comment_reply_parent.as_ref();
                if replying_to.map(|(id, _)| id) == draft_key.parent_comment_id.as_ref() {
                    this.community.comment_reply_parent = None;
                }
                this.community.comment_events.push(event);
                let blocked = this
                    .community
                    .moderation_policy
                    .self_reported_illegal_pubkeys
                    .clone();
                let tree = build_comment_tree(
                    &video_ref,
                    &this.community.comment_events,
                    &this.community.mutes,
                    &blocked,
                );
                this.community.comments.tree = tree;
            },
            |this, outcome, cx| {
                if let Some(other) = outcome {
                    this.set_notice(format!("{other:?}"), cx);
                }
            },
            cx,
        );
        if sending {
            self.comment_emoji_category = None;
            self.blur_community_input(ActiveCommunityInput::Comment, cx);
        }
    }

    pub(crate) fn submit_live_chat(&mut self, cx: &mut Context<Self>) {
        if self.chat_in_flight() {
            return;
        }
        let Some(session) = self.account_session.clone() else {
            self.open_login_panel_for(Some(LoginReason::LiveChat), cx);
            return;
        };
        let stream_address = self.community.live_chat.stream_address.clone();
        if stream_address.is_empty() {
            return;
        }
        let ticket = self.session_state.current_ticket();
        let owner = session.user_pubkey.clone();
        let draft_key = crate::live::chat::LiveChatDraftKey {
            owner_pubkey: owner.clone(),
            stream_address: stream_address.clone(),
        };
        let text = self
            .community
            .live_chat_drafts
            .get_draft(&draft_key)
            .to_string();
        let Ok(unsigned) = build_live_chat_message(&stream_address, &text) else {
            return;
        };
        let req = unsigned.to_sign_request(&owner, ticket.generation);
        let key = format!("chat:{stream_address}");
        let sending = self.dispatch_signed_action(
            session,
            key,
            req,
            move |this, event, _| {
                this.community
                    .live_chat_drafts
                    .clear_draft_if_unchanged(&draft_key, &text);
                if this.community.live_chat.stream_address != stream_address {
                    return;
                }
                let sub_id = this.community.live_chat.subscription_id;
                let blocked = this
                    .community
                    .moderation_policy
                    .self_reported_illegal_pubkeys
                    .clone();
                this.community.live_chat.ingest_events(
                    sub_id,
                    &[event],
                    now_unix_secs(),
                    &this.community.mutes,
                    &blocked,
                );
                // Show the message just sent, even if the user had scrolled up.
                this.live_chat_jump = Some(super::ChatJump::Latest);
            },
            |this, outcome, cx| {
                if let Some(other) = outcome {
                    this.set_notice(format!("{other:?}"), cx);
                }
            },
            cx,
        );
        if sending {
            self.chat_emoji_category = None;
            self.blur_community_input(ActiveCommunityInput::LiveChat, cx);
        }
    }

    pub(crate) fn submit_report(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.community.report_dialog_target.clone() else {
            return;
        };
        let Some(session) = self.account_session.clone() else {
            self.community.report_dialog_target = None;
            self.open_login_panel_for(Some(LoginReason::Report), cx);
            return;
        };
        let ticket = self.session_state.current_ticket();
        let owner = session.user_pubkey.clone();
        let reason = self.community.report_dialog_reason;
        let Ok(unsigned) = build_report_event(&target, reason, "") else {
            return;
        };
        let req = unsigned.to_sign_request(&owner, ticket.generation);
        let write_relays = self.own_publish_relays(&[]);
        self.community.report_dialog_target = None;
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = sign_event_with_session(
                &session,
                req,
                &owner,
                ticket.generation,
                Duration::from_secs(20),
            )
            .await;
            let _ = tx.send(outcome);
        });
        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !this.session_state.is_current(&ticket) {
                    return;
                }
                if let SignOutcome::Signed { event, .. } = outcome {
                    let (ptx, prx) = oneshot::channel();
                    let ev_clone = event.clone();
                    this.runtime.spawn(async move {
                        let res = publish_event_per_relay(ev_clone, write_relays).await;
                        let _ = ptx.send(res);
                    });
                    cx.spawn(async move |this, cx| {
                        let Ok(results) = prx.await else {
                            return;
                        };
                        let _ = this.update(cx, |this, cx| {
                            if results
                                .iter()
                                .any(|(_, st)| matches!(st, RelayDeliveryState::Confirmed))
                            {
                                this.community.reports.apply_confirmed_report(&event);
                                this.community
                                    .moderation_policy
                                    .self_reported_illegal_pubkeys =
                                    this.community.reports.self_reported_illegal_pubkeys();
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn start_contact_import(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.session_state.scope.pubkey().map(str::to_string) else {
            self.open_login_panel_for(Some(LoginReason::Subscriptions), cx);
            return;
        };
        let ticket = self.session_state.current_ticket();
        let relays = self
            .session_state
            .relay_plan(&self.settings.relays)
            .read_relays;
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = fetch_kind3_events(owner, relays).await;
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
                let Some(owner) = this.session_state.scope.pubkey() else {
                    return;
                };
                if let Ok(events) = res {
                    let contacts = parse_kind3_contacts(owner, &events);
                    let mut preview = ContactImportPreview::new(&contacts, &this.community.follows);
                    let batch: Vec<(String, bool)> =
                        contacts.into_iter().map(|pk| (pk, true)).collect();
                    preview.apply_video_scan_batch(&batch);
                    this.community.contact_import = Some(preview);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn apply_contact_import(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = self.community.contact_import.take() else {
            return;
        };
        let Some(session) = self.account_session.clone() else {
            return;
        };
        let Ok(Some(unsigned)) = preview.build_import_update(&self.community.follows) else {
            cx.notify();
            return;
        };
        let ticket = self.session_state.current_ticket();
        let owner = session.user_pubkey.clone();
        let req = unsigned.to_sign_request(&owner, ticket.generation);
        let write_relays = self.own_publish_relays(&self.metadata_bootstrap_relays());
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = sign_event_with_session(
                &session,
                req,
                &owner,
                ticket.generation,
                Duration::from_secs(20),
            )
            .await;
            let _ = tx.send(outcome);
        });
        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !this.session_state.is_current(&ticket) {
                    return;
                }
                if let SignOutcome::Signed { event, .. } = outcome {
                    let (ptx, prx) = oneshot::channel();
                    let ev_clone = event.clone();
                    this.runtime.spawn(async move {
                        let res = publish_event_per_relay(ev_clone, write_relays).await;
                        let _ = ptx.send(res);
                    });
                    cx.spawn(async move |this, cx| {
                        let Ok(results) = prx.await else {
                            return;
                        };
                        let _ = this.update(cx, |this, cx| {
                            if results
                                .iter()
                                .any(|(_, st)| matches!(st, RelayDeliveryState::Confirmed))
                            {
                                apply_confirmed_follow_event(&mut this.community.follows, &event);
                                this.load_subscriptions_feed(cx);
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn retry_delivery_operation(&mut self, key: String, cx: &mut Context<Self>) {
        let Some((event, targets)) = self.community.delivery.prepare_retry(&key) else {
            return;
        };
        let (ptx, prx) = oneshot::channel();
        let sent = event.clone();
        self.runtime.spawn(async move {
            let res = publish_event_per_relay(event, targets).await;
            let _ = ptx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let Ok(results) = prx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                for (url, st) in results {
                    this.community.delivery.record_relay_result(&key, &url, st);
                }
                let id = sent.id.to_hex();
                let arrived = this
                    .community
                    .delivery
                    .get(&key)
                    .is_some_and(|op| op.event_id.as_ref() == Some(&id) && op.is_confirmed());
                if arrived && let Some(finish) = this.unfinished_deliveries.take(&key, &id) {
                    finish(this, sent, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
