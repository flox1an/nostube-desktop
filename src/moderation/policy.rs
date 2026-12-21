#![allow(dead_code)]

use crate::moderation::preset::{ModerationPreset, PresetStatus};
use crate::settings::NsfwFilter;
use std::collections::HashSet;

pub const DEFAULT_NSFW_TAGS: &[&str] = &["nsfw", "porn", "adult", "18+"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModerationSurface {
    Feed,
    Search,
    Subscriptions,
    Profile,
    DirectLink,
    Autoplay,
    Queue,
    Playlist,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModerationDecision {
    Allow,
    Warn { reason: String },
    Hide { reason: String },
    Block { reason: String },
}

#[derive(Clone, Debug)]
pub struct VideoModerationInput<'a> {
    pub event_id: &'a str,
    pub pubkey: &'a str,
    pub tags: &'a [String],
    pub content_warning: Option<&'a str>,
    pub alias_ids: &'a [String],
}

#[derive(Clone, Debug)]
pub struct ModerationPolicy {
    pub preset: Option<ModerationPreset>,
    pub preset_status: PresetStatus,
    pub nsfw_filter: NsfwFilter,
    pub age_confirmed: bool,
    pub self_reported_illegal_pubkeys: HashSet<String>,
    pub revealed_video_ids: HashSet<String>,
}

impl Default for ModerationPolicy {
    fn default() -> Self {
        Self {
            preset: None,
            preset_status: PresetStatus::Unavailable {
                reason: "No moderation preset loaded".to_string(),
            },
            nsfw_filter: NsfwFilter::Hide,
            age_confirmed: false,
            self_reported_illegal_pubkeys: HashSet::new(),
            revealed_video_ids: HashSet::new(),
        }
    }
}

fn normalize_id(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn normalize_tag(value: &str) -> String {
    value.trim().trim_start_matches('#').to_lowercase()
}

/// O(1) lookup. All moderation sets hold normalized entries (presets normalize on
/// parse/deserialize, reports and reveals normalize on insert), so a plain
/// `contains` on the normalized target is enough — no per-entry scan.
fn set_contains_normalized(set: &HashSet<String>, target: &str) -> bool {
    set.contains(target)
}

impl ModerationPolicy {
    fn blocked_pubkey_reason(&self, pubkey: &str) -> Option<&'static str> {
        let normalized = normalize_id(pubkey);
        if normalized.is_empty() {
            return None;
        }
        if set_contains_normalized(&self.self_reported_illegal_pubkeys, &normalized) {
            return Some("Author reported as illegal");
        }
        if let Some(preset) = &self.preset
            && set_contains_normalized(&preset.blocked_pubkeys, &normalized)
        {
            return Some("Author blocked by moderation preset");
        }
        None
    }

    fn blocked_event_reason(&self, event_id: &str, alias_ids: &[String]) -> Option<&'static str> {
        let preset = self.preset.as_ref()?;
        let normalized_id = normalize_id(event_id);
        if !normalized_id.is_empty()
            && set_contains_normalized(&preset.blocked_event_ids, &normalized_id)
        {
            return Some("Video blocked by moderation preset");
        }
        if alias_ids.iter().any(|alias| {
            let normalized = normalize_id(alias);
            !normalized.is_empty()
                && set_contains_normalized(&preset.blocked_event_ids, &normalized)
        }) {
            return Some("Video blocked by moderation preset");
        }
        None
    }

    fn nsfw_reason(&self, input: &VideoModerationInput<'_>) -> Option<String> {
        if let Some(cw) = input.content_warning {
            let trimmed = cw.trim();
            return Some(if trimmed.is_empty() {
                "Content warning".to_string()
            } else {
                format!("Content warning: {trimmed}")
            });
        }

        if let Some(preset) = &self.preset {
            let normalized_pubkey = normalize_id(input.pubkey);
            if !normalized_pubkey.is_empty()
                && set_contains_normalized(&preset.nsfw_pubkeys, &normalized_pubkey)
            {
                return Some("Author marked as NSFW by moderation preset".to_string());
            }

            let normalized_id = normalize_id(input.event_id);
            if !normalized_id.is_empty()
                && set_contains_normalized(&preset.nsfw_event_ids, &normalized_id)
            {
                return Some("Video marked as NSFW by moderation preset".to_string());
            }

            if input.alias_ids.iter().any(|alias| {
                let normalized = normalize_id(alias);
                !normalized.is_empty()
                    && set_contains_normalized(&preset.nsfw_event_ids, &normalized)
            }) {
                return Some("Video marked as NSFW by moderation preset".to_string());
            }
        }

        for raw_tag in input.tags {
            let tag = normalize_tag(raw_tag);
            if tag.is_empty() {
                continue;
            }
            if DEFAULT_NSFW_TAGS.contains(&tag.as_str()) {
                return Some(format!("NSFW tag: {tag}"));
            }
            if let Some(preset) = &self.preset
                && preset.nsfw_tags.contains(&tag)
            {
                return Some(format!("NSFW tag: {tag}"));
            }
        }

        None
    }

    fn apply_nsfw_filter(
        &self,
        filter: NsfwFilter,
        reason: String,
        is_revealed: bool,
    ) -> ModerationDecision {
        match filter {
            NsfwFilter::Hide => ModerationDecision::Hide { reason },
            NsfwFilter::Warning => {
                if is_revealed {
                    ModerationDecision::Allow
                } else {
                    ModerationDecision::Warn { reason }
                }
            }
            NsfwFilter::Show => {
                if self.age_confirmed {
                    ModerationDecision::Allow
                } else {
                    ModerationDecision::Warn { reason }
                }
            }
        }
    }

    pub fn evaluate_video(
        &self,
        input: &VideoModerationInput<'_>,
        surface: ModerationSurface,
    ) -> ModerationDecision {
        self.evaluate_video_with_filter(input, surface, self.nsfw_filter)
    }

    /// Like [`Self::evaluate_video`] but with an explicit NSFW filter, so callers that
    /// hold the filter in settings do not need to clone the whole policy.
    pub fn evaluate_video_with_filter(
        &self,
        input: &VideoModerationInput<'_>,
        _surface: ModerationSurface,
        nsfw_filter: NsfwFilter,
    ) -> ModerationDecision {
        if let Some(reason) = self.blocked_pubkey_reason(input.pubkey) {
            return ModerationDecision::Block {
                reason: reason.to_string(),
            };
        }
        if let Some(reason) = self.blocked_event_reason(input.event_id, input.alias_ids) {
            return ModerationDecision::Block {
                reason: reason.to_string(),
            };
        }
        if let Some(reason) = self.nsfw_reason(input) {
            let revealed =
                set_contains_normalized(&self.revealed_video_ids, &normalize_id(input.event_id));
            return self.apply_nsfw_filter(nsfw_filter, reason, revealed);
        }
        ModerationDecision::Allow
    }

    pub fn evaluate_author(&self, pubkey: &str) -> ModerationDecision {
        self.evaluate_author_with_filter(pubkey, self.nsfw_filter)
    }

    /// Like [`Self::evaluate_author`] but with an explicit NSFW filter.
    pub fn evaluate_author_with_filter(
        &self,
        pubkey: &str,
        nsfw_filter: NsfwFilter,
    ) -> ModerationDecision {
        if let Some(reason) = self.blocked_pubkey_reason(pubkey) {
            return ModerationDecision::Block {
                reason: reason.to_string(),
            };
        }
        if let Some(preset) = &self.preset {
            let normalized = normalize_id(pubkey);
            if !normalized.is_empty() && set_contains_normalized(&preset.nsfw_pubkeys, &normalized)
            {
                return self.apply_nsfw_filter(
                    nsfw_filter,
                    "Author marked as NSFW by moderation preset".to_string(),
                    false,
                );
            }
        }
        ModerationDecision::Allow
    }

    pub fn can_autoplay(&self, input: &VideoModerationInput<'_>) -> bool {
        matches!(
            self.evaluate_video(input, ModerationSurface::Autoplay),
            ModerationDecision::Allow
        )
    }

    pub fn requires_age_confirmation(from: NsfwFilter, to: NsfwFilter) -> bool {
        matches!(from, NsfwFilter::Hide) && !matches!(to, NsfwFilter::Hide)
    }

    pub fn reveal_video(&mut self, event_id: impl Into<String>) {
        let normalized = normalize_id(&event_id.into());
        if !normalized.is_empty() {
            self.revealed_video_ids.insert(normalized);
        }
    }

    pub fn should_fetch_thumbnail(&self, decision: &ModerationDecision) -> bool {
        matches!(decision, ModerationDecision::Allow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moderation::preset::{
        SUPPORTED_PRESET_VERSION, deserialize_preset_cache, serialize_preset_cache,
    };

    const ALL_SURFACES: [ModerationSurface; 8] = [
        ModerationSurface::Feed,
        ModerationSurface::Search,
        ModerationSurface::Subscriptions,
        ModerationSurface::Profile,
        ModerationSurface::DirectLink,
        ModerationSurface::Autoplay,
        ModerationSurface::Queue,
        ModerationSurface::Playlist,
    ];

    fn sample_preset() -> ModerationPreset {
        ModerationPreset {
            pubkey: "preset-owner".to_string(),
            version: SUPPORTED_PRESET_VERSION,
            name: "Test Preset".to_string(),
            description: None,
            default_relays: Vec::new(),
            default_blossom_proxy: None,
            blocked_pubkeys: HashSet::from(["blocked-author".to_string()]),
            blocked_event_ids: HashSet::from([
                "blocked-event".to_string(),
                "alias-blocked".to_string(),
            ]),
            nsfw_pubkeys: HashSet::from(["nsfw-author".to_string()]),
            nsfw_event_ids: HashSet::from(["nsfw-event".to_string(), "alias-nsfw".to_string()]),
            nsfw_tags: HashSet::from(["spicy".to_string()]),
            created_at: 1_700_000_000,
        }
    }

    fn policy_with_preset(nsfw_filter: NsfwFilter, age_confirmed: bool) -> ModerationPolicy {
        ModerationPolicy {
            preset: Some(sample_preset()),
            preset_status: PresetStatus::Loaded,
            nsfw_filter,
            age_confirmed,
            self_reported_illegal_pubkeys: HashSet::new(),
            revealed_video_ids: HashSet::new(),
        }
    }

    fn video<'a>(
        event_id: &'a str,
        pubkey: &'a str,
        tags: &'a [String],
        content_warning: Option<&'a str>,
        alias_ids: &'a [String],
    ) -> VideoModerationInput<'a> {
        VideoModerationInput {
            event_id,
            pubkey,
            tags,
            content_warning,
            alias_ids,
        }
    }

    #[test]
    fn blocked_author_stays_blocked_even_with_show_and_age_confirmation() {
        let mut policy = policy_with_preset(NsfwFilter::Show, true);
        policy.reveal_video("some-video");
        let input = video("some-video", "BLOCKED-AUTHOR", &[], None, &[]);

        for surface in ALL_SURFACES {
            let decision = policy.evaluate_video(&input, surface);
            assert!(
                matches!(decision, ModerationDecision::Block { .. }),
                "surface={surface:?}"
            );
            assert!(!policy.should_fetch_thumbnail(&decision));
        }

        assert!(matches!(
            policy.evaluate_author("blocked-author"),
            ModerationDecision::Block { .. }
        ));
        assert!(!policy.can_autoplay(&input));
    }

    #[test]
    fn blocked_video_and_alias_are_dropped_from_playlist_and_all_surfaces() {
        let policy = policy_with_preset(NsfwFilter::Show, true);
        let direct = video("blocked-event", "ok-author", &[], None, &[]);
        let alias = [String::from("ALIAS-BLOCKED")];
        let via_alias = video("other-id", "ok-author", &[], None, &alias);

        assert!(matches!(
            policy.evaluate_video(&direct, ModerationSurface::Playlist),
            ModerationDecision::Block { .. }
        ));
        for surface in ALL_SURFACES {
            assert!(matches!(
                policy.evaluate_video(&via_alias, surface),
                ModerationDecision::Block { .. }
            ));
        }
        assert!(!policy.can_autoplay(&via_alias));
    }

    #[test]
    fn self_reported_illegal_author_always_blocks() {
        let mut policy = ModerationPolicy {
            preset: None,
            preset_status: PresetStatus::Unavailable {
                reason: "offline".to_string(),
            },
            nsfw_filter: NsfwFilter::Show,
            age_confirmed: true,
            self_reported_illegal_pubkeys: HashSet::from(["illegal-author".to_string()]),
            revealed_video_ids: HashSet::new(),
        };
        policy.reveal_video("vid-1");
        let input = video("vid-1", "ILLEGAL-AUTHOR", &[], None, &[]);

        for surface in ALL_SURFACES {
            assert!(matches!(
                policy.evaluate_video(&input, surface),
                ModerationDecision::Block { .. }
            ));
        }
        assert!(matches!(
            policy.evaluate_author("illegal-author"),
            ModerationDecision::Block { .. }
        ));
    }

    #[test]
    fn default_policy_hides_nsfw_content_and_marks_preset_unavailable() {
        let policy = ModerationPolicy::default();
        assert_eq!(policy.nsfw_filter, NsfwFilter::Hide);
        assert!(!policy.age_confirmed);
        assert!(matches!(
            policy.preset_status,
            PresetStatus::Unavailable { .. }
        ));

        let tagged = [String::from("NSFW")];
        let input = video("v1", "ok-author", &tagged, None, &[]);
        let decision = policy.evaluate_video(&input, ModerationSurface::Feed);
        assert!(matches!(decision, ModerationDecision::Hide { .. }));
        assert!(!policy.should_fetch_thumbnail(&decision));
        assert!(!policy.can_autoplay(&input));

        let cw_input = video("v2", "ok-author", &[], Some("violence"), &[]);
        assert!(matches!(
            policy.evaluate_video(&cw_input, ModerationSurface::Search),
            ModerationDecision::Hide { .. }
        ));
    }

    #[test]
    fn warning_mode_hides_thumbnail_until_per_video_reveal_and_skips_unrevealed_autoplay() {
        let mut policy = policy_with_preset(NsfwFilter::Warning, true);
        let cw_input = video("v-warn", "ok-author", &[], Some("sensitive"), &[]);
        let other_input = video("v-other", "ok-author", &[], Some("sensitive"), &[]);

        let before = policy.evaluate_video(&cw_input, ModerationSurface::Feed);
        assert!(matches!(before, ModerationDecision::Warn { .. }));
        assert!(!policy.should_fetch_thumbnail(&before));
        assert!(!policy.can_autoplay(&cw_input));
        assert!(matches!(
            policy.evaluate_video(&cw_input, ModerationSurface::Queue),
            ModerationDecision::Warn { .. }
        ));

        policy.reveal_video("V-WARN");
        let after = policy.evaluate_video(&cw_input, ModerationSurface::Feed);
        assert_eq!(after, ModerationDecision::Allow);
        assert!(policy.should_fetch_thumbnail(&after));
        assert!(policy.can_autoplay(&cw_input));

        // Reveal is strictly per video.
        assert!(matches!(
            policy.evaluate_video(&other_input, ModerationSurface::DirectLink),
            ModerationDecision::Warn { .. }
        ));
    }

    #[test]
    fn show_mode_requires_age_confirmation_and_leaving_hide_requires_confirmation() {
        assert!(!ModerationPolicy::requires_age_confirmation(
            NsfwFilter::Hide,
            NsfwFilter::Hide
        ));
        assert!(ModerationPolicy::requires_age_confirmation(
            NsfwFilter::Hide,
            NsfwFilter::Warning
        ));
        assert!(ModerationPolicy::requires_age_confirmation(
            NsfwFilter::Hide,
            NsfwFilter::Show
        ));
        assert!(!ModerationPolicy::requires_age_confirmation(
            NsfwFilter::Warning,
            NsfwFilter::Show
        ));
        assert!(!ModerationPolicy::requires_age_confirmation(
            NsfwFilter::Show,
            NsfwFilter::Hide
        ));

        let unconfirmed = policy_with_preset(NsfwFilter::Show, false);
        let input = video("nsfw-event", "ok-author", &[], None, &[]);
        assert!(matches!(
            unconfirmed.evaluate_video(&input, ModerationSurface::DirectLink),
            ModerationDecision::Warn { .. }
        ));
        assert!(!unconfirmed.can_autoplay(&input));

        let confirmed = policy_with_preset(NsfwFilter::Show, true);
        assert_eq!(
            confirmed.evaluate_video(&input, ModerationSurface::DirectLink),
            ModerationDecision::Allow
        );
        assert!(confirmed.can_autoplay(&input));
    }

    #[test]
    fn nsfw_detection_covers_preset_author_alias_default_tags_and_custom_tags() {
        let policy = policy_with_preset(NsfwFilter::Hide, false);

        let by_author = video("v1", "nsfw-author", &[], None, &[]);
        assert!(matches!(
            policy.evaluate_video(&by_author, ModerationSurface::Profile),
            ModerationDecision::Hide { .. }
        ));
        assert!(matches!(
            policy.evaluate_author("NSFW-AUTHOR"),
            ModerationDecision::Hide { .. }
        ));

        let alias = [String::from("alias-nsfw")];
        let by_alias = video("v2", "ok-author", &[], None, &alias);
        assert!(matches!(
            policy.evaluate_video(&by_alias, ModerationSurface::Search),
            ModerationDecision::Hide { .. }
        ));

        for tag in ["nsfw", "Porn", "ADULT", "18+", "#SPICY"] {
            let tags = [tag.to_string()];
            let by_tag = video("v3", "ok-author", &tags, None, &[]);
            assert!(
                matches!(
                    policy.evaluate_video(&by_tag, ModerationSurface::Subscriptions),
                    ModerationDecision::Hide { .. }
                ),
                "tag={tag}"
            );
        }

        let rust_tags = [String::from("rust")];
        let clean = video("v4", "ok-author", &rust_tags, None, &[]);
        assert_eq!(
            policy.evaluate_video(&clean, ModerationSurface::Feed),
            ModerationDecision::Allow
        );
    }

    #[test]
    fn offline_cached_preset_fallback_enforces_blocks_and_warns() {
        let cached_json = serialize_preset_cache(&sample_preset()).expect("serialize cache");
        let cached = deserialize_preset_cache(&cached_json).expect("deserialize cache");
        let policy = ModerationPolicy {
            preset: Some(cached),
            preset_status: PresetStatus::CachedFallback,
            nsfw_filter: NsfwFilter::Warning,
            age_confirmed: true,
            self_reported_illegal_pubkeys: HashSet::new(),
            revealed_video_ids: HashSet::new(),
        };

        assert_eq!(policy.preset_status, PresetStatus::CachedFallback);
        let blocked = video("v1", "blocked-author", &[], None, &[]);
        assert!(matches!(
            policy.evaluate_video(&blocked, ModerationSurface::DirectLink),
            ModerationDecision::Block { .. }
        ));
        let nsfw = video("v2", "nsfw-author", &[], None, &[]);
        assert!(matches!(
            policy.evaluate_video(&nsfw, ModerationSurface::Queue),
            ModerationDecision::Warn { .. }
        ));
    }
}
