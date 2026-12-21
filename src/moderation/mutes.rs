#![allow(dead_code)]

use std::collections::HashSet;

use anyhow::{Context, Result};
use nostr_sdk::prelude::Event;

use crate::moderation::policy::ModerationSurface;

/// NIP-51 mute list event kind.
pub const KIND_MUTE_LIST: u16 = 10000;

/// Sync state for the active mute list scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MuteSyncState {
    LocalOnly,
    Synced,
    PendingSync,
    SyncFailed { reason: String },
}

/// One muted author entry for Settings UI display and unmuting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MuteEntry {
    pub pubkey: String,
    pub sync_state: MuteSyncState,
}

/// Unsigned NIP-51 kind 10000 payload ready for remote signing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsignedMuteList {
    pub kind: u16,
    pub tags: Vec<Vec<String>>,
    pub content: String,
}

/// Manages muted pubkeys with strict separation between the local-only guest
/// list and the active account's NIP-51 kind 10000 list.
#[derive(Clone, Debug)]
pub struct MuteListState {
    owner_pubkey: Option<String>,
    guest_muted_pubkeys: HashSet<String>,
    account_muted_pubkeys: HashSet<String>,
    /// Decrypted private entries of `raw_event` (NIP-51 encrypted `content`). Kept apart
    /// from the public `p` tags so updates never publish them.
    private_muted_pubkeys: HashSet<String>,
    /// Ciphertext `private_muted_pubkeys` was decrypted from. Updates republish the same
    /// ciphertext under a new event id, so this (not the id) decides whether to decrypt.
    private_source: Option<String>,
    raw_event: Option<Event>,
    sync_state: MuteSyncState,
}

impl Default for MuteListState {
    fn default() -> Self {
        Self::guest()
    }
}

fn normalize_pubkey(pubkey: &str) -> String {
    pubkey.trim().to_ascii_lowercase()
}

impl MuteListState {
    /// Creates an empty guest-scoped mute list (never published).
    pub fn guest() -> Self {
        Self {
            owner_pubkey: None,
            guest_muted_pubkeys: HashSet::new(),
            account_muted_pubkeys: HashSet::new(),
            private_muted_pubkeys: HashSet::new(),
            private_source: None,
            raw_event: None,
            sync_state: MuteSyncState::LocalOnly,
        }
    }

    /// Switches the active scope to `pubkey`, clearing any previous account
    /// state WITHOUT merging or auto-publishing guest mutes.
    pub fn switch_to_account(&mut self, pubkey: impl Into<String>) {
        let normalized = normalize_pubkey(&pubkey.into());
        if normalized.is_empty() {
            self.logout();
            return;
        }
        self.owner_pubkey = Some(normalized);
        self.account_muted_pubkeys.clear();
        self.private_muted_pubkeys.clear();
        self.private_source = None;
        self.raw_event = None;
        self.sync_state = MuteSyncState::LocalOnly;
    }

    /// Returns to the guest scope while preserving `guest_muted_pubkeys`.
    pub fn logout(&mut self) {
        self.owner_pubkey = None;
        self.account_muted_pubkeys.clear();
        self.private_muted_pubkeys.clear();
        self.private_source = None;
        self.raw_event = None;
        self.sync_state = MuteSyncState::LocalOnly;
    }

    /// Returns the active account pubkey, or `None` in guest mode.
    pub fn owner_pubkey(&self) -> Option<&str> {
        self.owner_pubkey.as_deref()
    }

    /// Returns the current sync state for the active scope.
    pub fn sync_state(&self) -> &MuteSyncState {
        if self.owner_pubkey.is_none() {
            &MuteSyncState::LocalOnly
        } else {
            &self.sync_state
        }
    }

    /// Returns the latest raw kind 10000 event for the active account, if any.
    pub fn raw_event(&self) -> Option<&Event> {
        self.raw_event.as_ref()
    }

    /// Mutes `pubkey` locally in the active scope.
    /// Marks the state `LocalOnly` in guest mode and `PendingSync` for accounts.
    pub fn mute_local(&mut self, pubkey: &str) -> bool {
        let normalized = normalize_pubkey(pubkey);
        if normalized.is_empty() {
            return false;
        }
        if self.owner_pubkey.is_some() {
            let inserted = self.account_muted_pubkeys.insert(normalized);
            if inserted {
                self.sync_state = MuteSyncState::PendingSync;
            }
            inserted
        } else {
            self.sync_state = MuteSyncState::LocalOnly;
            self.guest_muted_pubkeys.insert(normalized)
        }
    }

    /// Unmutes `pubkey` locally in the active scope.
    /// Marks the state `LocalOnly` in guest mode and `PendingSync` for accounts.
    pub fn unmute_local(&mut self, pubkey: &str) -> bool {
        let normalized = normalize_pubkey(pubkey);
        if normalized.is_empty() {
            return false;
        }
        if self.owner_pubkey.is_some() {
            let removed = self.account_muted_pubkeys.remove(&normalized);
            if removed {
                self.sync_state = MuteSyncState::PendingSync;
            }
            removed
        } else {
            self.sync_state = MuteSyncState::LocalOnly;
            self.guest_muted_pubkeys.remove(&normalized)
        }
    }

    /// Returns `true` if `pubkey` is muted in the active scope.
    pub fn is_muted(&self, pubkey: &str) -> bool {
        let normalized = normalize_pubkey(pubkey);
        if normalized.is_empty() {
            return false;
        }
        self.active_set().contains(&normalized)
            || (self.owner_pubkey.is_some() && self.private_muted_pubkeys.contains(&normalized))
    }

    /// The encrypted private part of the account's mute list, when there is one that
    /// has not been decrypted yet.
    pub fn encrypted_private_part(&self) -> Option<String> {
        self.owner_pubkey.as_ref()?;
        let content = self.raw_event.as_ref()?.content.trim();
        (!content.is_empty() && self.private_source.as_deref() != Some(content))
            .then(|| content.to_string())
    }

    /// Applies the decrypted private part (a JSON tag array like `[["p","<hex>"], ...]`)
    /// of `ciphertext`. Ignored when the list's ciphertext changed meanwhile. Returns how
    /// many private pubkeys were applied.
    pub fn apply_private_part(&mut self, ciphertext: &str, plaintext: &str) -> usize {
        let current = self.raw_event.as_ref().map(|e| e.content.trim());
        if self.owner_pubkey.is_none() || current != Some(ciphertext) {
            return 0;
        }
        let Ok(tags) = serde_json::from_str::<Vec<Vec<String>>>(plaintext) else {
            return 0;
        };
        self.private_muted_pubkeys = tags
            .iter()
            .filter(|tag| tag.first().map(String::as_str) == Some("p"))
            .filter_map(|tag| tag.get(1))
            .map(|pk| normalize_pubkey(pk))
            .filter(|pk| !pk.is_empty())
            .collect();
        self.private_source = Some(ciphertext.to_string());
        self.private_muted_pubkeys.len()
    }

    /// Returns whether content by `pubkey` should be hidden on `surface`.
    /// Deliberately opened profiles remain accessible unless hard-blocked by
    /// `ModerationPolicy`.
    pub fn is_hidden_in_surface(&self, pubkey: &str, surface: ModerationSurface) -> bool {
        if matches!(surface, ModerationSurface::Profile) {
            return false;
        }
        self.is_muted(pubkey)
    }

    /// Sorted list of muted entries in the active scope for Settings UI.
    pub fn entries(&self) -> Vec<MuteEntry> {
        let state = self.sync_state().clone();
        let mut pubkeys: Vec<String> = self.active_set().iter().cloned().collect();
        pubkeys.sort();
        pubkeys
            .into_iter()
            .map(|pubkey| MuteEntry {
                pubkey,
                sync_state: state.clone(),
            })
            .collect()
    }

    /// Applies relay events for `owner_pubkey`, selecting the newest kind 10000
    /// authored by that pubkey, preserving `raw_event` (encrypted `content` and
    /// non-`p` tags verbatim), normalizing public `p` tags to lowercase hex, and
    /// marking the state `Synced`.
    pub fn apply_account_events(&mut self, owner_pubkey: &str, events: &[Event]) {
        let normalized_owner = normalize_pubkey(owner_pubkey);
        if normalized_owner.is_empty() {
            return;
        }

        let newest = events
            .iter()
            .filter(|event| event.kind.as_u16() == KIND_MUTE_LIST)
            .filter(|event| {
                event
                    .pubkey
                    .to_hex()
                    .eq_ignore_ascii_case(&normalized_owner)
            })
            .max_by(|a, b| {
                a.created_at
                    .cmp(&b.created_at)
                    .then_with(|| a.id.cmp(&b.id))
            });

        let Some(event) = newest else {
            return;
        };

        let mut muted = HashSet::new();
        for tag in event.tags.iter() {
            let slice = tag.as_slice();
            if slice.first().map(String::as_str) == Some("p") {
                if let Some(pk) = slice.get(1) {
                    let normalized = normalize_pubkey(pk);
                    if !normalized.is_empty() {
                        muted.insert(normalized);
                    }
                }
            }
        }

        if self.private_source.as_deref() != Some(event.content.trim()) {
            self.private_muted_pubkeys.clear();
            self.private_source = None;
        }
        self.owner_pubkey = Some(normalized_owner);
        self.account_muted_pubkeys = muted;
        self.raw_event = Some(event.clone());
        self.sync_state = MuteSyncState::Synced;
    }

    /// Builds an unsigned NIP-51 kind 10000 update for adding/removing
    /// `target_pubkey` while preserving ALL non-`p` tags and encrypted
    /// `content` verbatim. Refuses in guest mode.
    pub fn build_mute_list_update(
        &self,
        target_pubkey: &str,
        mute: bool,
    ) -> std::result::Result<UnsignedMuteList, &'static str> {
        if self.owner_pubkey.is_none() {
            return Err("guest mute list is local only and cannot be published");
        }

        let target = normalize_pubkey(target_pubkey);
        if target.is_empty() {
            return Err("target pubkey must not be empty");
        }

        let content = self
            .raw_event
            .as_ref()
            .map(|event| event.content.clone())
            .unwrap_or_default();

        let mut tags: Vec<Vec<String>> = Vec::new();
        let mut target_present = false;

        if let Some(event) = &self.raw_event {
            for tag in event.tags.iter() {
                let raw_tag = tag.as_slice().to_vec();
                if raw_tag.first().map(String::as_str) == Some("p") {
                    if let Some(pk) = raw_tag.get(1) {
                        if normalize_pubkey(pk) == target {
                            if mute && !target_present {
                                tags.push(raw_tag);
                                target_present = true;
                            }
                            continue;
                        }
                    }
                }
                tags.push(raw_tag);
            }
        }

        if mute && !target_present {
            tags.push(vec!["p".to_string(), target]);
        }

        Ok(UnsignedMuteList {
            kind: KIND_MUTE_LIST,
            tags,
            content,
        })
    }

    /// Marks the active account mute list as failed to sync so the UI clearly
    /// indicates the change is local only until retried.
    pub fn mark_sync_failed(&mut self, reason: impl Into<String>) {
        self.sync_state = MuteSyncState::SyncFailed {
            reason: reason.into(),
        };
    }

    /// Serializes guest mutes to a deterministic JSON array for restart
    /// persistence.
    pub fn serialize_guest_mutes(&self) -> Result<String> {
        let mut pubkeys: Vec<&String> = self.guest_muted_pubkeys.iter().collect();
        pubkeys.sort();
        serde_json::to_string(&pubkeys).context("failed to serialize guest mutes")
    }

    /// Restores guest mutes from a JSON array without touching account state.
    pub fn load_guest_mutes(&mut self, json: &str) -> Result<()> {
        let raw: Vec<String> = serde_json::from_str(json).context("failed to parse guest mutes")?;
        self.guest_muted_pubkeys = raw
            .into_iter()
            .map(|pk| normalize_pubkey(&pk))
            .filter(|pk| !pk.is_empty())
            .collect();
        Ok(())
    }

    fn active_set(&self) -> &HashSet<String> {
        if self.owner_pubkey.is_some() {
            &self.account_muted_pubkeys
        } else {
            &self.guest_muted_pubkeys
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{Event, EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};

    fn signed_mute_event(keys: &Keys, created_at: u64, tags: Vec<Tag>, content: &str) -> Event {
        EventBuilder::new(Kind::from_u16(KIND_MUTE_LIST), content)
            .tags(tags)
            .custom_created_at(Timestamp::from(created_at))
            .finalize(keys)
            .expect("sign mute list event")
    }

    fn p_tag(pubkey: &str) -> Tag {
        Tag::parse(["p", pubkey]).expect("parse p tag")
    }

    #[test]
    fn muted_author_hidden_on_discovery_surfaces_but_visible_on_profile() {
        let mut state = MuteListState::guest();
        assert!(state.mute_local("AbCdEf01"));
        assert!(state.is_muted("abcdef01"));
        assert!(state.is_muted("ABCDEF01"));

        for surface in [
            ModerationSurface::Feed,
            ModerationSurface::Search,
            ModerationSurface::Subscriptions,
            ModerationSurface::Autoplay,
            ModerationSurface::Queue,
            ModerationSurface::Playlist,
        ] {
            assert!(
                state.is_hidden_in_surface("abcdef01", surface),
                "expected muted author hidden on {surface:?}"
            );
        }

        // Deliberately opened profile remains accessible.
        assert!(!state.is_hidden_in_surface("abcdef01", ModerationSurface::Profile));
    }

    #[test]
    fn guest_list_is_isolated_from_account_switch_and_never_published() {
        let mut state = MuteListState::guest();
        state.mute_local("guest-muted-author");
        assert!(state.build_mute_list_update("someone", true).is_err());

        let account_a = Keys::generate().public_key().to_hex();
        let account_b = Keys::generate().public_key().to_hex();

        state.switch_to_account(&account_a);
        assert!(!state.is_muted("guest-muted-author"));
        assert!(state.entries().is_empty());

        let update = state
            .build_mute_list_update("account-target", true)
            .expect("account can build update");
        assert_eq!(update.kind, KIND_MUTE_LIST);
        assert_eq!(
            update.tags,
            vec![vec!["p".to_string(), "account-target".to_string()]]
        );
        // Guest mute must not leak into the published account list.
        assert!(
            !update
                .tags
                .iter()
                .any(|t| t.get(1).map(String::as_str) == Some("guest-muted-author"))
        );

        state.mute_local("account-a-only");
        state.switch_to_account(&account_b);
        assert!(!state.is_muted("account-a-only"));
        assert!(!state.is_muted("guest-muted-author"));

        state.logout();
        assert!(state.is_muted("guest-muted-author"));
        assert!(!state.is_muted("account-a-only"));
        assert_eq!(state.sync_state(), &MuteSyncState::LocalOnly);
    }

    #[test]
    fn guest_mutes_survive_restart_round_trip() {
        let mut state = MuteListState::guest();
        state.mute_local("CCCC");
        state.mute_local("aaaa");
        state.mute_local("BBBB");

        let json = state
            .serialize_guest_mutes()
            .expect("serialize guest mutes");

        let mut restored = MuteListState::guest();
        restored
            .load_guest_mutes(&json)
            .expect("deserialize guest mutes");

        assert!(restored.is_muted("aaaa"));
        assert!(restored.is_muted("bbbb"));
        assert!(restored.is_muted("cccc"));
        assert_eq!(
            restored.entries(),
            vec![
                MuteEntry {
                    pubkey: "aaaa".to_string(),
                    sync_state: MuteSyncState::LocalOnly,
                },
                MuteEntry {
                    pubkey: "bbbb".to_string(),
                    sync_state: MuteSyncState::LocalOnly,
                },
                MuteEntry {
                    pubkey: "cccc".to_string(),
                    sync_state: MuteSyncState::LocalOnly,
                },
            ]
        );
    }

    #[test]
    fn unmuting_removes_author_and_rebuilds_tags() {
        let owner = Keys::generate();
        let owner_hex = owner.public_key().to_hex();
        let target_a = Keys::generate().public_key().to_hex();
        let target_b = Keys::generate().public_key().to_hex();

        let event = signed_mute_event(
            &owner,
            1_700_000_010,
            vec![p_tag(&target_a.to_ascii_uppercase()), p_tag(&target_b)],
            "",
        );

        let mut state = MuteListState::guest();
        state.switch_to_account(&owner_hex);
        state.apply_account_events(&owner_hex, &[event]);
        assert!(state.is_muted(&target_a));
        assert!(state.is_muted(&target_b));
        assert_eq!(state.sync_state(), &MuteSyncState::Synced);

        assert!(state.unmute_local(&target_a));
        assert!(!state.is_muted(&target_a));
        assert!(state.is_muted(&target_b));
        assert_eq!(state.sync_state(), &MuteSyncState::PendingSync);

        let update = state
            .build_mute_list_update(&target_a, false)
            .expect("rebuild mute list");
        assert_eq!(update.tags, vec![vec!["p".to_string(), target_b]]);
    }

    #[test]
    fn private_entries_mute_but_are_never_published() {
        let keys = Keys::generate();
        let owner = keys.public_key().to_hex();
        let public = "aa".repeat(32);
        let private = "bb".repeat(32);
        let event = signed_mute_event(
            &keys,
            100,
            vec![Tag::parse(["p", public.as_str()]).unwrap()],
            "nip44-ciphertext",
        );
        let mut state = MuteListState::guest();
        state.apply_account_events(&owner, std::slice::from_ref(&event));
        let content = state.encrypted_private_part().expect("private part");
        assert_eq!(content, "nip44-ciphertext");
        assert!(!state.is_muted(&private));
        let json = format!(r#"[["p","{}"],["t","spam"]]"#, private.to_uppercase());
        assert_eq!(state.apply_private_part(&content, &json), 1);
        assert_eq!(state.encrypted_private_part(), None, "already decrypted");
        assert!(state.is_muted(&private));
        assert!(state.is_muted(&public));
        // A stale decryption of another ciphertext is ignored.
        assert_eq!(state.apply_private_part("old-ciphertext", &json), 0);
        // A republished list with the same ciphertext keeps the private entries.
        let republished = signed_mute_event(&keys, 200, Vec::new(), "nip44-ciphertext");
        state.apply_account_events(&owner, std::slice::from_ref(&republished));
        assert!(state.is_muted(&private));
        assert!(!state.is_muted(&public));
        state.apply_account_events(&owner, std::slice::from_ref(&event));
        // Updates carry only public p tags; the ciphertext stays as it was.
        let update = state
            .build_mute_list_update(&"cc".repeat(32), true)
            .expect("update");
        assert!(!update.tags.iter().flatten().any(|v| v == &private));
        assert_eq!(update.content, "nip44-ciphertext");
        state.logout();
        assert!(!state.is_muted(&private));
        // Logging back in needs (and allows) a fresh decryption.
        state.apply_account_events(&owner, std::slice::from_ref(&event));
        assert_eq!(
            state.encrypted_private_part().as_deref(),
            Some("nip44-ciphertext")
        );
    }

    #[test]
    fn preserves_foreign_tags_and_encrypted_content_and_picks_newest() {
        let owner = Keys::generate();
        let other = Keys::generate();
        let owner_hex = owner.public_key().to_hex();
        let existing_p = Keys::generate().public_key().to_hex();
        let new_p = Keys::generate().public_key().to_hex();
        let encrypted = "nip44:opaque-ciphertext-payload==";

        let older = signed_mute_event(&owner, 1_700_000_001, vec![p_tag(&existing_p)], "old");
        let newer = signed_mute_event(
            &owner,
            1_700_000_050,
            vec![
                p_tag(&existing_p),
                Tag::parse(["word", "spam"]).expect("word tag"),
                Tag::parse(["t", "crypto"]).expect("t tag"),
                Tag::parse(["e", "deadbeef"]).expect("e tag"),
            ],
            encrypted,
        );
        let foreign_owner =
            signed_mute_event(&other, 1_700_000_999, vec![p_tag(&new_p)], "not-ours");

        let mut state = MuteListState::guest();
        state.switch_to_account(&owner_hex);
        state.apply_account_events(&owner_hex, &[older, newer, foreign_owner]);

        assert!(state.is_muted(&existing_p));
        assert!(!state.is_muted(&new_p));
        assert_eq!(
            state.raw_event().map(|e| e.content.as_str()),
            Some(encrypted)
        );

        let update = state
            .build_mute_list_update(&new_p, true)
            .expect("build update preserving foreign fields");
        assert_eq!(update.content, encrypted);
        assert_eq!(
            update.tags,
            vec![
                vec!["p".to_string(), existing_p],
                vec!["word".to_string(), "spam".to_string()],
                vec!["t".to_string(), "crypto".to_string()],
                vec!["e".to_string(), "deadbeef".to_string()],
                vec!["p".to_string(), new_p],
            ]
        );
    }

    #[test]
    fn signer_rejection_marks_sync_failed_while_keeping_local_state() {
        let owner = Keys::generate().public_key().to_hex();
        let target = Keys::generate().public_key().to_hex();

        let mut state = MuteListState::guest();
        state.switch_to_account(&owner);
        state.mute_local(&target);
        assert_eq!(state.sync_state(), &MuteSyncState::PendingSync);

        state.mark_sync_failed("User rejected sign_event:10000");

        assert!(state.is_muted(&target));
        assert_eq!(
            state.sync_state(),
            &MuteSyncState::SyncFailed {
                reason: "User rejected sign_event:10000".to_string()
            }
        );
        assert_eq!(
            state.entries(),
            vec![MuteEntry {
                pubkey: target,
                sync_state: MuteSyncState::SyncFailed {
                    reason: "User rejected sign_event:10000".to_string()
                },
            }]
        );
    }
}
