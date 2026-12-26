//! Outbox/Inbox NIP-65 sync, author relay cache resolution, and private mute list sync.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::Context;
use tokio::sync::oneshot;

use crate::NosTubeApp;
use crate::community::delivery::RelayDeliveryState;
use crate::community::outbox::{
    self, AuthorRelayList, DEFAULT_ZAP_RELAYS, METADATA_RELAYS, UnsignedRelayList,
    nip65_publish_relays, parse_nip65_relay_configs,
};
use crate::community::session::RelayTarget;
use crate::community_ui::{
    fetch_mute_list_events, fetch_nip65_relay_lists, publish_event_per_relay,
};
use crate::nip46::{SignOutcome, sign_event_with_session};

fn metadata_relays() -> Vec<String> {
    METADATA_RELAYS.iter().map(|s| (*s).to_string()).collect()
}

fn default_zap_relays() -> Vec<String> {
    DEFAULT_ZAP_RELAYS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

fn newest_events_by_author<'a>(
    events: &'a [nostr_sdk::prelude::Event],
) -> HashMap<String, &'a nostr_sdk::prelude::Event> {
    let mut best: HashMap<String, &'a nostr_sdk::prelude::Event> = HashMap::new();
    for event in events {
        if event.kind.as_u16() != outbox::KIND_RELAY_LIST {
            continue;
        }
        let author = event.pubkey.to_hex().to_ascii_lowercase();
        let replace = best.get(&author).is_none_or(|cur| {
            event.created_at > cur.created_at
                || (event.created_at == cur.created_at && event.id > cur.id)
        });
        if replace {
            best.insert(author, event);
        }
    }
    best
}

impl NosTubeApp {
    pub(crate) fn cached_author_relays(&self, pubkey: &str) -> Option<AuthorRelayList> {
        self.community
            .author_relays
            .get_fresh(pubkey, Instant::now())
            .cloned()
    }

    pub(crate) fn own_publish_relays(&self, extra_relays: &[String]) -> Vec<String> {
        let own_outbox = self.session_state.own_outbox_relays();
        let cfg_write = self.settings.active_relays();
        let private = self.settings.active_private_relays();
        outbox::own_publish_relays(&own_outbox, &cfg_write, &private, extra_relays)
    }

    pub(crate) fn private_list_relays(&self) -> Vec<String> {
        let private = self.settings.active_private_relays();
        let own_outbox = self.session_state.own_outbox_relays();
        let own_inbox = self.session_state.own_inbox_relays();
        let cfg = self.settings.active_relays();
        outbox::private_list_relays(&private, &own_outbox, &own_inbox, &cfg, &metadata_relays())
    }

    pub(crate) fn metadata_bootstrap_relays(&self) -> Vec<String> {
        metadata_relays()
    }

    pub(crate) fn default_zap_relays(&self) -> Vec<String> {
        default_zap_relays()
    }

    /// Syncs the signed-in user's own NIP-65 `kind 10002` list from
    /// Video Feed Relays + Metadata relays without mutating `settings.relays`.
    pub(crate) fn sync_own_nip65(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.session_state.scope.pubkey().map(str::to_string) else {
            return;
        };
        let ticket = self.session_state.current_ticket();
        let mut relays = self.settings.active_relays();
        for meta in METADATA_RELAYS {
            if !relays.iter().any(|r| r.trim_end_matches('/') == *meta) {
                relays.push((*meta).to_string());
            }
        }
        let pk = owner.clone();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = fetch_nip65_relay_lists(vec![pk], relays).await;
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
                match res {
                    Ok(events) => {
                        let newest = newest_events_by_author(&events);
                        let targets = newest
                            .get(&owner.to_ascii_lowercase())
                            .map(|ev| parse_nip65_relay_configs(ev))
                            .unwrap_or_default();
                        this.community.author_relays.insert(
                            AuthorRelayList::from_targets(owner.clone(), &targets),
                            Instant::now(),
                        );
                        this.session_state.apply_nip65_result(&ticket, Ok(targets));
                        this.update_sync();
                    }
                    Err(err) => {
                        this.session_state.apply_nip65_result(&ticket, Err(err));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Batch-resolves `kind 10002` relay lists for `pubkeys` with a 30-minute TTL
    /// and in-flight deduplication so concurrent lookups share one query.
    pub(crate) fn resolve_author_relays(&mut self, pubkeys: Vec<String>, cx: &mut Context<Self>) {
        let now = Instant::now();
        let missing = self.community.author_relays.claim_missing(&pubkeys, now);
        if missing.is_empty() {
            return;
        }
        let mut relays = self.settings.active_relays();
        for meta in METADATA_RELAYS {
            if !relays.iter().any(|r| r.trim_end_matches('/') == *meta) {
                relays.push((*meta).to_string());
            }
        }
        let requested = missing.clone();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = fetch_nip65_relay_lists(missing, relays).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let now = Instant::now();
                match res {
                    Ok(events) => {
                        let newest = newest_events_by_author(&events);
                        for pk in &requested {
                            let list = newest
                                .get(&pk.to_ascii_lowercase())
                                .map(|ev| AuthorRelayList::from_event(ev))
                                .unwrap_or_else(|| AuthorRelayList::from_targets(pk.clone(), &[]));
                            this.community.author_relays.insert(list, now);
                        }
                        cx.notify();
                    }
                    Err(_) => {
                        this.community.author_relays.release_in_flight(&requested);
                    }
                }
            });
        })
        .detach();
    }

    /// Syncs the signed-in user's NIP-51 `kind 10000` mute list using Private Relays first.
    /// Triggered on sign-in and immediately after adding a Private Relay in Settings.
    pub(crate) fn sync_private_mute_list(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.session_state.scope.pubkey().map(str::to_string) else {
            return;
        };
        let ticket = self.session_state.current_ticket();
        let relays = self.private_list_relays();
        let pk = owner.clone();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = fetch_mute_list_events(pk, relays).await;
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
                if let Ok(events) = res
                    && !events.is_empty()
                {
                    this.community.mutes.apply_account_events(&owner, &events);
                    this.decrypt_private_mutes(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Signs and publishes an updated NIP-65 `kind 10002` relay list to both previous
    /// and new Outbox & Inbox relays, configured write relays, private backups, and
    /// metadata relays. Private relays are NEVER included in the published `r` tags.
    pub(crate) fn publish_nip65_relay_list(
        &mut self,
        draft: Vec<RelayTarget>,
        on_done: impl FnOnce(Result<(), String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.account_session.clone() else {
            on_done(Err("not_signed_in".to_string()), cx);
            return;
        };
        let ticket = self.session_state.current_ticket();
        let owner = session.user_pubkey.clone();
        let unsigned = UnsignedRelayList::from_targets(&draft);
        if unsigned.tags.is_empty() {
            on_done(Err("empty_relay_list".to_string()), cx);
            return;
        }
        let previous = self.session_state.nip65_relays.clone();
        let clean_draft = draft
            .into_iter()
            .filter_map(|t| {
                outbox::normalize_relay_url(&t.url, false)
                    .filter(|_| t.read || t.write)
                    .map(|url| RelayTarget {
                        url,
                        read: t.read,
                        write: t.write,
                    })
            })
            .collect::<Vec<_>>();
        let publish_targets = nip65_publish_relays(
            &clean_draft,
            &previous,
            &self.settings.active_relays(),
            &self.settings.active_private_relays(),
            &metadata_relays(),
        );
        let req = unsigned.to_sign_request(&owner, ticket.generation);
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = sign_event_with_session(
                &session,
                req,
                &owner,
                ticket.generation,
                Duration::from_secs(30),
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
                    on_done(Err("account_changed".to_string()), cx);
                    return;
                }
                match outcome {
                    SignOutcome::Signed { event, .. } => {
                        let confirmed_targets = parse_nip65_relay_configs(&event);
                        let (ptx, prx) = oneshot::channel();
                        let targets = publish_targets.clone();
                        this.runtime.spawn(async move {
                            let res = publish_event_per_relay(event, targets).await;
                            let _ = ptx.send(res);
                        });
                        cx.spawn(async move |this, cx| {
                            let Ok(results) = prx.await else {
                                return;
                            };
                            let _ = this.update(cx, |this, cx| {
                                if !this.session_state.is_current(&ticket) {
                                    on_done(Err("account_changed".to_string()), cx);
                                    return;
                                }
                                let any_ok = results
                                    .iter()
                                    .any(|(_, s)| matches!(s, RelayDeliveryState::Confirmed));
                                if any_ok {
                                    if let Some(pk) =
                                        this.session_state.scope.pubkey().map(str::to_string)
                                    {
                                        this.community.author_relays.insert(
                                            AuthorRelayList::from_targets(pk, &confirmed_targets),
                                            Instant::now(),
                                        );
                                    }
                                    this.session_state
                                        .apply_nip65_result(&ticket, Ok(confirmed_targets));
                                    this.update_sync();
                                    on_done(Ok(()), cx);
                                } else {
                                    on_done(Err("relay_unconfirmed".to_string()), cx);
                                }
                                cx.notify();
                            });
                        })
                        .detach();
                    }
                    other => {
                        on_done(Err(format!("{other:?}")), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Publishes an updated NIP-51 `kind 10000` mute list after a local mute/unmute
    /// when signed in. If unmuting a privately muted author, re-encrypts the remaining
    /// private tags with NIP-44 v2 (or clears `content` when empty).
    pub(crate) fn publish_mute_list_change(
        &mut self,
        target_pubkey: String,
        mute: bool,
        private_update: Option<(Vec<Vec<String>>, String)>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.account_session.clone() else {
            return;
        };
        let ticket = self.session_state.current_ticket();
        let owner = session.user_pubkey.clone();
        let relays = self.private_list_relays();
        let mutes_snapshot = self.community.mutes.clone();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let mut applied_cipher: Option<String> = None;
            let new_content = if !mute && let Some((ref _remaining, ref plaintext)) = private_update
            {
                if plaintext.is_empty() {
                    applied_cipher = None;
                    Some(String::new())
                } else {
                    match crate::nip46::encrypt_own_content(
                        &session,
                        plaintext,
                        Duration::from_secs(20),
                    )
                    .await
                    {
                        Ok(cipher) => {
                            applied_cipher = Some(cipher.clone());
                            Some(cipher)
                        }
                        Err(err) => {
                            let _ = tx.send(Err((
                                format!("encrypt failed: {err}"),
                                None::<(Vec<Vec<String>>, Option<String>)>,
                            )));
                            return;
                        }
                    }
                }
            } else {
                None
            };

            let unsigned = match mutes_snapshot.build_mute_list_update_with_content(
                &target_pubkey,
                mute,
                new_content,
            ) {
                Ok(u) => u,
                Err(err) => {
                    let _ = tx.send(Err((err.to_string(), None)));
                    return;
                }
            };
            let req = crate::nip46::SignRequest {
                action: crate::nip46::CommunityAction::MuteList,
                expected_author_pubkey: owner.clone(),
                unsigned_kind: unsigned.kind,
                unsigned_content: unsigned.content,
                unsigned_tags: unsigned.tags,
                session_generation: ticket.generation,
            };
            let outcome = sign_event_with_session(
                &session,
                req,
                &owner,
                ticket.generation,
                Duration::from_secs(20),
            )
            .await;
            match outcome {
                SignOutcome::Signed { event, .. } => {
                    let results = publish_event_per_relay(event.clone(), relays).await;
                    let any_ok = results
                        .iter()
                        .any(|(_, s)| matches!(s, RelayDeliveryState::Confirmed));
                    let updated_private = private_update.map(|(tags, _)| (tags, applied_cipher));
                    if any_ok {
                        let _ = tx.send(Ok((event, updated_private)));
                    } else {
                        let _ = tx.send(Err(("relay_unconfirmed".to_string(), updated_private)));
                    }
                }
                other => {
                    let _ = tx.send(Err((format!("{other:?}"), None)));
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !this.session_state.is_current(&ticket) {
                    return;
                }
                match result {
                    Ok((event, updated_private)) => {
                        if let Some((tags, cipher)) = updated_private {
                            this.community.mutes.apply_private_tags(tags, cipher);
                        }
                        if let Some(owner) = this.session_state.scope.pubkey().map(str::to_string) {
                            this.community.mutes.apply_account_events(&owner, &[event]);
                        }
                    }
                    Err((reason, _)) => {
                        this.community.mutes.mark_sync_failed(reason);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
