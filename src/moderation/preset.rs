#![allow(dead_code)]

use anyhow::{Result, anyhow};
use nostr_sdk::prelude::Event;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const KIND_APP_DATA: u16 = 30078;
pub const PRESET_D_TAG: &str = "nostube-presets";
pub const SUPPORTED_PRESET_VERSION: u32 = 1;

/// Official Nostube admin preset pubkey (matches `apps/web` / `@nostube/core/preset`).
pub const DEFAULT_PRESET_PUBKEY: &str =
    "7e3decf0396b7b2e35fe26bbf46306f19a3ae34f73726f306f45390c96dd0c94";

/// Former default personal key; saved selections migrate automatically to `DEFAULT_PRESET_PUBKEY`.
const LEGACY_DEFAULT_PRESET_PUBKEY: &str =
    "b7c6f6915cfa9a62fff6a1f02604de88c23c6c6c6d1b8f62c7cc10749f307e81";

/// Discovery relays used by the Nostube web app (`presetRelays` + `METADATA_RELAYS`).
pub const PRESET_DISCOVERY_RELAYS: &[&str] = &[
    "wss://relay.nostu.be",
    "wss://relay.divine.video",
    "wss://relay.primal.net",
    "wss://nos.lol",
    "wss://offchain.pub",
    "wss://nostr.wine",
    "wss://purplepag.es",
];

/// Effective preset pubkey for a saved selection: unset, blank, or legacy default -> official default.
pub fn effective_preset_pubkey(selected: Option<&str>) -> String {
    match selected.map(str::trim).filter(|s| !s.is_empty()) {
        None => DEFAULT_PRESET_PUBKEY.to_string(),
        Some(raw) => {
            let lower = raw.to_ascii_lowercase();
            if lower == LEGACY_DEFAULT_PRESET_PUBKEY {
                DEFAULT_PRESET_PUBKEY.to_string()
            } else {
                lower
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModerationPreset {
    pub pubkey: String,
    #[serde(default = "default_preset_version")]
    pub version: u32,
    #[serde(default = "default_preset_name")]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub default_relays: Vec<String>,
    #[serde(default)]
    pub default_blossom_proxy: Option<String>,
    pub blocked_pubkeys: HashSet<String>,
    pub blocked_event_ids: HashSet<String>,
    pub nsfw_pubkeys: HashSet<String>,
    pub nsfw_event_ids: HashSet<String>,
    pub nsfw_tags: HashSet<String>,
    pub created_at: u64,
}

fn default_preset_version() -> u32 {
    SUPPORTED_PRESET_VERSION
}

fn default_preset_name() -> String {
    "Unnamed Preset".to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresetStatus {
    Loaded,
    CachedFallback,
    Unavailable { reason: String },
}

#[derive(Debug, Default, Deserialize)]
struct RawPresetContent {
    #[serde(default = "default_preset_version")]
    version: u32,
    #[serde(default, alias = "defaultRelays")]
    default_relays: Vec<String>,
    #[serde(default, alias = "defaultBlossomProxy")]
    default_blossom_proxy: Option<String>,
    #[serde(default, alias = "blockedPubkeys")]
    blocked_pubkeys: Vec<String>,
    #[serde(default, alias = "blockedEventIds", alias = "blockedEvents")]
    blocked_event_ids: Vec<String>,
    #[serde(default, alias = "nsfwPubkeys")]
    nsfw_pubkeys: Vec<String>,
    #[serde(default, alias = "nsfwEventIds", alias = "nsfwEvents")]
    nsfw_event_ids: Vec<String>,
    #[serde(default, alias = "nsfwTags")]
    nsfw_tags: Vec<String>,
}

fn normalize_hex_set(values: impl IntoIterator<Item = String>) -> HashSet<String> {
    values
        .into_iter()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .collect()
}

fn normalize_tag_set(values: impl IntoIterator<Item = String>) -> HashSet<String> {
    values
        .into_iter()
        .map(|value| value.trim().trim_start_matches('#').to_lowercase())
        .filter(|value| !value.is_empty())
        .collect()
}

fn validate_version(version: u32) -> Result<(), String> {
    if version == SUPPORTED_PRESET_VERSION {
        Ok(())
    } else {
        Err(format!(
            "unsupported preset version {version} (expected {SUPPORTED_PRESET_VERSION})"
        ))
    }
}

fn first_tag_value<'a>(event: &'a Event, name: &str) -> Option<&'a str> {
    event
        .tags
        .iter()
        .find(|tag| tag.as_slice().first().map(String::as_str) == Some(name))
        .and_then(|tag| tag.as_slice().get(1).map(String::as_str))
}

fn parse_preset_event_inner(event: &Event) -> Result<ModerationPreset, String> {
    let kind = event.kind.as_u16();
    if kind != KIND_APP_DATA {
        return Err(format!(
            "invalid preset event kind {kind} (expected {KIND_APP_DATA})"
        ));
    }

    let d_tag = first_tag_value(event, "d");
    if d_tag != Some(PRESET_D_TAG) {
        return Err(format!(
            "invalid preset d tag {d_tag:?} (expected {PRESET_D_TAG:?})"
        ));
    }

    let raw: RawPresetContent = serde_json::from_str(&event.content)
        .map_err(|err| format!("invalid preset JSON: {err}"))?;
    validate_version(raw.version)?;

    let name = first_tag_value(event, "name")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(default_preset_name);
    let description = first_tag_value(event, "description")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let default_relays = raw
        .default_relays
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let default_blossom_proxy = raw
        .default_blossom_proxy
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    Ok(ModerationPreset {
        pubkey: event.pubkey.to_hex().to_ascii_lowercase(),
        version: raw.version,
        name,
        description,
        default_relays,
        default_blossom_proxy,
        blocked_pubkeys: normalize_hex_set(raw.blocked_pubkeys),
        blocked_event_ids: normalize_hex_set(raw.blocked_event_ids),
        nsfw_pubkeys: normalize_hex_set(raw.nsfw_pubkeys),
        nsfw_event_ids: normalize_hex_set(raw.nsfw_event_ids),
        nsfw_tags: normalize_tag_set(raw.nsfw_tags),
        created_at: event.created_at.as_secs(),
    })
}

pub fn parse_preset_event(
    event: &Event,
    expected_pubkey: &str,
) -> Result<ModerationPreset, String> {
    let expected = expected_pubkey.trim().to_ascii_lowercase();
    let actual = event.pubkey.to_hex().to_ascii_lowercase();
    if expected.is_empty() || actual != expected {
        return Err(format!(
            "preset author mismatch: got {actual}, expected {expected}"
        ));
    }
    parse_preset_event_inner(event)
}

/// Parses all valid kind 30078 (`d="nostube-presets"`) events, deduplicates by author pubkey
/// keeping the newest `created_at`, and sorts default first, then `user_pubkey`, then newest first.
pub fn collect_presets_by_author(
    events: &[Event],
    user_pubkey: Option<&str>,
) -> Vec<ModerationPreset> {
    let mut by_pubkey: HashMap<String, ModerationPreset> = HashMap::new();
    for event in events {
        if let Ok(preset) = parse_preset_event_inner(event) {
            let replace = match by_pubkey.get(&preset.pubkey) {
                None => true,
                Some(existing) => preset.created_at > existing.created_at,
            };
            if replace {
                by_pubkey.insert(preset.pubkey.clone(), preset);
            }
        }
    }

    let user_lower = user_pubkey
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut list: Vec<ModerationPreset> = by_pubkey.into_values().collect();
    list.sort_by(|a, b| {
        let a_default = a.pubkey == DEFAULT_PRESET_PUBKEY;
        let b_default = b.pubkey == DEFAULT_PRESET_PUBKEY;
        if a_default != b_default {
            return if a_default {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            };
        }
        if let Some(ref user) = user_lower {
            let a_user = &a.pubkey == user;
            let b_user = &b.pubkey == user;
            if a_user != b_user {
                return if a_user {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                };
            }
        }
        b.created_at.cmp(&a.created_at)
    });
    list
}

pub fn select_latest_preset(
    events: &[Event],
    expected_pubkey: &str,
) -> Result<ModerationPreset, String> {
    let mut best: Option<ModerationPreset> = None;
    let mut last_error: Option<String> = None;

    for event in events {
        match parse_preset_event(event, expected_pubkey) {
            Ok(preset) => {
                if best
                    .as_ref()
                    .is_none_or(|current| preset.created_at > current.created_at)
                {
                    best = Some(preset);
                }
            }
            Err(err) => last_error = Some(err),
        }
    }

    best.ok_or_else(|| last_error.unwrap_or_else(|| "no preset events found".to_string()))
}

pub fn serialize_preset_cache(preset: &ModerationPreset) -> Result<String> {
    validate_version(preset.version).map_err(|msg| anyhow!(msg))?;
    serde_json::to_string_pretty(preset).map_err(|err| anyhow!("failed to serialize preset: {err}"))
}

pub fn deserialize_preset_cache(json: &str) -> Result<ModerationPreset> {
    let mut preset: ModerationPreset =
        serde_json::from_str(json).map_err(|err| anyhow!("failed to deserialize preset: {err}"))?;
    validate_version(preset.version).map_err(|msg| anyhow!(msg))?;
    preset.pubkey = preset.pubkey.trim().to_ascii_lowercase();
    preset.blocked_pubkeys = normalize_hex_set(preset.blocked_pubkeys);
    preset.blocked_event_ids = normalize_hex_set(preset.blocked_event_ids);
    preset.nsfw_pubkeys = normalize_hex_set(preset.nsfw_pubkeys);
    preset.nsfw_event_ids = normalize_hex_set(preset.nsfw_event_ids);
    preset.nsfw_tags = normalize_tag_set(preset.nsfw_tags);
    Ok(preset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};

    fn build_preset_event(
        keys: &Keys,
        kind: u16,
        d_tag: &str,
        created_at: u64,
        content: &str,
    ) -> Event {
        EventBuilder::new(Kind::from_u16(kind), content)
            .tag(Tag::identifier(d_tag))
            .custom_created_at(Timestamp::from(created_at))
            .finalize(keys)
            .expect("sign preset event")
    }

    #[test]
    fn parse_valid_preset_normalizes_hex_and_tags() {
        let keys = Keys::generate();
        let pubkey_hex = keys.public_key().to_hex();
        let content = r##"{
            "version": 1,
            "blockedPubkeys": ["  ABCDEF01 ", ""],
            "blockedEvents": ["DEADbeef"],
            "nsfw_pubkeys": ["1234ABCD"],
            "nsfw_event_ids": ["99AAbb"],
            "nsfw_tags": ["  NSFW ", "#Adult", ""]
        }"##;
        let event = build_preset_event(&keys, KIND_APP_DATA, PRESET_D_TAG, 1_700_000_000, content);

        let preset = parse_preset_event(&event, &pubkey_hex.to_uppercase()).expect("valid preset");

        assert_eq!(preset.pubkey, pubkey_hex);
        assert_eq!(preset.version, 1);
        assert_eq!(preset.created_at, 1_700_000_000);
        assert!(preset.blocked_pubkeys.contains("abcdef01"));
        assert_eq!(preset.blocked_pubkeys.len(), 1);
        assert!(preset.blocked_event_ids.contains("deadbeef"));
        assert!(preset.nsfw_pubkeys.contains("1234abcd"));
        assert!(preset.nsfw_event_ids.contains("99aabb"));
        assert!(preset.nsfw_tags.contains("nsfw"));
        assert!(preset.nsfw_tags.contains("adult"));
        assert_eq!(preset.nsfw_tags.len(), 2);
    }

    #[test]
    fn parse_preset_rejects_wrong_kind_d_tag_author_json_and_version() {
        let author = Keys::generate();
        let other = Keys::generate();
        let expected = author.public_key().to_hex();
        let valid_json = r#"{"version": 1}"#;

        let wrong_kind = build_preset_event(&author, 1, PRESET_D_TAG, 100, valid_json);
        assert!(parse_preset_event(&wrong_kind, &expected).is_err());

        let wrong_d = build_preset_event(&author, KIND_APP_DATA, "other-d", 100, valid_json);
        assert!(parse_preset_event(&wrong_d, &expected).is_err());

        let wrong_author = build_preset_event(&other, KIND_APP_DATA, PRESET_D_TAG, 100, valid_json);
        assert!(parse_preset_event(&wrong_author, &expected).is_err());

        let bad_json = build_preset_event(&author, KIND_APP_DATA, PRESET_D_TAG, 100, "{not json");
        assert!(parse_preset_event(&bad_json, &expected).is_err());

        let unsupported_version = build_preset_event(
            &author,
            KIND_APP_DATA,
            PRESET_D_TAG,
            100,
            r#"{"version": 2}"#,
        );
        assert!(parse_preset_event(&unsupported_version, &expected).is_err());
    }

    #[test]
    fn select_latest_preset_picks_newest_valid_event() {
        let author = Keys::generate();
        let other = Keys::generate();
        let expected = author.public_key().to_hex();

        let older = build_preset_event(
            &author,
            KIND_APP_DATA,
            PRESET_D_TAG,
            100,
            r#"{"version": 1, "blocked_pubkeys": ["aaa"]}"#,
        );
        let newer_valid = build_preset_event(
            &author,
            KIND_APP_DATA,
            PRESET_D_TAG,
            200,
            r#"{"version": 1, "blocked_pubkeys": ["bbb"]}"#,
        );
        let newest_wrong_author = build_preset_event(
            &other,
            KIND_APP_DATA,
            PRESET_D_TAG,
            300,
            r#"{"version": 1, "blocked_pubkeys": ["ccc"]}"#,
        );
        let newest_bad_version = build_preset_event(
            &author,
            KIND_APP_DATA,
            PRESET_D_TAG,
            400,
            r#"{"version": 99}"#,
        );

        let selected = select_latest_preset(
            &[older, newest_wrong_author, newer_valid, newest_bad_version],
            &expected,
        )
        .expect("latest valid preset");

        assert_eq!(selected.created_at, 200);
        assert!(selected.blocked_pubkeys.contains("bbb"));
        assert!(!selected.blocked_pubkeys.contains("ccc"));
        assert!(select_latest_preset(&[], &expected).is_err());
    }

    #[test]
    fn preset_cache_round_trip_and_rejects_unsupported_version() {
        let mut preset = ModerationPreset {
            pubkey: "ABCDEF".to_string(),
            version: SUPPORTED_PRESET_VERSION,
            name: "Test Preset".to_string(),
            description: Some("Desc".to_string()),
            default_relays: vec!["wss://relay.nostu.be".to_string()],
            default_blossom_proxy: None,
            blocked_pubkeys: HashSet::from(["11AA".to_string()]),
            blocked_event_ids: HashSet::from(["22BB".to_string()]),
            nsfw_pubkeys: HashSet::from(["33CC".to_string()]),
            nsfw_event_ids: HashSet::from(["44DD".to_string()]),
            nsfw_tags: HashSet::from(["NSFW".to_string()]),
            created_at: 1_700_000_042,
        };

        let json = serialize_preset_cache(&preset).expect("serialize");
        let restored = deserialize_preset_cache(&json).expect("deserialize");
        assert_eq!(restored.pubkey, "abcdef");
        assert!(restored.blocked_pubkeys.contains("11aa"));
        assert!(restored.blocked_event_ids.contains("22bb"));
        assert!(restored.nsfw_pubkeys.contains("33cc"));
        assert!(restored.nsfw_event_ids.contains("44dd"));
        assert!(restored.nsfw_tags.contains("nsfw"));
        assert_eq!(restored.created_at, 1_700_000_042);

        preset.version = 2;
        assert!(serialize_preset_cache(&preset).is_err());
        let bad_cache = json.replace("\"version\": 1", "\"version\": 2");
        assert!(deserialize_preset_cache(&bad_cache).is_err());
    }

    #[test]
    fn parses_web_app_preset_without_version_field_and_reads_tags() {
        let keys = Keys::generate();
        let pubkey_hex = keys.public_key().to_hex();
        let content = r#"{
            "defaultRelays": ["wss://relay.nostu.be"],
            "defaultBlossomProxy": "https://cdn.example",
            "blockedPubkeys": ["DEADbeef"],
            "nsfwPubkeys": ["1234ABCD", "5678ef01"],
            "blockedEvents": ["99aabb"]
        }"#;
        let event = EventBuilder::new(Kind::from_u16(KIND_APP_DATA), content)
            .tag(Tag::identifier(PRESET_D_TAG))
            .tag(Tag::parse(["name", "Nostube Default"]).unwrap())
            .tag(Tag::parse(["description", "Curated list"]).unwrap())
            .custom_created_at(Timestamp::from(1_750_000_000))
            .finalize(&keys)
            .expect("sign preset event");

        let preset = parse_preset_event(&event, &pubkey_hex).expect("web preset parses");
        assert_eq!(preset.version, SUPPORTED_PRESET_VERSION);
        assert_eq!(preset.name, "Nostube Default");
        assert_eq!(preset.description.as_deref(), Some("Curated list"));
        assert_eq!(preset.default_relays, vec!["wss://relay.nostu.be"]);
        assert_eq!(
            preset.default_blossom_proxy.as_deref(),
            Some("https://cdn.example")
        );
        assert!(preset.blocked_pubkeys.contains("deadbeef"));
        assert!(preset.blocked_event_ids.contains("99aabb"));
        assert_eq!(preset.nsfw_pubkeys.len(), 2);
        assert!(preset.nsfw_pubkeys.contains("1234abcd"));
        assert!(preset.nsfw_pubkeys.contains("5678ef01"));
    }

    #[test]
    fn effective_preset_pubkey_migrates_unset_and_legacy_default() {
        assert_eq!(effective_preset_pubkey(None), DEFAULT_PRESET_PUBKEY);
        assert_eq!(effective_preset_pubkey(Some("  ")), DEFAULT_PRESET_PUBKEY);
        assert_eq!(
            effective_preset_pubkey(Some(LEGACY_DEFAULT_PRESET_PUBKEY)),
            DEFAULT_PRESET_PUBKEY
        );
        assert_eq!(effective_preset_pubkey(Some("ABCDEF")), "abcdef");
    }

    #[test]
    fn collect_presets_deduplicates_by_pubkey_and_sorts_newest_first() {
        let a = Keys::generate();
        let b = Keys::generate();
        let a_old = build_preset_event(
            &a,
            KIND_APP_DATA,
            PRESET_D_TAG,
            100,
            r#"{"nsfwPubkeys":["111"]}"#,
        );
        let a_new = build_preset_event(
            &a,
            KIND_APP_DATA,
            PRESET_D_TAG,
            300,
            r#"{"nsfwPubkeys":["222"]}"#,
        );
        let b_mid = build_preset_event(
            &b,
            KIND_APP_DATA,
            PRESET_D_TAG,
            200,
            r#"{"nsfwPubkeys":["333"]}"#,
        );

        let list =
            collect_presets_by_author(&[a_old, b_mid, a_new], Some(&b.public_key().to_hex()));
        assert_eq!(list.len(), 2);
        // user's preset (b) sorted before a since neither is DEFAULT_PRESET_PUBKEY
        assert_eq!(list[0].pubkey, b.public_key().to_hex());
        assert_eq!(list[1].pubkey, a.public_key().to_hex());
        assert!(list[1].nsfw_pubkeys.contains("222"));
        assert!(!list[1].nsfw_pubkeys.contains("111"));
    }
}
