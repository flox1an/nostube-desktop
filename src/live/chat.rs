#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

use nostr_sdk::prelude::{Event, Filter, Kind, SingleLetterTag, Timestamp};

use crate::moderation::mutes::MuteListState;
use crate::nip46::{CommunityAction, SignRequest};

/// NIP-53 live chat message event kind.
pub const KIND_LIVE_CHAT_MESSAGE: u16 = 1311;

/// NIP-57 zap receipt event kind (read-only display in live chat).
pub const KIND_ZAP_RECEIPT: u16 = 9735;

/// Number of chat messages requested on initial load and each older page.
pub const INITIAL_CHAT_LIMIT: usize = 100;

/// Maximum allowed clock skew into the future for incoming chat messages.
pub const MAX_FUTURE_SKEW_SECS: u64 = 60;

/// Parsed NIP-53 kind 1311 text chat message or read-only NIP-57 kind 9735 zap receipt
/// belonging to a stream address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveChatMessage {
    pub id: String,
    pub pubkey: String,
    pub content: String,
    pub created_at: u64,
    pub stream_address: String,
    pub zap_amount_sats: Option<u64>,
    /// The paid invoice of a zap, in lowercase.
    pub zap_invoice: Option<String>,
}

/// Builds a relay filter for kind 1311 live chat messages and read-only kind 9735 zap receipts
/// matching `#a`.
pub fn build_live_chat_filter(stream_address: &str, until: Option<u64>, limit: usize) -> Filter {
    let a_tag = SingleLetterTag::from_char('a').expect("'a' is a valid single-letter tag");
    let mut filter = Filter::new()
        .kinds([
            Kind::from_u16(KIND_LIVE_CHAT_MESSAGE),
            Kind::from_u16(KIND_ZAP_RECEIPT),
        ])
        .custom_tag(a_tag, stream_address)
        .limit(limit);

    if let Some(until_ts) = until {
        filter = filter.until(Timestamp::from(until_ts));
    }

    filter
}

fn first_tag_value<'a>(event: &'a Event, name: &str) -> Option<&'a str> {
    event.tags.iter().find_map(|tag| {
        let slice = tag.as_slice();
        (slice.first().map(String::as_str) == Some(name))
            .then(|| slice.get(1).map(String::as_str))
            .flatten()
    })
}

/// Decodes the satoshi amount from a BOLT11 invoice prefix (`lnbc|lntb|lnbcrt<num><m|u|n|p>`).
pub fn decode_bolt11_sats(bolt11: &str) -> Option<u64> {
    let lower = bolt11.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("lnbcrt")
        .or_else(|| lower.strip_prefix("lnbc"))
        .or_else(|| lower.strip_prefix("lntb"))?;
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return None;
    }
    let num: u64 = rest[..digits_len].parse().ok()?;
    let mult = rest.as_bytes().get(digits_len).copied()?;
    match mult {
        b'm' => num.checked_mul(100_000),
        b'u' => num.checked_mul(100),
        b'n' => Some(num / 10),
        b'p' => Some(num / 10_000),
        _ => None,
    }
}

/// Parses a read-only NIP-57 kind 9735 zap receipt into `(sender_pubkey, amount_sats, comment)`.
pub fn parse_zap_receipt(event: &Event) -> Option<(String, u64, String)> {
    if event.kind.as_u16() != KIND_ZAP_RECEIPT {
        return None;
    }
    let desc_json = first_tag_value(event, "description")?;
    let req: serde_json::Value = serde_json::from_str(desc_json).ok()?;
    let sender_pubkey = req.get("pubkey")?.as_str()?.trim().to_ascii_lowercase();
    if sender_pubkey.len() != 64 || !sender_pubkey.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let comment = req
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let sats_from_bolt11 = first_tag_value(event, "bolt11").and_then(decode_bolt11_sats);
    let sats_from_tag = req
        .get("tags")
        .and_then(|v| v.as_array())
        .and_then(|tags| {
            tags.iter().find_map(|tag| {
                let arr = tag.as_array()?;
                (arr.first()?.as_str()? == "amount")
                    .then(|| arr.get(1)?.as_str()?.parse::<u64>().ok())
                    .flatten()
            })
        })
        .map(|msats| msats / 1_000);
    let amount_sats = sats_from_bolt11.or(sats_from_tag)?;
    if amount_sats == 0 {
        return None;
    }
    Some((sender_pubkey, amount_sats, comment))
}

fn event_matches_stream_address(event: &Event, stream_address: &str) -> bool {
    event.tags.iter().any(|tag| {
        let slice = tag.as_slice();
        slice.first().map(String::as_str) == Some("a")
            && slice.get(1).map(String::as_str) == Some(stream_address)
    })
}

fn is_blocked(pubkey: &str, blocked_pubkeys: &HashSet<String>) -> bool {
    // Moderation sets hold normalized (trimmed, lowercase) hex, so two O(1) lookups suffice.
    blocked_pubkeys.contains(pubkey)
        || blocked_pubkeys.contains(pubkey.trim().to_ascii_lowercase().as_str())
}

/// Manages a single active NIP-53 live chat subscription, message deduplication,
/// chronological ordering, pagination cursor, moderation filtering, and auto-scroll state.
#[derive(Clone, Debug)]
pub struct LiveChatState {
    pub stream_address: String,
    pub subscription_id: u64,
    pub active: bool,
    pub messages: Vec<LiveChatMessage>,
    pub seen_ids: HashSet<String>,
    pub at_bottom: bool,
    pub has_older: bool,
    pub oldest_timestamp: Option<u64>,
}

impl Default for LiveChatState {
    fn default() -> Self {
        Self {
            stream_address: String::new(),
            subscription_id: 0,
            active: false,
            messages: Vec::new(),
            seen_ids: HashSet::new(),
            at_bottom: true,
            has_older: true,
            oldest_timestamp: None,
        }
    }
}

impl LiveChatState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens chat for `stream_address`.
    ///
    /// If the same stream address is already active, returns the existing
    /// `subscription_id` without tearing down or resubscribing (heartbeat-safe).
    /// Otherwise clears previous messages, bumps `subscription_id`, and activates
    /// the new subscription.
    pub fn open_stream(&mut self, stream_address: impl Into<String>) -> u64 {
        let address = stream_address.into().trim().to_string();
        if self.active && self.stream_address == address {
            return self.subscription_id;
        }

        self.stream_address = address;
        self.subscription_id = self.subscription_id.saturating_add(1);
        self.active = true;
        self.messages.clear();
        self.seen_ids.clear();
        self.at_bottom = true;
        self.has_older = true;
        self.oldest_timestamp = None;
        self.subscription_id
    }

    /// Stops the active chat subscription cleanly.
    pub fn close(&mut self) {
        self.active = false;
    }

    /// Ingests relay events for `subscription_id`, returning the count of newly accepted messages.
    pub fn ingest_events(
        &mut self,
        subscription_id: u64,
        events: &[Event],
        now_secs: u64,
        mutes: &MuteListState,
        blocked_pubkeys: &HashSet<String>,
    ) -> usize {
        if !self.active || subscription_id != self.subscription_id {
            return 0;
        }

        let max_created_at = now_secs.saturating_add(MAX_FUTURE_SKEW_SECS);
        let mut added = 0usize;

        for event in events {
            let kind = event.kind.as_u16();
            if kind != KIND_LIVE_CHAT_MESSAGE && kind != KIND_ZAP_RECEIPT {
                continue;
            }
            if !event_matches_stream_address(event, &self.stream_address) {
                continue;
            }

            let created_at = event.created_at.as_secs();
            if created_at > max_created_at {
                continue;
            }

            let id = event.id.to_hex();
            if self.seen_ids.contains(&id) {
                continue;
            }

            let (pubkey, content, zap_amount_sats) = if kind == KIND_ZAP_RECEIPT {
                let Some((sender, sats, comment)) = parse_zap_receipt(event) else {
                    continue;
                };
                (sender, comment, Some(sats))
            } else {
                (event.pubkey.to_hex(), event.content.clone(), None)
            };

            if is_blocked(&pubkey, blocked_pubkeys)
                || mutes.is_chat_message_muted(&id, &pubkey, &content)
            {
                continue;
            }

            self.seen_ids.insert(id.clone());
            self.messages.push(LiveChatMessage {
                id,
                pubkey,
                content,
                created_at,
                stream_address: self.stream_address.clone(),
                zap_amount_sats,
                zap_invoice: zap_amount_sats
                    .and_then(|_| first_tag_value(event, "bolt11"))
                    .map(|invoice| invoice.trim().to_ascii_lowercase()),
            });
            added += 1;
        }

        if added > 0 {
            self.messages.sort_by(|a, b| {
                a.created_at
                    .cmp(&b.created_at)
                    .then_with(|| a.id.cmp(&b.id))
            });
            self.oldest_timestamp = self.messages.first().map(|msg| msg.created_at);
        }

        added
    }

    /// Drops the oldest messages beyond `keep`, so that a long stream does not pile up.
    /// They can be loaded again as older messages.
    pub fn trim_to_newest(&mut self, keep: usize) {
        let excess = self.messages.len().saturating_sub(keep);
        for msg in self.messages.drain(..excess) {
            self.seen_ids.remove(&msg.id);
        }
        self.oldest_timestamp = self.messages.first().map(|msg| msg.created_at);
    }

    /// Returns the timestamp cursor for fetching older chat pages before the oldest message.
    pub fn oldest_cursor(&self) -> Option<u64> {
        self.oldest_timestamp
    }

    /// Updates whether the chat scroll view is currently pinned at the bottom.
    pub fn set_at_bottom(&mut self, at_bottom: bool) {
        self.at_bottom = at_bottom;
    }

    /// Returns `true` only when the view is at the bottom and should follow new messages.
    pub fn should_auto_scroll(&self) -> bool {
        self.at_bottom
    }

    /// Restores auto-scroll by marking the view pinned at the latest message.
    pub fn jump_to_latest(&mut self) {
        self.at_bottom = true;
    }
}

/// Key scoping a live chat draft strictly to one account and one stream address.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LiveChatDraftKey {
    pub owner_pubkey: String,
    pub stream_address: String,
}

/// In-memory draft store isolating live chat drafts by `(owner_pubkey, stream_address)`.
#[derive(Clone, Debug, Default)]
pub struct LiveChatDraftStore {
    drafts: HashMap<LiveChatDraftKey, String>,
}

impl LiveChatDraftStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the draft for `key`, or an empty string if none is stored.
    pub fn get_draft(&self, key: &LiveChatDraftKey) -> &str {
        self.drafts.get(key).map(String::as_str).unwrap_or("")
    }

    /// Stores or updates the draft text for `key`.
    pub fn set_draft(&mut self, key: LiveChatDraftKey, text: String) {
        if text.is_empty() {
            self.drafts.remove(&key);
        } else {
            self.drafts.insert(key, text);
        }
    }

    /// Clears the stored draft only if it still equals `submitted_text`.
    /// Returns `true` if cleared, or `false` if absent or modified since submit.
    pub fn clear_draft_if_unchanged(
        &mut self,
        key: &LiveChatDraftKey,
        submitted_text: &str,
    ) -> bool {
        if self.drafts.get(key).map(String::as_str) == Some(submitted_text) {
            self.drafts.remove(key);
            true
        } else {
            false
        }
    }

    /// Removes all drafts belonging to `owner_pubkey`.
    pub fn clear_account(&mut self, owner_pubkey: &str) {
        self.drafts
            .retain(|key, _| key.owner_pubkey != owner_pubkey);
    }
}

/// Unsigned NIP-53 kind 1311 live chat message ready to be signed via NIP-46.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsignedLiveChat {
    pub kind: u16,
    pub content: String,
    pub tags: Vec<Vec<String>>,
}

impl UnsignedLiveChat {
    /// Converts this unsigned message into a typed NIP-46 [`SignRequest`]
    /// bound to `owner_pubkey` and `session_generation`.
    pub fn to_sign_request(
        &self,
        owner_pubkey: impl Into<String>,
        session_generation: u64,
    ) -> SignRequest {
        SignRequest {
            action: CommunityAction::LiveChat,
            expected_author_pubkey: owner_pubkey.into(),
            unsigned_kind: self.kind,
            unsigned_content: self.content.clone(),
            unsigned_tags: self.tags.clone(),
            session_generation,
        }
    }
}

/// Builds an unsigned NIP-53 kind 1311 text chat message referencing `stream_address`.
///
/// Rejects blank stream addresses and blank/whitespace-only messages.
/// Emits only the `a` tag referencing the stream address — never zap, presence, or wallet tags.
pub fn build_live_chat_message(
    stream_address: &str,
    content: &str,
) -> Result<UnsignedLiveChat, &'static str> {
    let address = stream_address.trim();
    if address.is_empty() {
        return Err("missing_stream_address");
    }

    if content.trim().is_empty() {
        return Err("empty_message");
    }

    Ok(UnsignedLiveChat {
        kind: KIND_LIVE_CHAT_MESSAGE,
        content: content.to_string(),
        tags: vec![vec!["a".to_string(), address.to_string()]],
    })
}

/// Keyboard action for the live chat composer input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatKeyAction {
    InsertNewline,
    Submit,
    Ignore,
}

/// Classifies a key press inside the live chat composer.
///
/// `Enter` without modifiers inserts a newline; `Cmd/Ctrl+Enter` submits the message.
pub fn classify_chat_key(key: &str, cmd_or_ctrl: bool) -> ChatKeyAction {
    if key.eq_ignore_ascii_case("enter") {
        if cmd_or_ctrl {
            ChatKeyAction::Submit
        } else {
            ChatKeyAction::InsertNewline
        }
    } else {
        ChatKeyAction::Ignore
    }
}

/// Returns whether pressing Space should pause/resume the video player.
/// When the live chat editor is focused, Space must not pause the player.
pub fn should_pause_player_on_space(editor_focused: bool) -> bool {
    !editor_focused
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Tag};

    fn signed_chat_event(keys: &Keys, address: &str, content: &str, created_at: u64) -> Event {
        EventBuilder::new(Kind::from_u16(KIND_LIVE_CHAT_MESSAGE), content)
            .tags(vec![Tag::parse(["a", address]).expect("parse a tag")])
            .custom_created_at(Timestamp::from(created_at))
            .finalize(keys)
            .expect("sign live chat event")
    }

    fn signed_kind_event(
        keys: &Keys,
        kind: u16,
        address: &str,
        content: &str,
        created_at: u64,
    ) -> Event {
        EventBuilder::new(Kind::from_u16(kind), content)
            .tags(vec![Tag::parse(["a", address]).expect("parse a tag")])
            .custom_created_at(Timestamp::from(created_at))
            .finalize(keys)
            .expect("sign event")
    }

    #[test]
    fn heartbeat_with_same_stream_address_does_not_resubscribe() {
        let mut state = LiveChatState::new();
        let address = "30311:hosthex:stream-1";
        let sub_id = state.open_stream(address);
        let keys = Keys::generate();
        let mutes = MuteListState::guest();
        let blocked = HashSet::new();

        let msg = signed_chat_event(&keys, address, "hello", 1_000);
        assert_eq!(
            state.ingest_events(sub_id, &[msg], 1_000, &mutes, &blocked),
            1
        );

        // Heartbeat re-opens the same stream address; subscription ID and messages stay intact.
        let sub_id_after_heartbeat = state.open_stream(address);
        assert_eq!(sub_id_after_heartbeat, sub_id);
        assert!(state.active);
        assert_eq!(state.messages.len(), 1);
    }

    #[test]
    fn reconnect_with_duplicate_echo_deduplicates_cleanly() {
        let mut state = LiveChatState::new();
        let address = "30311:hosthex:stream-1";
        let sub_id = state.open_stream(address);
        let keys = Keys::generate();
        let mutes = MuteListState::guest();
        let blocked = HashSet::new();

        let msg1 = signed_chat_event(&keys, address, "first", 1_000);
        let msg2 = signed_chat_event(&keys, address, "second", 1_005);

        assert_eq!(
            state.ingest_events(
                sub_id,
                &[msg1.clone(), msg2.clone()],
                1_010,
                &mutes,
                &blocked
            ),
            2
        );
        // Simulate relay reconnect replaying the same events.
        assert_eq!(
            state.ingest_events(sub_id, &[msg1, msg2], 1_015, &mutes, &blocked),
            0
        );
        assert_eq!(state.messages.len(), 2);
    }

    #[test]
    fn future_message_over_60s_is_discarded() {
        let mut state = LiveChatState::new();
        let address = "30311:hosthex:stream-1";
        let sub_id = state.open_stream(address);
        let keys = Keys::generate();
        let mutes = MuteListState::guest();
        let blocked = HashSet::new();
        let now = 2_000;

        let allowed = signed_chat_event(&keys, address, "within skew", now + MAX_FUTURE_SKEW_SECS);
        let too_far = signed_chat_event(
            &keys,
            address,
            "too far ahead",
            now + MAX_FUTURE_SKEW_SECS + 1,
        );

        assert_eq!(
            state.ingest_events(sub_id, &[allowed, too_far], now, &mutes, &blocked),
            1
        );
        assert_eq!(state.messages[0].content, "within skew");
    }

    #[test]
    fn muted_and_blocked_users_are_filtered_out() {
        let mut state = LiveChatState::new();
        let address = "30311:hosthex:stream-1";
        let sub_id = state.open_stream(address);

        let allowed_keys = Keys::generate();
        let muted_keys = Keys::generate();
        let blocked_keys = Keys::generate();

        let mut mutes = MuteListState::guest();
        mutes.mute_local(&muted_keys.public_key().to_hex());

        let mut blocked = HashSet::new();
        blocked.insert(blocked_keys.public_key().to_hex());

        let events = vec![
            signed_chat_event(&allowed_keys, address, "visible", 1_000),
            signed_chat_event(&muted_keys, address, "muted", 1_001),
            signed_chat_event(&blocked_keys, address, "blocked", 1_002),
        ];

        assert_eq!(
            state.ingest_events(sub_id, &events, 1_010, &mutes, &blocked),
            1
        );
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].content, "visible");
    }

    #[test]
    fn older_page_loaded_via_oldest_cursor_merges_chronologically() {
        let mut state = LiveChatState::new();
        let address = "30311:hosthex:stream-1";
        let sub_id = state.open_stream(address);
        let keys = Keys::generate();
        let mutes = MuteListState::guest();
        let blocked = HashSet::new();

        let initial_page = vec![
            signed_chat_event(&keys, address, "msg-3", 1_030),
            signed_chat_event(&keys, address, "msg-2", 1_020),
        ];
        assert_eq!(
            state.ingest_events(sub_id, &initial_page, 1_100, &mutes, &blocked),
            2
        );
        assert_eq!(state.oldest_cursor(), Some(1_020));

        // Filter built with the cursor requests messages up to 1_020.
        let filter = build_live_chat_filter(address, state.oldest_cursor(), INITIAL_CHAT_LIMIT);
        assert_eq!(filter.until, Some(Timestamp::from(1_020)));
        assert_eq!(filter.limit, Some(INITIAL_CHAT_LIMIT));

        let older_page = vec![
            signed_chat_event(&keys, address, "msg-0", 1_000),
            signed_chat_event(&keys, address, "msg-1", 1_010),
            initial_page[1].clone(), // inclusive `until` echo
        ];
        assert_eq!(
            state.ingest_events(sub_id, &older_page, 1_100, &mutes, &blocked),
            2
        );

        let contents: Vec<&str> = state.messages.iter().map(|m| m.content.as_str()).collect();
        assert_eq!(contents, vec!["msg-0", "msg-1", "msg-2", "msg-3"]);
        assert_eq!(state.oldest_cursor(), Some(1_000));
    }

    #[test]
    fn switching_stream_ends_old_subscription_and_ignores_late_messages() {
        let mut state = LiveChatState::new();
        let address_a = "30311:hosthex:stream-a";
        let address_b = "30311:hosthex:stream-b";
        let keys = Keys::generate();
        let mutes = MuteListState::guest();
        let blocked = HashSet::new();

        let sub_a = state.open_stream(address_a);
        let msg_a = signed_chat_event(&keys, address_a, "from-a", 1_000);
        assert_eq!(
            state.ingest_events(sub_a, &[msg_a], 1_010, &mutes, &blocked),
            1
        );

        let sub_b = state.open_stream(address_b);
        assert_ne!(sub_a, sub_b);
        assert!(state.messages.is_empty());
        assert_eq!(state.oldest_cursor(), None);

        // Late message arriving on old subscription ID must be ignored.
        let late_a = signed_chat_event(&keys, address_a, "late-from-a", 1_005);
        assert_eq!(
            state.ingest_events(sub_a, &[late_a], 1_010, &mutes, &blocked),
            0
        );

        let msg_b = signed_chat_event(&keys, address_b, "from-b", 1_006);
        assert_eq!(
            state.ingest_events(sub_b, &[msg_b], 1_010, &mutes, &blocked),
            1
        );
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].content, "from-b");

        // Closing stops further ingestion on the active subscription too.
        state.close();
        assert!(!state.active);
        let after_close = signed_chat_event(&keys, address_b, "after-close", 1_007);
        assert_eq!(
            state.ingest_events(sub_b, &[after_close], 1_010, &mutes, &blocked),
            0
        );
    }

    #[test]
    fn trimmed_messages_can_be_loaded_again() {
        let keys = Keys::generate();
        let address = "30311:pub:stream";
        let events: Vec<Event> = (0..4)
            .map(|i| signed_chat_event(&keys, address, &format!("m{i}"), 1_000 + i))
            .collect();
        let mutes = MuteListState::guest();
        let blocked = HashSet::new();
        let mut state = LiveChatState::new();
        let sub = state.open_stream(address);
        state.ingest_events(sub, &events, 2_000, &mutes, &blocked);

        state.trim_to_newest(2);
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.oldest_cursor(), Some(1_002));
        assert_eq!(
            state.ingest_events(sub, &events, 2_000, &mutes, &blocked),
            2
        );
    }

    #[test]
    fn auto_scroll_only_when_at_bottom_and_jump_to_latest_restores_it() {
        let mut state = LiveChatState::new();
        assert!(state.should_auto_scroll());

        state.set_at_bottom(false);
        assert!(!state.should_auto_scroll());

        state.jump_to_latest();
        assert!(state.should_auto_scroll());
    }

    #[test]
    fn non_chat_and_wrong_address_events_are_ignored() {
        let mut state = LiveChatState::new();
        let address = "30311:hosthex:stream-1";
        let sub_id = state.open_stream(address);
        let keys = Keys::generate();
        let mutes = MuteListState::guest();
        let blocked = HashSet::new();

        let text_note = signed_kind_event(&keys, 1, address, "not chat", 1_000);
        let wrong_address =
            signed_chat_event(&keys, "30311:hosthex:other-stream", "wrong room", 1_001);
        let valid_chat = signed_chat_event(&keys, address, "valid chat", 1_002);

        assert_eq!(
            state.ingest_events(
                sub_id,
                &[text_note, wrong_address, valid_chat],
                1_010,
                &mutes,
                &blocked
            ),
            1
        );
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].content, "valid chat");
        assert_eq!(state.messages[0].zap_amount_sats, None);
    }

    #[test]
    fn decode_bolt11_sats_handles_prefixes_and_units() {
        assert_eq!(decode_bolt11_sats("lnbc1m1pabc"), Some(100_000));
        assert_eq!(decode_bolt11_sats("lnbc21u1pabc"), Some(2_100));
        assert_eq!(decode_bolt11_sats("LNTB500n1pabc"), Some(50));
        assert_eq!(decode_bolt11_sats("lnbcrt10000p1pabc"), Some(1));
        assert_eq!(decode_bolt11_sats("lnbc1x1pabc"), None);
        assert_eq!(decode_bolt11_sats("invalid"), None);
    }

    #[test]
    fn zap_receipts_are_parsed_read_only_and_filtered_by_sender() {
        let mut state = LiveChatState::new();
        let address = "30311:hosthex:stream-1";
        let sub_id = state.open_stream(address);
        let wallet_keys = Keys::generate();
        let sender_keys = Keys::generate();
        let muted_sender_keys = Keys::generate();
        let sender_hex = sender_keys.public_key().to_hex();
        let muted_hex = muted_sender_keys.public_key().to_hex();

        let mutes = MuteListState::guest();
        let mut blocked = HashSet::new();
        blocked.insert(muted_hex);

        let make_zap =
            |sender: &Keys, bolt11: &str, amount_msat: Option<&str>, comment: &str, ts: u64| {
                let mut req_tags = vec![vec!["a".to_string(), address.to_string()]];
                if let Some(msat) = amount_msat {
                    req_tags.push(vec!["amount".to_string(), msat.to_string()]);
                }
                let req = serde_json::json!({
                    "kind": 9734,
                    "pubkey": sender.public_key().to_hex(),
                    "content": comment,
                    "tags": req_tags,
                })
                .to_string();
                let mut tags = vec![
                    Tag::parse(["a", address]).unwrap(),
                    Tag::parse(["description", &req]).unwrap(),
                ];
                if !bolt11.is_empty() {
                    tags.push(Tag::parse(["bolt11", bolt11]).unwrap());
                }
                EventBuilder::new(Kind::from_u16(KIND_ZAP_RECEIPT), "")
                    .tags(tags)
                    .custom_created_at(Timestamp::from(ts))
                    .finalize(&wallet_keys)
                    .expect("sign zap receipt")
            };

        let good_bolt11 = make_zap(&sender_keys, "lnbc21u1ptest", None, "Toller Stream!", 1_000);
        let good_fallback = make_zap(&sender_keys, "", Some("500000"), "", 1_001);
        let muted_zap = make_zap(&muted_sender_keys, "lnbc10u1ptest", None, "hidden", 1_002);
        let zero_zap = make_zap(&sender_keys, "", Some("0"), "nope", 1_003);

        let added = state.ingest_events(
            sub_id,
            &[good_bolt11, good_fallback, muted_zap, zero_zap],
            1_010,
            &mutes,
            &blocked,
        );
        assert_eq!(added, 2);
        assert_eq!(state.messages[0].pubkey, sender_hex);
        assert_eq!(state.messages[0].zap_amount_sats, Some(2_100));
        assert_eq!(state.messages[0].content, "Toller Stream!");
        assert_eq!(
            state.messages[0].zap_invoice.as_deref(),
            Some("lnbc21u1ptest")
        );
        assert_eq!(state.messages[1].zap_amount_sats, Some(500));
        assert_eq!(state.messages[1].content, "");

        let filter = build_live_chat_filter(address, None, INITIAL_CHAT_LIMIT);
        let filter_json = serde_json::to_value(&filter).unwrap();
        let kinds = filter_json["kinds"].as_array().unwrap();
        assert!(
            kinds
                .iter()
                .any(|k| k.as_u64() == Some(KIND_LIVE_CHAT_MESSAGE as u64))
        );
        assert!(
            kinds
                .iter()
                .any(|k| k.as_u64() == Some(KIND_ZAP_RECEIPT as u64))
        );
    }

    #[test]
    fn build_live_chat_message_rejects_blank_and_emits_only_a_tag() {
        assert_eq!(
            build_live_chat_message("", "hello"),
            Err("missing_stream_address")
        );
        assert_eq!(
            build_live_chat_message("   ", "hello"),
            Err("missing_stream_address")
        );
        assert_eq!(
            build_live_chat_message("30311:hosthex:stream-1", ""),
            Err("empty_message")
        );
        assert_eq!(
            build_live_chat_message("30311:hosthex:stream-1", "   \n\t  "),
            Err("empty_message")
        );

        let unsigned = build_live_chat_message("30311:hosthex:stream-1", "Hallo Chat!")
            .expect("valid live chat message");
        assert_eq!(unsigned.kind, 1311);
        assert_eq!(unsigned.content, "Hallo Chat!");
        assert_eq!(
            unsigned.tags,
            vec![vec!["a".to_string(), "30311:hosthex:stream-1".to_string()]]
        );

        // Verify zero zap, presence, or payment tags.
        let forbidden_tags = [
            "bolt11", "amount", "lnurl", "zap", "status", "presence", "p",
        ];
        for tag in &unsigned.tags {
            let name = tag.first().map(String::as_str).unwrap_or("");
            assert!(
                !forbidden_tags.contains(&name),
                "unexpected forbidden tag: {name}"
            );
        }

        let req = unsigned.to_sign_request("ownerhex", 7);
        assert_eq!(req.action, CommunityAction::LiveChat);
        assert_eq!(req.expected_author_pubkey, "ownerhex");
        assert_eq!(req.unsigned_kind, 1311);
        assert_eq!(req.unsigned_content, "Hallo Chat!");
        assert_eq!(req.unsigned_tags, unsigned.tags);
        assert_eq!(req.session_generation, 7);
    }

    #[test]
    fn drafts_are_isolated_across_accounts_and_streams() {
        let mut store = LiveChatDraftStore::new();
        let a_s1 = LiveChatDraftKey {
            owner_pubkey: "alice".to_string(),
            stream_address: "30311:host:1".to_string(),
        };
        let a_s2 = LiveChatDraftKey {
            owner_pubkey: "alice".to_string(),
            stream_address: "30311:host:2".to_string(),
        };
        let b_s1 = LiveChatDraftKey {
            owner_pubkey: "bob".to_string(),
            stream_address: "30311:host:1".to_string(),
        };

        store.set_draft(a_s1.clone(), "alice stream 1".to_string());
        store.set_draft(a_s2.clone(), "alice stream 2".to_string());
        store.set_draft(b_s1.clone(), "bob stream 1".to_string());

        assert_eq!(store.get_draft(&a_s1), "alice stream 1");
        assert_eq!(store.get_draft(&a_s2), "alice stream 2");
        assert_eq!(store.get_draft(&b_s1), "bob stream 1");

        store.clear_account("alice");
        assert_eq!(store.get_draft(&a_s1), "");
        assert_eq!(store.get_draft(&a_s2), "");
        assert_eq!(store.get_draft(&b_s1), "bob stream 1");
    }

    #[test]
    fn draft_clear_preserves_rejected_and_newer_edits() {
        let mut store = LiveChatDraftStore::new();
        let key = LiveChatDraftKey {
            owner_pubkey: "alice".to_string(),
            stream_address: "30311:host:1".to_string(),
        };

        store.set_draft(key.clone(), "submitted text".to_string());

        // Confirmation when unchanged clears the draft.
        assert!(store.clear_draft_if_unchanged(&key, "submitted text"));
        assert_eq!(store.get_draft(&key), "");

        // Rejection does not call clear, so the draft remains.
        store.set_draft(key.clone(), "rejected text".to_string());
        assert_eq!(store.get_draft(&key), "rejected text");

        // If the user types a newer draft while signing is in flight, confirmation
        // of the older submitted text must NOT wipe the newer edit.
        store.set_draft(key.clone(), "newer edit".to_string());
        assert!(!store.clear_draft_if_unchanged(&key, "submitted text"));
        assert_eq!(store.get_draft(&key), "newer edit");
    }

    #[test]
    fn delivery_tracker_prevents_double_click_and_reuses_signed_event_on_retry() {
        use crate::community::delivery::{DeliveryTracker, OperationPhase, RelayDeliveryState};

        let keys = Keys::generate();
        let address = "30311:hosthex:stream-1";
        let unsigned = build_live_chat_message(address, "hi chat").expect("valid draft");
        let signed = EventBuilder::new(Kind::from_u16(unsigned.kind), &unsigned.content)
            .tags(vec![Tag::parse(["a", address]).expect("parse a tag")])
            .custom_created_at(Timestamp::from(2_000))
            .finalize(&keys)
            .expect("sign live chat event");
        let signed_id = signed.id;

        let mut tracker = DeliveryTracker::new();
        let op_key = format!("chat:{}:{address}:1", keys.public_key().to_hex());

        // Double-click prevented by begin_signing.
        assert!(tracker.begin_signing(op_key.clone(), CommunityAction::LiveChat, 1));
        assert!(!tracker.begin_signing(op_key.clone(), CommunityAction::LiveChat, 1));

        let relays = vec![
            "wss://relay-1.example".to_string(),
            "wss://relay-2.example".to_string(),
        ];
        tracker
            .attach_signed(&op_key, signed, &relays)
            .expect("attach signed");

        // Simulate timeout on both relays.
        tracker.record_relay_result(&op_key, &relays[0], RelayDeliveryState::Timeout);
        tracker.record_relay_result(&op_key, &relays[1], RelayDeliveryState::Timeout);
        assert_eq!(tracker.get(&op_key).unwrap().phase, OperationPhase::Timeout);

        // Retry reuses the exact same signed event and targets both unconfirmed relays.
        let (retry_event, retry_targets) = tracker.prepare_retry(&op_key).expect("retry plan");
        assert_eq!(retry_event.id, signed_id);
        assert_eq!(retry_targets, relays);
    }

    #[test]
    fn relay_echo_of_sent_message_deduplicates_to_one() {
        let mut state = LiveChatState::new();
        let address = "30311:hosthex:stream-1";
        let sub_id = state.open_stream(address);
        let keys = Keys::generate();
        let mutes = MuteListState::guest();
        let blocked = HashSet::new();

        let sent = signed_chat_event(&keys, address, "echo test", 1_500);
        assert_eq!(
            state.ingest_events(sub_id, std::slice::from_ref(&sent), 1_505, &mutes, &blocked),
            1
        );
        // Same event echoed back by another relay deduplicates cleanly.
        assert_eq!(
            state.ingest_events(sub_id, &[sent], 1_506, &mutes, &blocked),
            0
        );
        assert_eq!(state.messages.len(), 1);
    }

    #[test]
    fn chat_key_handling_and_space_does_not_pause_when_focused() {
        assert_eq!(
            classify_chat_key("Enter", false),
            ChatKeyAction::InsertNewline
        );
        assert_eq!(classify_chat_key("Enter", true), ChatKeyAction::Submit);
        assert_eq!(classify_chat_key("enter", true), ChatKeyAction::Submit);
        assert_eq!(classify_chat_key("a", false), ChatKeyAction::Ignore);
        assert_eq!(classify_chat_key("a", true), ChatKeyAction::Ignore);

        assert!(!should_pause_player_on_space(true));
        assert!(should_pause_player_on_space(false));
    }
}
