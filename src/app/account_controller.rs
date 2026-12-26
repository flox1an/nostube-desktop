use crate::*;

impl NosTubeApp {
    pub(crate) fn restore_account_session(&mut self, cx: &mut Context<Self>) {
        let lang = self.settings.language;
        match keychain::load_session() {
            Ok(Some(json)) => match Nip46Session::from_json(&json) {
                Ok(session) => self.activate_session(session, false, cx),
                Err(err) => {
                    let _ = keychain::delete_session();
                    let detail = truncate_chars(&err.to_string(), 40);
                    self.set_notice(tf(lang, "notice.session_invalid", &[&detail]), cx);
                }
            },
            Ok(None) => {}
            Err(err) => {
                let detail = truncate_chars(&err.to_string(), 40);
                self.set_notice(tf(lang, "notice.keychain_error", &[&detail]), cx);
            }
        }
    }

    fn activate_session(&mut self, session: Nip46Session, persist: bool, cx: &mut Context<Self>) {
        let lang = self.settings.language;
        let mut notice = tr(lang, "notice.signed_in").to_string();
        if persist {
            let saved = session
                .to_json()
                .and_then(|json| keychain::save_session(&json));
            if let Err(err) = saved {
                let detail = truncate_chars(&err.to_string(), 36);
                notice = tf(lang, "notice.signed_in_not_saved", &[&detail]);
            }
        }
        let pubkey = session.user_pubkey.clone();
        self.session_state.activate_account(pubkey.clone());
        self.account_session = Some(session);
        self.account_signer_online = if persist { Some(true) } else { None };
        let reason = self.login_reason.take();
        self.login_panel_open = false;
        self.profile_panel_open = false;
        self.login_phase = LoginPhase::Idle;
        self.login_uri = None;
        self.login_qr = None;
        self.cancel_login_attempt();
        self.load_account_profile(pubkey.clone(), cx);
        self.load_wallet(&pubkey);
        self.on_community_account_activated(&pubkey, cx);
        // Restore input context after login without auto-publishing any action.
        match reason {
            Some(LoginReason::Comment) => {
                self.search_focused = false;
                self.community.active_input = community_ui::ActiveCommunityInput::Comment;
            }
            Some(LoginReason::LiveChat) => {
                self.search_focused = false;
                self.community.active_input = community_ui::ActiveCommunityInput::LiveChat;
            }
            Some(LoginReason::Reaction)
            | Some(LoginReason::Follow)
            | Some(LoginReason::Report)
            | Some(LoginReason::Subscriptions)
            | Some(LoginReason::Playlist)
            | None => {}
        }
        if !persist {
            self.check_signer_online(cx);
        }
        self.set_notice(notice, cx);
    }

    fn load_account_profile(&mut self, pubkey_hex: String, cx: &mut Context<Self>) {
        let ticket = self.session_state.current_ticket();
        let extra_relays = self
            .session_state
            .relay_plan(&self.settings.relays)
            .read_relays;
        let fetch_pubkey = pubkey_hex.clone();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let result = nostr_feed::fetch_profile_brief(&fetch_pubkey, &extra_relays).await;
            let _ = tx.send(result);
        });
        self._profile_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !this.session_state.is_current(&ticket)
                    || this
                        .account_session
                        .as_ref()
                        .map(|session| session.user_pubkey.as_str())
                        != Some(pubkey_hex.as_str())
                {
                    return;
                }
                if let Ok(profile) = result {
                    let nip05 = profile.nip05.clone();
                    let pk = profile.pubkey.clone();
                    this.remember_profile(Arc::new(profile));
                    if let Some(addr) = nip05 {
                        this.ensure_nip05_checked(addr, pk, cx);
                    }
                    cx.notify();
                }
            });
        }));
    }

    pub(crate) fn check_signer_online(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.account_session.clone() else {
            return;
        };
        self.account_signer_online = None;
        cx.notify();
        let pubkey = session.user_pubkey.clone();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let online = nip46::ping(&session, Duration::from_secs(8)).await.is_ok();
            let _ = tx.send(online);
        });
        self._ping_task = Some(cx.spawn(async move |this, cx| {
            let Ok(online) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this
                    .account_session
                    .as_ref()
                    .map(|session| session.user_pubkey.as_str())
                    == Some(pubkey.as_str())
                {
                    this.account_signer_online = Some(online);
                    cx.notify();
                }
            });
        }));
    }

    fn cancel_login_attempt(&mut self) {
        if let Some(cancel) = self.login_cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    fn open_login_panel(&mut self, cx: &mut Context<Self>) {
        self.open_login_panel_for(None, cx);
    }

    pub(crate) fn open_login_panel_for(
        &mut self,
        reason: Option<LoginReason>,
        cx: &mut Context<Self>,
    ) {
        self.profile_panel_open = false;
        self.login_reason = reason;
        self.login_details_open = false;
        self.login_panel_open = true;
        self.start_login_pairing(cx);
    }

    pub(crate) fn start_login_pairing(&mut self, cx: &mut Context<Self>) {
        self.cancel_login_attempt();
        self.login_generation = self.login_generation.wrapping_add(1);
        let generation = self.login_generation;
        self.login_uri = None;
        self.login_qr = None;
        self.login_phase = LoginPhase::Waiting;

        let relays = self.settings.active_relays();
        let attempt = match PairingAttempt::new(&relays) {
            Ok(attempt) => attempt,
            Err(err) => {
                self.login_phase = LoginPhase::Error(truncate_chars(&err.to_string(), 140));
                cx.notify();
                return;
            }
        };
        match nip46::qr_bgra(&attempt.uri, 260) {
            Ok((width, height, pixels)) => {
                self.login_qr = bgra_to_render_image(width, height, pixels);
            }
            Err(err) => {
                self.login_phase = LoginPhase::Error(truncate_chars(&err.to_string(), 140));
                cx.notify();
                return;
            }
        }
        self.login_uri = Some(attempt.uri.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        self.login_cancel = Some(cancel.clone());
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let result =
                nip46::wait_for_connection(attempt, cancel, Duration::from_secs(180)).await;
            let _ = tx.send(result);
        });
        self._login_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.login_generation != generation || !this.login_panel_open {
                    return;
                }
                match result {
                    Ok(session) => this.activate_session(session, true, cx),
                    Err(err) => {
                        let message = err.to_string();
                        let lower = message.to_ascii_lowercase();
                        if lower.contains("cancelled") {
                            return;
                        }
                        this.login_phase = if lower.contains("timed out") {
                            LoginPhase::Expired
                        } else {
                            LoginPhase::Error(truncate_chars(&message, 140))
                        };
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    pub(crate) fn close_login_panel(&mut self, cx: &mut Context<Self>) {
        self.cancel_login_attempt();
        self.login_generation = self.login_generation.wrapping_add(1);
        self.login_panel_open = false;
        self.login_reason = None;
        self.login_details_open = false;
        self.login_phase = LoginPhase::Idle;
        self.login_uri = None;
        self.login_qr = None;
        cx.notify();
    }

    pub(crate) fn open_account_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_update_dialog(cx);
        if self.account_session.is_none() {
            self.open_login_panel(cx);
            return;
        }
        self.login_panel_open = false;
        self.cancel_login_attempt();
        self.profile_panel_open = true;
        self.note_user_activity();
        cx.notify();
        if self.account_signer_online.is_none() {
            self.check_signer_online(cx);
        }
        let _ = window;
    }

    pub(crate) fn close_account_overlays(&mut self, cx: &mut Context<Self>) {
        if self.login_panel_open {
            self.close_login_panel(cx);
        }
        if self.profile_panel_open {
            self.profile_panel_open = false;
            cx.notify();
        }
    }

    pub(crate) fn copy_text_to_clipboard(
        &mut self,
        text: String,
        notice: &str,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.set_notice(notice, cx);
    }

    pub(crate) fn copy_login_uri(&mut self, cx: &mut Context<Self>) {
        let Some(uri) = self.login_uri.clone() else {
            return;
        };
        let lang = self.settings.language;
        self.copy_text_to_clipboard(uri, tr(lang, "notice.login_link_copied"), cx);
    }

    pub(crate) fn copy_account_npub(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.account_session.as_ref() else {
            return;
        };
        let npub = Nip46PublicKey::parse(&session.user_pubkey)
            .ok()
            .and_then(|pk| pk.to_bech32().ok())
            .unwrap_or_else(|| session.user_pubkey.clone());
        let lang = self.settings.language;
        self.copy_text_to_clipboard(npub, tr(lang, "notice.npub_copied"), cx);
    }

    pub(crate) fn logout_account(&mut self, cx: &mut Context<Self>) {
        let lang = self.settings.language;
        if let Some(session) = self.account_session.clone() {
            if !self.disconnect_wallet(cx) {
                return;
            }
            if let Err(err) = keychain::delete_session() {
                let detail = truncate_chars(&err.to_string(), 36);
                self.set_notice(tf(lang, "notice.keychain_delete_failed", &[&detail]), cx);
                return;
            }
            self.account_session = None;
            self.session_state.logout();
            self.zaps.dialog = None;
            self.on_community_logout();
            self.leave_account_views();
            self.update_sync();
            self.read_local_comments(cx);
            self.runtime.spawn(async move {
                let _ = nip46::logout(&session, Duration::from_secs(3)).await;
            });
        }
        self.account_signer_online = None;
        self.profile_panel_open = false;
        self.login_panel_open = false;
        self.login_reason = None;
        self.login_details_open = false;
        self.login_phase = LoginPhase::Idle;
        self.login_uri = None;
        self.login_qr = None;
        self.cancel_login_attempt();
        self.set_notice(tr(lang, "notice.signed_out"), cx);
    }
}
