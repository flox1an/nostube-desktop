//! The one place that judges videos: which markers mean NSFW, and what follows for a video.
//! Lists and labels both use [`assess_video`], so they cannot disagree.

use crate::moderation::mutes::MuteListState;
use crate::moderation::policy::{
    ModerationDecision, ModerationPolicy, ModerationSurface, VideoModerationInput,
};
use crate::nostr_feed::VideoItem;

const NSFW_TAGS: &[&str] = &["nsfw", "porn", "adult", "18+", "xxx", "hentai"];
/// Adult platforms whose imports carry no NIP-36 content-warning; mirrors
/// `nsfw-platform-detection.ts` in nostube web. Matched against `d` prefixes and `client`.
const NSFW_PLATFORMS: &[&str] = &["xhamster", "porntubeai", "pmvhaven"];

pub(crate) fn normalize_hashtag(raw: &str) -> String {
    raw.trim().trim_start_matches('#').trim().to_lowercase()
}

pub(crate) fn is_nsfw_hashtag(raw: &str) -> bool {
    NSFW_TAGS.contains(&normalize_hashtag(raw).as_str())
}

/// Whether one event tag marks a video as adult content: a NIP-36 content-warning, an NSFW
/// hashtag, or an import from an adult platform (`d` prefix, `client`, `source`), as in
/// nostube web's `hasNsfwPlatformAttributes`.
pub(crate) fn is_nsfw_event_tag(tag: &[String]) -> bool {
    let Some(name) = tag.first() else {
        return false;
    };
    if name.eq_ignore_ascii_case("content-warning") {
        return true;
    }
    let Some(value) = tag.get(1) else {
        return false;
    };
    let platform = value.trim().to_ascii_lowercase();
    match name.as_str() {
        "t" => is_nsfw_hashtag(value),
        "d" => NSFW_PLATFORMS.iter().any(|p| platform.starts_with(p)),
        "client" | "source" => NSFW_PLATFORMS.contains(&platform.as_str()),
        _ => false,
    }
}

impl<'a> From<&'a VideoItem> for VideoModerationInput<'a> {
    fn from(video: &'a VideoItem) -> Self {
        Self {
            event_id: &video.id,
            pubkey: &video.pubkey,
            tags: &video.tags,
            content_warning: video.content_warning.as_deref(),
            alias_ids: &video.alias_ids,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct VideoAssessment {
    /// Lists leave the video out.
    pub(crate) hidden: bool,
    /// Why it counts as NSFW, for the label where it is shown nevertheless.
    pub(crate) nsfw_reason: Option<String>,
}

pub(crate) fn assess_video(
    policy: &ModerationPolicy,
    mutes: &MuteListState,
    video: &VideoItem,
) -> VideoAssessment {
    let surface = ModerationSurface::Feed;
    let decision = policy.evaluate_video(&video.into(), surface);
    let muted = !matches!(surface, ModerationSurface::Profile)
        && mutes.is_video_muted(
            &video.id,
            &video.alias_ids,
            &video.pubkey,
            &video.tags,
            &video.title,
            &video.description,
        );
    VideoAssessment {
        hidden: decision.is_hidden() || muted,
        nsfw_reason: match decision {
            ModerationDecision::Warn { reason } | ModerationDecision::Hide { reason } => {
                Some(reason)
            }
            ModerationDecision::Allow | ModerationDecision::Block { .. } => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moderation::preset::{ModerationPreset, SUPPORTED_PRESET_VERSION};
    use crate::settings::NsfwFilter;
    use std::collections::HashSet;

    const ALL_FILTERS: [NsfwFilter; 3] = [NsfwFilter::Hide, NsfwFilter::Warning, NsfwFilter::Show];

    fn video(pubkey: &str) -> VideoItem {
        let mut video = crate::adhoc_video_from_url("https://cdn.example/a.mp4".into());
        video.id = "event".into();
        video.pubkey = pubkey.into();
        video
    }

    fn policy(nsfw_filter: NsfwFilter) -> ModerationPolicy {
        let set = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        ModerationPolicy {
            preset: Some(ModerationPreset {
                pubkey: "preset".into(),
                version: SUPPORTED_PRESET_VERSION,
                name: "Test".into(),
                description: None,
                default_relays: Vec::new(),
                default_blossom_proxy: None,
                blocked_pubkeys: set(&["blocked"]),
                blocked_event_ids: set(&["blocked-event"]),
                nsfw_pubkeys: set(&["nsfw-author"]),
                nsfw_event_ids: set(&["nsfw-event"]),
                nsfw_tags: set(&["spicy"]),
                created_at: 1,
            }),
            nsfw_filter,
            ..Default::default()
        }
    }

    /// One video for each way to be NSFW.
    fn nsfw_videos() -> Vec<(&'static str, VideoItem)> {
        let with = |change: fn(&mut VideoItem)| {
            let mut video = video("someone");
            change(&mut video);
            video
        };
        vec![
            ("author in preset", video("nsfw-author")),
            ("event in preset", with(|v| v.id = "nsfw-event".into())),
            (
                "alias in preset",
                with(|v| v.alias_ids = vec!["nsfw-event".into()]),
            ),
            ("tag in preset", with(|v| v.tags = vec!["Spicy".into()])),
            ("known tag", with(|v| v.tags = vec!["#NSFW".into()])),
            (
                "tag the preset lacks",
                with(|v| v.tags = vec!["hentai".into()]),
            ),
            (
                "content warning",
                with(|v| v.content_warning = Some("nudity".into())),
            ),
            (
                "empty content warning",
                with(|v| v.content_warning = Some(String::new())),
            ),
        ]
    }

    #[test]
    fn hide_leaves_out_every_kind_of_nsfw_video() {
        let mutes = MuteListState::default();
        for (name, video) in nsfw_videos() {
            let result = assess_video(&policy(NsfwFilter::Hide), &mutes, &video);
            assert!(result.hidden, "{name}");
            assert!(result.nsfw_reason.is_some(), "{name}");
        }
    }

    #[test]
    fn warning_and_show_keep_nsfw_videos_and_name_the_reason() {
        let mutes = MuteListState::default();
        for filter in [NsfwFilter::Warning, NsfwFilter::Show] {
            for (name, video) in nsfw_videos() {
                let result = assess_video(&policy(filter), &mutes, &video);
                assert!(!result.hidden, "{name} {filter:?}");
                assert!(result.nsfw_reason.is_some(), "{name} {filter:?}");
            }
        }
    }

    #[test]
    fn a_labelled_video_is_never_listed_with_hide() {
        let mutes = MuteListState::default();
        let mut videos: Vec<_> = nsfw_videos().into_iter().map(|(_, v)| v).collect();
        videos.push(video("someone"));
        for video in &videos {
            let result = assess_video(&policy(NsfwFilter::Hide), &mutes, video);
            assert_eq!(result.hidden, result.nsfw_reason.is_some());
        }
    }

    #[test]
    fn blocked_and_muted_videos_are_hidden_with_every_filter_and_not_called_nsfw() {
        let mut mutes = MuteListState::default();
        mutes.mute_local("muted");
        let mut blocked_event = video("someone");
        blocked_event.id = "blocked-event".into();
        let hidden = VideoAssessment {
            hidden: true,
            nsfw_reason: None,
        };
        for filter in ALL_FILTERS {
            for video in [&video("blocked"), &blocked_event, &video("muted")] {
                assert_eq!(assess_video(&policy(filter), &mutes, video), hidden);
            }
        }
    }

    #[test]
    fn ordinary_videos_are_listed_without_a_label() {
        let mut video = video("someone");
        video.tags = vec!["foodporn".into(), "non_nude".into(), "music".into()];
        for filter in ALL_FILTERS {
            assert_eq!(
                assess_video(&policy(filter), &MuteListState::default(), &video),
                VideoAssessment::default()
            );
        }
    }

    #[test]
    fn a_preset_that_arrives_later_changes_the_result() {
        let mutes = MuteListState::default();
        let video = video("nsfw-author");
        let mut policy = policy(NsfwFilter::Hide);
        let preset = policy.preset.take();
        assert!(!assess_video(&policy, &mutes, &video).hidden);
        policy.preset = preset;
        assert!(assess_video(&policy, &mutes, &video).hidden);
    }

    #[test]
    fn recognizes_nsfw_event_tags() {
        let tag = |parts: &[&str]| parts.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for parts in [
            &["content-warning"][..],
            &["Content-Warning", "nudity"],
            &["t", " #Porn "],
            &["t", "xxx"],
            &["d", "xhamster-123"],
            &["client", "PMVHaven"],
            &["source", "porntubeai"],
        ] {
            assert!(is_nsfw_event_tag(&tag(parts)), "{parts:?}");
        }
        for parts in [
            &[][..],
            &["t"],
            &["t", "foodporn"],
            &["title", "nsfw"],
            &["d", "my-xhamster"],
            &["client", "nostube"],
        ] {
            assert!(!is_nsfw_event_tag(&tag(parts)), "{parts:?}");
        }
    }
}
