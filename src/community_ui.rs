//! Community v1 UI state container, local persistence, and Tokio relay helpers.
//! Keeps `src/main.rs` small and centralizes all Community v1 wiring.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nostr_sdk::client::Output;
use nostr_sdk::prelude::{
    Client, ErrorKind, Event, EventId, Filter, Kind, PublicKey, SingleLetterTag,
};
use serde::{Deserialize, Serialize};

use crate::community::comments::{CommentDraftStore, VideoCommentsState};
use crate::community::delivery::RelayDeliveryState;
use crate::community::follows::{
    ContactImportPreview, FollowsSnapshot, KIND_CONTACTS, KIND_MEDIA_FOLLOW_SET,
};
use crate::community::notifications::NotificationsState;
use crate::community::reactions::{KIND_REACTION, ReactionsStore};
use crate::community::subscriptions::SubscriptionsFeedState;
use crate::live::chat::{
    INITIAL_CHAT_LIMIT, LiveChatDraftStore, LiveChatState, build_live_chat_filter,
};
use crate::live::discovery::{LiveDiscoveryState, build_live_discovery_filter};
use crate::live::playback::LivePlaybackState;
use crate::moderation::mutes::{KIND_MUTE_LIST, MuteListState};
use crate::moderation::policy::ModerationPolicy;
use crate::moderation::preset::{
    KIND_APP_DATA, ModerationPreset, PRESET_D_TAG, collect_presets_by_author,
};
use crate::moderation::reports::{KIND_REPORT, ReportReason, ReportTarget, ReportsState};
use crate::moderation::trust::TrustFilterConfig;
use crate::nostr_feed::VideoItem;
use crate::video_ref::VideoRef;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ActiveCommunityInput {
    #[default]
    None,
    Comment,
    LiveChat,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct PersistedCommunityState {
    trust_config: TrustFilterConfig,
    guest_mutes_json: Option<String>,
    notifications_read_by_account: HashMap<String, String>,
}

pub struct CommunityUiState {
    pub follows: FollowsSnapshot,
    pub subscriptions: SubscriptionsFeedState,
    pub delivery: crate::community::delivery::DeliveryTracker,
    pub mutes: MuteListState,
    pub trust_config: TrustFilterConfig,
    pub trust_warning_open: bool,
    pub moderation_policy: ModerationPolicy,
    pub reports: ReportsState,
    pub report_dialog_target: Option<ReportTarget>,
    pub report_dialog_reason: ReportReason,
    pub comments: VideoCommentsState,
    pub comment_drafts: CommentDraftStore,
    pub comment_events: Vec<Event>,
    pub comment_loading: bool,
    pub comment_reply_parent: Option<(String, String)>,
    pub comment_editor: crate::text_edit::TextEditBuffer,
    pub live_chat_editor: crate::text_edit::TextEditBuffer,
    pub highlighted_comment_id: Option<String>,
    pub pending_comment_scroll: Option<String>,
    pub notification_return_pending: bool,
    pub notification_error: Option<(String, String)>,
    pub reactions: ReactionsStore,
    pub live_discovery: LiveDiscoveryState,
    /// Streams of the channel whose page is open.
    pub channel_live: LiveDiscoveryState,
    pub live_playback: LivePlaybackState,
    pub active_live_stream: Option<crate::live::model::LiveStream>,
    pub live_chat: LiveChatState,
    pub raids: crate::live::raid::Raids,
    /// Clips from the streams of a channel, newest first.
    pub(crate) clips: HashMap<String, Vec<VideoItem>>,
    pub(crate) stream_panels: crate::community_views::panels::StreamPanels,
    pub live_chat_drafts: LiveChatDraftStore,
    pub notifications: NotificationsState,
    pub contact_import: Option<ContactImportPreview>,
    pub clear_history_dialog_open: bool,
    pub own_playlists: Vec<Event>,
    pub own_reactions: Vec<Event>,
    pub own_deletions: Vec<Event>,
    pub known_videos: HashMap<String, VideoItem>,
    /// Playlist entries and likes that the relays were already asked for.
    pub requested_refs: HashSet<String>,
    pub active_input: ActiveCommunityInput,
    pub saved_read_by_account: HashMap<String, String>,
    pub subs_feed_loading: bool,
    pub live_chat_loading: bool,
    pub available_presets: Vec<ModerationPreset>,
    pub presets_loading: bool,
    pub presets_error: Option<String>,
    /// 30-minute TTL cache + in-flight deduplication for author NIP-65 `kind 10002` lists.
    pub author_relays: crate::community::outbox::AuthorRelayCache,
}

impl Default for CommunityUiState {
    fn default() -> Self {
        Self::load()
    }
}

impl CommunityUiState {
    pub(crate) fn state_path() -> PathBuf {
        crate::paths::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("community_state.json")
    }

    pub fn load() -> Self {
        let persisted = fs::read_to_string(Self::state_path())
            .ok()
            .and_then(|s| serde_json::from_str::<PersistedCommunityState>(&s).ok())
            .unwrap_or_default();

        let mut mutes = MuteListState::guest();
        if let Some(json) = &persisted.guest_mutes_json {
            let _ = mutes.load_guest_mutes(json);
        }

        Self {
            follows: FollowsSnapshot::guest(),
            subscriptions: SubscriptionsFeedState::new(),
            delivery: crate::community::delivery::DeliveryTracker::new(),
            mutes,
            trust_config: persisted.trust_config,
            trust_warning_open: false,
            moderation_policy: ModerationPolicy::default(),
            reports: ReportsState::guest(),
            report_dialog_target: None,
            report_dialog_reason: ReportReason::Spam,
            comments: VideoCommentsState::new(String::new(), 0),
            comment_drafts: CommentDraftStore::new(),
            comment_events: Vec::new(),
            comment_loading: false,
            comment_reply_parent: None,
            comment_editor: crate::text_edit::TextEditBuffer::new(),
            live_chat_editor: crate::text_edit::TextEditBuffer::new(),
            highlighted_comment_id: None,
            pending_comment_scroll: None,
            notification_return_pending: false,
            notification_error: None,
            reactions: ReactionsStore::new(),
            live_discovery: LiveDiscoveryState::new(),
            channel_live: LiveDiscoveryState::new(),
            live_playback: LivePlaybackState::default(),
            active_live_stream: None,
            live_chat: LiveChatState::new(),
            raids: Default::default(),
            clips: HashMap::new(),
            stream_panels: Default::default(),
            live_chat_drafts: LiveChatDraftStore::new(),
            notifications: NotificationsState::new(),
            contact_import: None,
            clear_history_dialog_open: false,
            own_playlists: Vec::new(),
            own_reactions: Vec::new(),
            own_deletions: Vec::new(),
            known_videos: HashMap::new(),
            requested_refs: HashSet::new(),
            active_input: ActiveCommunityInput::None,
            saved_read_by_account: persisted.notifications_read_by_account,
            subs_feed_loading: false,
            live_chat_loading: false,
            available_presets: Vec::new(),
            presets_loading: false,
            presets_error: None,
            author_relays: crate::community::outbox::AuthorRelayCache::default(),
        }
    }

    pub fn save_persisted(&mut self) {
        if let Some(pk) = self.notifications.owner_pubkey().map(str::to_string)
            && let Ok(json) = self.notifications.serialize_read_state()
        {
            self.saved_read_by_account.insert(pk, json);
        }
        let persisted = PersistedCommunityState {
            trust_config: self.trust_config.clone(),
            guest_mutes_json: self.mutes.serialize_guest_mutes().ok(),
            notifications_read_by_account: self.saved_read_by_account.clone(),
        };
        if let Ok(json) = serde_json::to_vec(&persisted) {
            crate::persist::write_in_background(Self::state_path(), json);
        }
    }

    pub fn activate_account(&mut self, pubkey: &str, generation: u64) {
        self.follows = FollowsSnapshot::loading(pubkey);
        self.subscriptions = SubscriptionsFeedState::new();
        self.delivery.invalidate_generation(generation);
        self.mutes.switch_to_account(pubkey);
        self.reports.switch_to_account(Some(pubkey.to_string()));
        self.moderation_policy.self_reported_illegal_pubkeys.clear();
        self.notifications
            .switch_to_account(Some(pubkey.to_string()));
        if let Some(read_json) = self.saved_read_by_account.get(pubkey) {
            let _ = self.notifications.load_read_state(read_json);
        }
        self.own_playlists.clear();
        self.own_reactions.clear();
        self.own_deletions.clear();
        self.contact_import = None;
        self.report_dialog_target = None;
        self.comment_reply_parent = None;
    }

    pub fn logout(&mut self, generation: u64) {
        self.save_persisted();
        self.follows = FollowsSnapshot::guest();
        self.subscriptions = SubscriptionsFeedState::new();
        self.delivery.invalidate_generation(generation);
        self.mutes.logout();
        self.reports.switch_to_account(None);
        self.moderation_policy.self_reported_illegal_pubkeys.clear();
        self.notifications.switch_to_account(None);
        self.own_playlists.clear();
        self.own_reactions.clear();
        self.own_deletions.clear();
        self.contact_import = None;
        self.report_dialog_target = None;
        self.comment_reply_parent = None;
        self.active_input = ActiveCommunityInput::None;
    }

    pub fn index_videos(&mut self, videos: &[VideoItem]) {
        for v in videos {
            self.known_videos.insert(v.id.clone(), v.clone());
            if let Some(addr) = v.video_ref().address() {
                self.known_videos.insert(addr, v.clone());
            }
        }
    }
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn filter_ws_relays(relays: &[String]) -> Vec<String> {
    relays
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with("wss://") || s.starts_with("ws://"))
        .collect()
}

/// Many relays refuse a REQ with too many filters or too large a message.
const MAX_FILTERS_PER_REQ: usize = 10;
const MAX_REQ_JSON_BYTES: usize = 32 * 1024;

/// Splits `filters` into REQ-sized packs, keeping their order. A single filter that is
/// over the byte limit still gets a pack of its own.
fn pack_filters(filters: Vec<Filter>, max_filters: usize, max_bytes: usize) -> Vec<Vec<Filter>> {
    let mut packs: Vec<Vec<Filter>> = Vec::new();
    let mut bytes = 0;
    for filter in filters {
        let size = serde_json::to_string(&filter).map_or(0, |json| json.len());
        match packs.last_mut() {
            Some(pack) if pack.len() < max_filters && bytes + size <= max_bytes => {
                pack.push(filter);
                bytes += size;
            }
            _ => {
                packs.push(vec![filter]);
                bytes = size;
            }
        }
    }
    packs
}

pub(crate) async fn fetch_filters_once(
    relays: &[String],
    filters: Vec<Filter>,
    timeout_secs: u64,
) -> Result<Vec<Event>, String> {
    let urls = filter_ws_relays(relays);
    if urls.is_empty() {
        return Err("no_usable_read_relay".to_string());
    }
    let client = crate::nostr_feed::pool::ScopedClient::new();
    for url in &urls {
        let _ = client.add_relay(url).await;
    }
    client.connect().await;
    let mut out = std::collections::BTreeSet::new();
    use futures::StreamExt;
    let mut queries = futures::stream::iter(pack_filters(
        filters,
        MAX_FILTERS_PER_REQ,
        MAX_REQ_JSON_BYTES,
    ))
    .map(|pack| {
        let client = &client;
        async move {
            client
                .fetch_events(pack)
                .timeout(Duration::from_secs(timeout_secs))
                .await
        }
    })
    .buffer_unordered(4);
    let mut success = false;
    while let Some(result) = queries.next().await {
        if let Ok(events) = result {
            success = true;
            crate::local_relay::ingest(&events).await;
            out.extend(events);
        }
    }
    client.disconnect().await;
    if !success {
        return Err("relay_query_failed".into());
    }
    Ok(out.into_iter().collect())
}

pub async fn fetch_account_community_lists(
    pubkey_hex: String,
    relays: Vec<String>,
) -> Result<
    (
        Vec<Event>,
        Vec<Event>,
        Vec<Event>,
        Vec<Event>,
        Vec<Event>,
        Vec<Event>,
    ),
    String,
> {
    let pk = PublicKey::from_hex(&pubkey_hex).map_err(|e| e.to_string())?;
    let follow_filter = Filter::new()
        .kind(Kind::from_u16(KIND_MEDIA_FOLLOW_SET))
        .author(pk)
        .limit(5);
    let mute_filter = Filter::new()
        .kind(Kind::from_u16(KIND_MUTE_LIST))
        .author(pk)
        .limit(5);
    let report_filter = Filter::new()
        .kind(Kind::from_u16(KIND_REPORT))
        .author(pk)
        .limit(100);
    let playlist_filter = Filter::new()
        .kind(Kind::from_u16(30005))
        .author(pk)
        .limit(50);
    let reaction_filter = Filter::new()
        .kind(Kind::from_u16(KIND_REACTION))
        .author(pk)
        .limit(100);
    let deletion_filter = Filter::new().kind(Kind::from_u16(5)).author(pk).limit(100);

    let events = fetch_filters_once(
        &relays,
        vec![
            follow_filter,
            mute_filter,
            report_filter,
            playlist_filter,
            reaction_filter,
            deletion_filter,
        ],
        5,
    )
    .await?;

    let mut follows = Vec::new();
    let mut mutes = Vec::new();
    let mut reports = Vec::new();
    let mut playlists = Vec::new();
    let mut reactions = Vec::new();
    let mut deletions = Vec::new();
    for ev in events {
        match ev.kind.as_u16() {
            KIND_MEDIA_FOLLOW_SET => follows.push(ev),
            KIND_MUTE_LIST => mutes.push(ev),
            KIND_REPORT => reports.push(ev),
            30005 => playlists.push(ev),
            KIND_REACTION => reactions.push(ev),
            5 => deletions.push(ev),
            _ => {}
        }
    }
    Ok((follows, mutes, reports, playlists, reactions, deletions))
}

pub async fn fetch_kind3_events(
    pubkey_hex: String,
    relays: Vec<String>,
) -> Result<Vec<Event>, String> {
    let pk = PublicKey::from_hex(&pubkey_hex).map_err(|e| e.to_string())?;
    let filter = Filter::new()
        .kind(Kind::from_u16(KIND_CONTACTS))
        .author(pk)
        .limit(5);
    fetch_filters_once(&relays, vec![filter], 5).await
}

/// Fetches NIP-65 `kind 10002` relay list events for a batch of author pubkeys.
pub async fn fetch_nip65_relay_lists(
    pubkeys: Vec<String>,
    relays: Vec<String>,
) -> Result<Vec<Event>, String> {
    let pks: Vec<PublicKey> = pubkeys
        .iter()
        .filter_map(|pk| PublicKey::from_hex(pk.trim()).ok())
        .collect();
    if pks.is_empty() {
        return Ok(Vec::new());
    }
    let filter = Filter::new()
        .kind(Kind::from_u16(crate::community::outbox::KIND_RELAY_LIST))
        .authors(pks)
        .limit(pubkeys.len().saturating_mul(2).max(5));
    fetch_filters_once(&relays, vec![filter], 5).await
}

/// Fetches NIP-51 `kind 10000` mute list events for `pubkey_hex` from `relays`
/// (typically `outbox::private_list_relays`, with Private Relays highest priority).
pub async fn fetch_mute_list_events(
    pubkey_hex: String,
    relays: Vec<String>,
) -> Result<Vec<Event>, String> {
    let pk = PublicKey::from_hex(&pubkey_hex).map_err(|e| e.to_string())?;
    let filter = Filter::new()
        .kind(Kind::from_u16(KIND_MUTE_LIST))
        .author(pk)
        .limit(5);
    fetch_filters_once(&relays, vec![filter], 5).await
}

pub async fn fetch_comments_and_reactions(
    video_ref: VideoRef,
    relays: Vec<String>,
) -> Result<(Vec<Event>, Vec<Event>), String> {
    // Last line of defence: an id that is a file path never leaves the device.
    if video_ref.event_id.starts_with("file:") {
        return Ok((Vec::new(), Vec::new()));
    }
    let filters = crate::local_relay::interaction_filters(&video_ref);
    let mut events = fetch_filters_once(&relays, filters.clone(), 4).await?;
    // A deletion points to the interaction, not necessarily to the video. Include
    // locally known interactions that may have disappeared from upstream results.
    let mut targets: std::collections::BTreeSet<_> = events.iter().map(|e| e.id).collect();
    for filter in filters {
        targets.extend(
            crate::local_relay::cached(filter)
                .await
                .into_iter()
                .map(|e| e.id),
        );
    }
    let ids: Vec<_> = targets.into_iter().collect();
    if !ids.is_empty() {
        let deletions = ids
            .chunks(100)
            .map(|chunk| {
                Filter::new()
                    .kind(Kind::from_u16(5))
                    .events(chunk.iter().copied())
                    .limit(100)
            })
            .collect();
        if let Ok(found) = fetch_filters_once(&relays, deletions, 4).await {
            events.extend(found);
        }
    }
    let comments = events
        .iter()
        .filter(|e| e.kind.as_u16() != 7)
        .cloned()
        .collect();
    Ok((
        comments,
        events
            .into_iter()
            .filter(|e| matches!(e.kind.as_u16(), 5 | 7))
            .collect(),
    ))
}

pub async fn fetch_live_streams(relays: Vec<String>, now_secs: u64) -> Result<Vec<Event>, String> {
    let filter = build_live_discovery_filter(now_secs);
    fetch_filters_once(&relays, vec![filter], 5).await
}

pub async fn fetch_available_presets(
    relays: Vec<String>,
    user_pubkey: Option<String>,
) -> Result<Vec<ModerationPreset>, String> {
    let d_tag = SingleLetterTag::from_char('d').map_err(|err| err.to_string())?;
    let filter = Filter::new()
        .kind(Kind::from_u16(KIND_APP_DATA))
        .custom_tag(d_tag, PRESET_D_TAG)
        .limit(100);
    let events = fetch_filters_once(&relays, vec![filter], 6).await?;
    Ok(collect_presets_by_author(&events, user_pubkey.as_deref()))
}

pub async fn fetch_live_chat(
    stream_address: String,
    until: Option<u64>,
    relays: Vec<String>,
) -> Result<Vec<Event>, String> {
    let filter = build_live_chat_filter(&stream_address, until, INITIAL_CHAT_LIMIT);
    let _ = SingleLetterTag::from_char('a');
    fetch_filters_once(&relays, vec![filter], 4).await
}

/// Sends new chat events of a stream until the receiver is dropped. The client reconnects
/// and subscribes again by itself.
pub async fn follow_live_chat(
    stream_address: String,
    relays: Vec<String>,
    events: tokio::sync::mpsc::UnboundedSender<Event>,
) {
    use futures::StreamExt;
    let client = Client::default();
    for url in filter_ws_relays(&relays) {
        let _ = client.add_relay(url).await;
    }
    client.connect().await;
    let mut notifications = client.notifications();
    // Overlaps with the history request; the chat drops duplicates.
    let since = nostr_sdk::prelude::Timestamp::from(now_unix_secs().saturating_sub(60));
    let filter = build_live_chat_filter(&stream_address, None, INITIAL_CHAT_LIMIT)
        .kind(nostr_sdk::prelude::Kind::from_u16(
            crate::live::raid::KIND_RAID,
        ))
        .since(since);
    if let Err(err) = client.subscribe(filter).await {
        eprintln!("[live-chat] subscription failed: {err}");
    }
    loop {
        tokio::select! {
            () = events.closed() => break,
            notification = notifications.next() => match notification {
                Some(nostr_sdk::prelude::ClientNotification::Event { event, .. }) => {
                    if events.send((*event).clone()).is_err() {
                        break;
                    }
                }
                Some(_) => {}
                None => break,
            },
        }
    }
    client.disconnect().await;
}

pub async fn fetch_subscriptions_videos_simple(
    followed_pubkeys: Vec<String>,
    relays: Vec<String>,
    blossom_servers: Vec<String>,
) -> Result<Vec<VideoItem>, String> {
    if followed_pubkeys.is_empty() {
        return Ok(Vec::new());
    }
    let filters = crate::local_relay::subscription_filters(&followed_pubkeys);
    if filters.is_empty() {
        return Ok(vec![]);
    }
    let events = fetch_filters_once(&relays, filters, 6).await?;
    let mut items = Vec::new();
    for ev in &events {
        if let Some(item) = crate::nostr_feed::parse_video_event_public(ev, false, &blossom_servers)
        {
            items.push(item);
        }
    }
    Ok(items)
}

const SEND_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// One slow relay holds up the result of all others, retry included.
const TOTAL_SEND_TIMEOUT: Duration = Duration::from_secs(8);

/// A relay that answered "no" repeats itself; a dead socket or a slow answer is worth
/// one more try on a fresh connection.
fn retry_on_own_connection(kind: ErrorKind) -> bool {
    !matches!(kind, ErrorKind::Rejected)
}

fn state_from_error(err: &nostr_sdk::prelude::Error) -> RelayDeliveryState {
    match err.kind() {
        ErrorKind::Timeout => RelayDeliveryState::Timeout,
        _ => RelayDeliveryState::Failed {
            reason: err.to_string(),
        },
    }
}

/// A relay counts as confirmed only if it is among the successes of the send.
fn state_from_output<S>(output: &Output<EventId, S>) -> RelayDeliveryState {
    if !output.success.is_empty() {
        return RelayDeliveryState::Confirmed;
    }
    RelayDeliveryState::Failed {
        reason: output
            .failed
            .values()
            .next()
            .cloned()
            .unwrap_or_else(|| "no_response".to_string()),
    }
}

/// Sends over the pooled connection; `None` if the pool holds no live connection to `url`.
async fn send_pooled(event: &Event, url: &str) -> Option<Result<(), nostr_sdk::prelude::Error>> {
    let relay = crate::nostr_feed::pool::connected_relay(url).await?;
    Some(
        relay
            .send_event(event)
            .ok_timeout(SEND_TIMEOUT)
            .await
            .map(drop),
    )
}

async fn send_own(event: &Event, url: &str) -> RelayDeliveryState {
    let client = Client::default();
    if client.add_relay(url).await.is_err() {
        return RelayDeliveryState::Failed {
            reason: "invalid_relay".to_string(),
        };
    }
    // Without waiting, the send runs before the socket is up and fails at once.
    client.connect().and_wait(CONNECT_TIMEOUT).await;
    let state = match tokio::time::timeout(SEND_TIMEOUT, client.send_event(event)).await {
        Ok(Ok(output)) => state_from_output(&output),
        Ok(Err(err)) => state_from_error(&err),
        Err(_) => RelayDeliveryState::Timeout,
    };
    client.disconnect().await;
    state
}

async fn send_to_relay(event: &Event, url: &str) -> RelayDeliveryState {
    match send_pooled(event, url).await {
        Some(Ok(())) => return RelayDeliveryState::Confirmed,
        Some(Err(err)) if !retry_on_own_connection(err.kind()) => return state_from_error(&err),
        _ => {}
    }
    send_own(event, url).await
}

pub async fn publish_event_per_relay(
    event: Event,
    relays: Vec<String>,
) -> Vec<(String, RelayDeliveryState)> {
    let urls = filter_ws_relays(&relays);
    // All relays in parallel: total latency is the slowest relay, not the sum.
    let event_ref = &event;
    let results: Vec<(String, RelayDeliveryState)> =
        futures::future::join_all(urls.into_iter().map(|url| async move {
            let state = tokio::time::timeout(TOTAL_SEND_TIMEOUT, send_to_relay(event_ref, &url))
                .await
                .unwrap_or(RelayDeliveryState::Timeout);
            (url, state)
        }))
        .await;
    if results
        .iter()
        .any(|(_, s)| matches!(s, RelayDeliveryState::Confirmed))
    {
        crate::local_relay::ingest([&event]).await;
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::{SinkExt, StreamExt};
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, RelayUrl, Tag, Timestamp};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio_tungstenite::tungstenite::Message;

    /// A relay with an empty history that sends one chat message after EOSE.
    #[tokio::test]
    async fn chat_messages_arrive_while_the_stream_is_open() {
        let address = "30311:abc:stream";
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let message = EventBuilder::new(Kind::from_u16(1311), "hello")
            .tag(Tag::parse(["a", address]).unwrap())
            .custom_created_at(Timestamp::now())
            .finalize(&Keys::generate())
            .unwrap();
        let sent = serde_json::to_value(&message).unwrap();
        let relay = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            while let Some(Ok(frame)) = socket.next().await {
                let Message::Text(text) = frame else { continue };
                let request: serde_json::Value = serde_json::from_str(&text).unwrap();
                if request[0] != "REQ" {
                    continue;
                }
                assert_eq!(request[2]["#a"][0], address);
                let kinds = request[2]["kinds"].as_array().unwrap();
                for kind in [1311, 1312, 9735] {
                    assert!(kinds.contains(&serde_json::json!(kind)));
                }
                for reply in [
                    serde_json::json!(["EOSE", request[1]]),
                    serde_json::json!(["EVENT", request[1], sent]),
                ] {
                    let frame = Message::Text(reply.to_string().into());
                    socket.send(frame).await.unwrap();
                }
            }
        });

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let follow = tokio::spawn(follow_live_chat(address.into(), vec![url], tx));
        let limit = Duration::from_secs(10);
        let received = tokio::time::timeout(limit, rx.recv()).await.unwrap();
        assert_eq!(received.unwrap().id, message.id);

        // Closing the stream ends the subscription and the connection.
        drop(rx);
        tokio::time::timeout(limit, follow).await.unwrap().unwrap();
        tokio::time::timeout(limit, relay).await.unwrap().unwrap();
    }

    /// Test relay answering every EVENT with `OK <accept>`; counts connections and events.
    async fn ok_relay(accept: bool) -> (String, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (connections, events) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (c, e) = (connections.clone(), events.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                c.fetch_add(1, Ordering::SeqCst);
                let e = e.clone();
                tokio::spawn(async move {
                    let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                    while let Some(Ok(frame)) = socket.next().await {
                        let Message::Text(text) = frame else { continue };
                        let request: serde_json::Value = serde_json::from_str(&text).unwrap();
                        let reply = match request[0].as_str() {
                            Some("EVENT") => {
                                e.fetch_add(1, Ordering::SeqCst);
                                let msg = if accept { "" } else { "blocked: no thanks" };
                                serde_json::json!(["OK", request[1]["id"], accept, msg])
                            }
                            Some("REQ") => serde_json::json!(["EOSE", request[1]]),
                            _ => continue,
                        };
                        let frame = Message::Text(reply.to_string().into());
                        if socket.send(frame).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        (url, connections, events)
    }

    fn note() -> Event {
        EventBuilder::new(Kind::from_u16(1), "hi")
            .custom_created_at(Timestamp::now())
            .finalize(&Keys::generate())
            .unwrap()
    }

    #[tokio::test]
    async fn publish_reports_each_relay_and_rejection_is_not_confirmed() {
        let (good, _, good_events) = ok_relay(true).await;
        let (bad, _, bad_events) = ok_relay(false).await;
        let dead = "ws://127.0.0.1:1".to_string();
        let result =
            publish_event_per_relay(note(), vec![good.clone(), bad.clone(), dead.clone()]).await;
        let state = |url: &String| result.iter().find(|(u, _)| u == url).unwrap().1.clone();
        assert_eq!(state(&good), RelayDeliveryState::Confirmed);
        match state(&bad) {
            RelayDeliveryState::Failed { reason } => assert!(reason.contains("blocked")),
            other => panic!("rejection must not count as sent: {other:?}"),
        }
        assert!(matches!(
            state(&dead),
            RelayDeliveryState::Failed { .. } | RelayDeliveryState::Timeout
        ));
        assert_eq!(good_events.load(Ordering::SeqCst), 1);
        assert_eq!(bad_events.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn publish_reuses_a_pooled_connection_and_does_not_repeat_a_rejection() {
        let (good, good_conns, good_events) = ok_relay(true).await;
        let (bad, bad_conns, bad_events) = ok_relay(false).await;
        let pool = crate::nostr_feed::pool::ScopedClient::new();
        for url in [&good, &bad] {
            pool.add_relay(url).await.unwrap();
        }
        pool.connect_and_wait(Duration::from_secs(4)).await;
        assert_eq!(good_conns.load(Ordering::SeqCst), 1);

        let result = publish_event_per_relay(note(), vec![good.clone(), bad.clone()]).await;
        assert_eq!(result[0].1, RelayDeliveryState::Confirmed);
        assert!(matches!(result[1].1, RelayDeliveryState::Failed { .. }));
        // No second socket, and the refusal was not sent again on a fresh one.
        assert_eq!(good_conns.load(Ordering::SeqCst), 1);
        assert_eq!(bad_conns.load(Ordering::SeqCst), 1);
        assert_eq!(good_events.load(Ordering::SeqCst), 1);
        assert_eq!(bad_events.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn filters_are_packed_by_count_and_size() {
        let filter = |n: u64| Filter::new().kind(Kind::from_u16(1)).limit(n as usize);
        let many: Vec<Filter> = (0..25).map(filter).collect();
        let sizes: Vec<usize> = pack_filters(many, 10, usize::MAX)
            .iter()
            .map(Vec::len)
            .collect();
        assert_eq!(sizes, vec![10, 10, 5]);

        let one = serde_json::to_string(&filter(1)).unwrap().len();
        let by_bytes = pack_filters((0..5).map(filter).collect(), 10, one * 2);
        assert_eq!(by_bytes.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2, 1]);

        // A filter over the limit is never dropped.
        let big = Filter::new().ids((0..50).map(|n| EventId::from_byte_array([n; 32])));
        let packs = pack_filters(vec![filter(1), big, filter(2)], 10, one * 2);
        assert_eq!(packs.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 1]);
        assert!(pack_filters(Vec::new(), 10, 100).is_empty());
    }

    #[test]
    fn only_a_refusal_is_not_repeated_on_a_fresh_connection() {
        assert!(!retry_on_own_connection(ErrorKind::Rejected));
        for kind in [ErrorKind::Timeout, ErrorKind::State, ErrorKind::Transport] {
            assert!(retry_on_own_connection(kind));
        }
    }

    #[test]
    fn output_confirms_only_a_successful_relay() {
        let url = RelayUrl::parse("wss://r.example.com").unwrap();
        let mut output: Output<EventId> = Output::new(EventId::from_byte_array([0; 32]));
        assert!(matches!(
            state_from_output(&output),
            RelayDeliveryState::Failed { .. }
        ));
        output.failed.insert(url.clone(), "blocked: x".into());
        assert_eq!(
            state_from_output(&output),
            RelayDeliveryState::Failed {
                reason: "blocked: x".into()
            }
        );
        output.success.insert(url, ());
        assert_eq!(state_from_output(&output), RelayDeliveryState::Confirmed);
    }
}
