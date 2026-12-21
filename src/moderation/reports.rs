#![allow(dead_code)]

use std::collections::HashSet;

use nostr_sdk::prelude::{Event, Kind};

use crate::nip46::{CommunityAction, SignRequest};
use crate::video_ref::VideoRef;

/// NIP-56 report event kind.
pub const KIND_REPORT: u16 = 1984;

/// NIP-56 report reasons supported by Nostube.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReportReason {
    Nudity,
    Malware,
    Profanity,
    Illegal,
    Spam,
    Impersonation,
    Other,
}

impl ReportReason {
    pub const ALL: &'static [Self] = &[
        Self::Nudity,
        Self::Malware,
        Self::Profanity,
        Self::Illegal,
        Self::Spam,
        Self::Impersonation,
        Self::Other,
    ];

    /// Canonical NIP-56 tag value.
    pub fn as_nip56_str(self) -> &'static str {
        match self {
            Self::Nudity => "nudity",
            Self::Malware => "malware",
            Self::Profanity => "profanity",
            Self::Illegal => "illegal",
            Self::Spam => "spam",
            Self::Impersonation => "impersonation",
            Self::Other => "other",
        }
    }

    pub fn from_nip56_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "nudity" => Some(Self::Nudity),
            "malware" => Some(Self::Malware),
            "profanity" => Some(Self::Profanity),
            "illegal" => Some(Self::Illegal),
            "spam" => Some(Self::Spam),
            "impersonation" => Some(Self::Impersonation),
            "other" => Some(Self::Other),
            _ => None,
        }
    }

    /// Only `Illegal` reports by the signed-in user hard-block the reported author.
    pub fn is_illegal(self) -> bool {
        matches!(self, Self::Illegal)
    }
}

/// Target of a NIP-56 report (video or comment).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReportTarget {
    Video {
        video_ref: VideoRef,
    },
    Comment {
        event_id: String,
        author_pubkey: String,
        video_ref: VideoRef,
    },
}

/// Unsigned NIP-56 kind 1984 draft ready for explicit user confirmation and signing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsignedReport {
    pub kind: u16,
    pub content: String,
    pub tags: Vec<Vec<String>>,
}

impl UnsignedReport {
    /// Converts this draft into a NIP-46 `SignRequest` bound to the active account
    /// and session generation.
    pub fn to_sign_request(&self, owner_pubkey: &str, session_generation: u64) -> SignRequest {
        SignRequest {
            action: CommunityAction::Report,
            expected_author_pubkey: normalize_pubkey(owner_pubkey),
            unsigned_kind: self.kind,
            unsigned_content: self.content.clone(),
            unsigned_tags: self.tags.clone(),
            session_generation,
        }
    }
}

/// Builds an unsigned NIP-56 kind 1984 report event for a video or comment.
///
/// Follows the web reference (`packages/core/src/reports.ts`):
/// - `e` tag for the reported event ID with the reason as the third element
/// - `p` tag for the reported author pubkey with the reason as the third element
/// - `a` tag for addressable videos (`kind:pubkey:d`) with the reason as the third element
///
/// Never publishes or records anything automatically; callers must show a
/// confirmation dialog and wait for a confirmed signed event.
pub fn build_report_event(
    target: &ReportTarget,
    reason: ReportReason,
    note: &str,
) -> Result<UnsignedReport, &'static str> {
    let reason_str = reason.as_nip56_str();
    let (event_id, author_pubkey, address) = match target {
        ReportTarget::Video { video_ref } => (
            video_ref.event_id.trim(),
            video_ref.pubkey.trim(),
            video_ref.address(),
        ),
        ReportTarget::Comment {
            event_id,
            author_pubkey,
            video_ref,
        } => (event_id.trim(), author_pubkey.trim(), video_ref.address()),
    };

    if event_id.is_empty() {
        return Err("missing reported event id");
    }
    if author_pubkey.is_empty() {
        return Err("missing reported author pubkey");
    }

    let mut tags = vec![
        vec![
            "e".to_string(),
            event_id.to_string(),
            reason_str.to_string(),
        ],
        vec![
            "p".to_string(),
            normalize_pubkey(author_pubkey),
            reason_str.to_string(),
        ],
    ];
    if let Some(addr) = address.filter(|a| !a.is_empty()) {
        tags.push(vec!["a".to_string(), addr, reason_str.to_string()]);
    }

    Ok(UnsignedReport {
        kind: KIND_REPORT,
        content: note.trim().to_string(),
        tags,
    })
}

/// Processed NIP-56 report event reduced to the fields Nostube acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessedReportEvent {
    pub event_id: String,
    pub justification: String,
    pub pubkey: Option<String>,
    pub pubkey_reason: Option<String>,
    pub target_event_id: Option<String>,
    pub event_reason: Option<String>,
    pub address: Option<String>,
    pub address_reason: Option<String>,
    pub hash: Option<String>,
    pub hash_reason: Option<String>,
}

impl ProcessedReportEvent {
    /// Parses a kind 1984 event into a `ProcessedReportEvent`.
    pub fn from_event(event: &Event) -> Option<Self> {
        if event.kind != Kind::from_u16(KIND_REPORT) {
            return None;
        }

        let mut processed = Self {
            event_id: event.id.to_hex(),
            justification: event.content.clone(),
            pubkey: None,
            pubkey_reason: None,
            target_event_id: None,
            event_reason: None,
            address: None,
            address_reason: None,
            hash: None,
            hash_reason: None,
        };

        for tag in event.tags.iter() {
            let slice = tag.as_slice();
            let Some(name) = slice.first().map(String::as_str) else {
                continue;
            };
            let Some(value) = slice.get(1).map(|v| v.trim()).filter(|v| !v.is_empty()) else {
                continue;
            };
            let reason = slice
                .get(2)
                .map(|r| r.trim())
                .filter(|r| !r.is_empty())
                .map(str::to_ascii_lowercase);

            match name {
                "p" if processed.pubkey.is_none() => {
                    processed.pubkey = Some(normalize_pubkey(value));
                    processed.pubkey_reason = reason;
                }
                "e" if processed.target_event_id.is_none() => {
                    processed.target_event_id = Some(value.to_string());
                    processed.event_reason = reason;
                }
                "a" if processed.address.is_none() => {
                    processed.address = Some(value.to_string());
                    processed.address_reason = reason;
                }
                "x" if processed.hash.is_none() => {
                    processed.hash = Some(value.to_string());
                    processed.hash_reason = reason;
                }
                _ => {}
            }
        }

        Some(processed)
    }

    /// Returns `true` when this report marks the reported author as `illegal`.
    pub fn is_illegal(&self) -> bool {
        if self.pubkey.is_none() {
            return false;
        }
        is_reason_illegal(self.pubkey_reason.as_deref())
            || is_reason_illegal(self.event_reason.as_deref())
            || is_reason_illegal(self.address_reason.as_deref())
    }
}

/// Account-scoped state of the signed-in user's own confirmed NIP-56 reports.
///
/// Only reports authored by `owner_pubkey` are indexed. Foreign reports never
/// trigger a block, and guest mode always keeps an empty state.
#[derive(Clone, Debug, Default)]
pub struct ReportsState {
    owner_pubkey: Option<String>,
    own_reports: Vec<ProcessedReportEvent>,
    seen_event_ids: HashSet<String>,
    self_reported_illegal_pubkeys: HashSet<String>,
}

impl ReportsState {
    pub fn guest() -> Self {
        Self::default()
    }

    pub fn new(owner_pubkey: Option<String>) -> Self {
        let mut state = Self::default();
        state.switch_to_account(owner_pubkey);
        state
    }

    pub fn owner_pubkey(&self) -> Option<&str> {
        self.owner_pubkey.as_deref()
    }

    pub fn reports(&self) -> &[ProcessedReportEvent] {
        &self.own_reports
    }

    /// Switches to `pubkey` (or guest mode when `None`/empty) and clears any
    /// previous account's confirmed reports and illegal blocks.
    pub fn switch_to_account(&mut self, pubkey: Option<String>) {
        let normalized = pubkey
            .map(|p| normalize_pubkey(&p))
            .filter(|p| !p.is_empty());
        self.owner_pubkey = normalized;
        self.own_reports.clear();
        self.seen_event_ids.clear();
        self.self_reported_illegal_pubkeys.clear();
    }

    /// Indexes only kind 1984 events authored by the active `owner_pubkey`.
    /// Foreign reports are strictly ignored.
    pub fn ingest_events(&mut self, events: &[Event]) {
        for event in events {
            let _ = self.apply_confirmed_report(event);
        }
    }

    /// Applies one confirmed report event if it is kind 1984 and authored by
    /// the active `owner_pubkey`. Only `ReportReason::Illegal` adds the
    /// reported author to `self_reported_illegal_pubkeys()`.
    pub fn apply_confirmed_report(&mut self, event: &Event) -> bool {
        let Some(owner) = self.owner_pubkey.as_deref() else {
            return false;
        };
        if event.kind != Kind::from_u16(KIND_REPORT) {
            return false;
        }
        if normalize_pubkey(&event.pubkey.to_hex()) != owner {
            return false;
        }

        let event_id = event.id.to_hex();
        if self.seen_event_ids.contains(&event_id) {
            return false;
        }

        let Some(processed) = ProcessedReportEvent::from_event(event) else {
            return false;
        };

        if processed.is_illegal()
            && let Some(target_pubkey) = &processed.pubkey
        {
            self.self_reported_illegal_pubkeys
                .insert(normalize_pubkey(target_pubkey));
        }

        self.seen_event_ids.insert(event_id);
        self.own_reports.push(processed);
        true
    }

    /// Set of lowercased author pubkeys that the active account has confirmed
    /// as `illegal`. Suitable for feeding into
    /// `ModerationPolicy::self_reported_illegal_pubkeys`.
    pub fn self_reported_illegal_pubkeys(&self) -> HashSet<String> {
        self.self_reported_illegal_pubkeys.clone()
    }

    /// Case-insensitive check for whether `pubkey` is hard-blocked by the
    /// active account's own confirmed `Illegal` report.
    pub fn is_author_blocked_by_own_illegal_report(&self, pubkey: &str) -> bool {
        let normalized = normalize_pubkey(pubkey);
        if normalized.is_empty() {
            return false;
        }
        self.self_reported_illegal_pubkeys.contains(&normalized)
    }
}

fn normalize_pubkey(pubkey: &str) -> String {
    pubkey.trim().to_ascii_lowercase()
}

fn is_reason_illegal(reason: Option<&str>) -> bool {
    reason.and_then(ReportReason::from_nip56_str) == Some(ReportReason::Illegal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moderation::policy::{
        ModerationDecision, ModerationPolicy, ModerationSurface, VideoModerationInput,
    };
    use crate::nip46::{SignOutcome, verify_signed_event};
    use crate::video_ref::{KIND_ADDRESSABLE_VIDEO, KIND_REGULAR_VIDEO};
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Tag, Timestamp};

    fn sign_report(keys: &Keys, unsigned: &UnsignedReport, created_at: u64) -> Event {
        let tags: Vec<Tag> = unsigned
            .tags
            .iter()
            .map(|t| Tag::parse(t.clone()).expect("valid tag"))
            .collect();
        let builder = EventBuilder::new(Kind::from_u16(unsigned.kind), &unsigned.content)
            .tags(tags)
            .custom_created_at(Timestamp::from(created_at));
        builder.finalize(keys).expect("sign report event")
    }

    fn regular_video(event_id: &str, author: &str) -> VideoRef {
        VideoRef::new(event_id, author, KIND_REGULAR_VIDEO, None)
    }

    fn addressable_video(event_id: &str, author: &str, d_tag: &str) -> VideoRef {
        VideoRef::new(
            event_id,
            author,
            KIND_ADDRESSABLE_VIDEO,
            Some(d_tag.to_string()),
        )
    }

    #[test]
    fn report_reason_nip56_strings_match_spec() {
        assert_eq!(ReportReason::Nudity.as_nip56_str(), "nudity");
        assert_eq!(ReportReason::Malware.as_nip56_str(), "malware");
        assert_eq!(ReportReason::Profanity.as_nip56_str(), "profanity");
        assert_eq!(ReportReason::Illegal.as_nip56_str(), "illegal");
        assert_eq!(ReportReason::Spam.as_nip56_str(), "spam");
        assert_eq!(ReportReason::Impersonation.as_nip56_str(), "impersonation");
        assert_eq!(ReportReason::Other.as_nip56_str(), "other");

        assert!(ReportReason::Illegal.is_illegal());
        for reason in ReportReason::ALL {
            if *reason != ReportReason::Illegal {
                assert!(!reason.is_illegal());
            }
            assert_eq!(
                ReportReason::from_nip56_str(reason.as_nip56_str()),
                Some(*reason)
            );
        }
    }

    #[test]
    fn video_and_comment_report_tags_match_nip56() {
        let author = "A1B2C3D4";
        let reg = regular_video("ev-reg-1", author);
        let reg_report = build_report_event(
            &ReportTarget::Video { video_ref: reg },
            ReportReason::Spam,
            "  spam video  ",
        )
        .expect("build regular video report");

        assert_eq!(reg_report.kind, KIND_REPORT);
        assert_eq!(reg_report.content, "spam video");
        assert_eq!(
            reg_report.tags,
            vec![
                vec!["e".to_string(), "ev-reg-1".to_string(), "spam".to_string()],
                vec!["p".to_string(), "a1b2c3d4".to_string(), "spam".to_string()],
            ]
        );

        let addr = addressable_video("ev-addr-1", author, "Episode-42");
        let addr_report = build_report_event(
            &ReportTarget::Video {
                video_ref: addr.clone(),
            },
            ReportReason::Illegal,
            "csam",
        )
        .expect("build addressable video report");

        assert_eq!(
            addr_report.tags,
            vec![
                vec![
                    "e".to_string(),
                    "ev-addr-1".to_string(),
                    "illegal".to_string()
                ],
                vec![
                    "p".to_string(),
                    "a1b2c3d4".to_string(),
                    "illegal".to_string()
                ],
                vec![
                    "a".to_string(),
                    "34235:A1B2C3D4:Episode-42".to_string(),
                    "illegal".to_string()
                ],
            ]
        );

        let comment_author = "DEADbeef";
        let comment_report = build_report_event(
            &ReportTarget::Comment {
                event_id: "comment-ev-9".to_string(),
                author_pubkey: comment_author.to_string(),
                video_ref: addr,
            },
            ReportReason::Profanity,
            "abusive comment",
        )
        .expect("build comment report");

        assert_eq!(comment_report.kind, KIND_REPORT);
        assert_eq!(comment_report.content, "abusive comment");
        assert_eq!(
            comment_report.tags,
            vec![
                vec![
                    "e".to_string(),
                    "comment-ev-9".to_string(),
                    "profanity".to_string()
                ],
                vec![
                    "p".to_string(),
                    "deadbeef".to_string(),
                    "profanity".to_string()
                ],
                vec![
                    "a".to_string(),
                    "34235:A1B2C3D4:Episode-42".to_string(),
                    "profanity".to_string()
                ],
            ]
        );
    }

    #[test]
    fn own_confirmed_illegal_report_blocks_author_and_feeds_moderation_policy() {
        let owner = Keys::generate();
        let bad_author = Keys::generate();
        let owner_hex = owner.public_key().to_hex();
        let bad_hex = bad_author.public_key().to_hex();

        let unsigned = build_report_event(
            &ReportTarget::Video {
                video_ref: regular_video("vid-illegal", &bad_hex),
            },
            ReportReason::Illegal,
            "illegal content",
        )
        .expect("unsigned report");
        let signed = sign_report(&owner, &unsigned, 1_700_000_001);

        let mut state = ReportsState::new(Some(owner_hex));
        assert!(state.apply_confirmed_report(&signed));
        assert!(state.is_author_blocked_by_own_illegal_report(&bad_hex));
        assert!(state.is_author_blocked_by_own_illegal_report(&bad_hex.to_ascii_uppercase()));

        let policy = ModerationPolicy {
            self_reported_illegal_pubkeys: state.self_reported_illegal_pubkeys(),
            ..Default::default()
        };

        let input = VideoModerationInput {
            event_id: "vid-other",
            pubkey: &bad_hex,
            tags: &[],
            content_warning: None,
            alias_ids: &[],
        };
        assert!(matches!(
            policy.evaluate_video(&input, ModerationSurface::Profile),
            ModerationDecision::Block { .. }
        ));
        assert!(matches!(
            policy.evaluate_video(&input, ModerationSurface::DirectLink),
            ModerationDecision::Block { .. }
        ));
    }

    #[test]
    fn foreign_illegal_report_does_not_block_author() {
        let owner = Keys::generate();
        let stranger = Keys::generate();
        let target = Keys::generate();
        let owner_hex = owner.public_key().to_hex();
        let target_hex = target.public_key().to_hex();

        let unsigned = build_report_event(
            &ReportTarget::Video {
                video_ref: regular_video("vid-1", &target_hex),
            },
            ReportReason::Illegal,
            "stranger report",
        )
        .expect("unsigned report");
        let foreign_event = sign_report(&stranger, &unsigned, 1_700_000_010);

        let mut state = ReportsState::new(Some(owner_hex));
        state.ingest_events(&[foreign_event]);

        assert!(state.reports().is_empty());
        assert!(state.self_reported_illegal_pubkeys().is_empty());
        assert!(!state.is_author_blocked_by_own_illegal_report(&target_hex));
    }

    #[test]
    fn non_illegal_own_report_does_not_hard_block_author() {
        let owner = Keys::generate();
        let target = Keys::generate();
        let owner_hex = owner.public_key().to_hex();
        let target_hex = target.public_key().to_hex();

        let unsigned = build_report_event(
            &ReportTarget::Video {
                video_ref: regular_video("vid-spam", &target_hex),
            },
            ReportReason::Spam,
            "spammy video",
        )
        .expect("unsigned report");
        let signed = sign_report(&owner, &unsigned, 1_700_000_020);

        let mut state = ReportsState::new(Some(owner_hex));
        assert!(state.apply_confirmed_report(&signed));
        assert_eq!(state.reports().len(), 1);
        assert!(state.self_reported_illegal_pubkeys().is_empty());
        assert!(!state.is_author_blocked_by_own_illegal_report(&target_hex));
    }

    #[test]
    fn guest_mode_keeps_empty_state_and_refuses_reports() {
        let owner = Keys::generate();
        let target = Keys::generate();
        let target_hex = target.public_key().to_hex();

        let unsigned = build_report_event(
            &ReportTarget::Video {
                video_ref: regular_video("vid-guest", &target_hex),
            },
            ReportReason::Illegal,
            "should not ingest in guest mode",
        )
        .expect("unsigned report");
        let signed = sign_report(&owner, &unsigned, 1_700_000_030);

        let mut state = ReportsState::guest();
        assert_eq!(state.owner_pubkey(), None);
        assert!(!state.apply_confirmed_report(&signed));
        state.ingest_events(&[signed]);
        assert!(state.reports().is_empty());
        assert!(state.self_reported_illegal_pubkeys().is_empty());
        assert!(!state.is_author_blocked_by_own_illegal_report(&target_hex));
    }

    #[test]
    fn rejected_signature_or_cancel_has_zero_side_effect() {
        let owner = Keys::generate();
        let target = Keys::generate();
        let owner_hex = owner.public_key().to_hex();
        let target_hex = target.public_key().to_hex();

        let unsigned = build_report_event(
            &ReportTarget::Video {
                video_ref: regular_video("vid-cancel", &target_hex),
            },
            ReportReason::Illegal,
            "user cancelled",
        )
        .expect("unsigned report");
        let request = unsigned.to_sign_request(&owner_hex, 7);
        assert_eq!(request.action, CommunityAction::Report);
        assert_eq!(request.unsigned_kind, KIND_REPORT);
        assert_eq!(request.expected_author_pubkey, owner_hex);
        assert_eq!(request.session_generation, 7);

        let mut state = ReportsState::new(Some(owner_hex.clone()));

        // Simulate cancelled and rejected outcomes: neither produces a confirmed event.
        for outcome in [
            SignOutcome::Cancelled,
            SignOutcome::Rejected {
                reason: "user denied".to_string(),
            },
        ] {
            if let SignOutcome::Signed { event, .. } = outcome {
                state.apply_confirmed_report(&event);
            }
        }

        // Also ensure mismatched session generation is rejected by verify_signed_event.
        let wrong_gen_event = sign_report(&owner, &unsigned, 1_700_000_040);
        let verification = verify_signed_event(&request, &wrong_gen_event, &owner_hex, 8);
        assert!(matches!(verification, Err(SignOutcome::AccountChanged)));

        assert!(state.reports().is_empty());
        assert!(!state.is_author_blocked_by_own_illegal_report(&target_hex));
    }

    #[test]
    fn account_switch_clears_previous_accounts_illegal_blocks() {
        let account_a = Keys::generate();
        let account_b = Keys::generate();
        let target = Keys::generate();
        let a_hex = account_a.public_key().to_hex();
        let b_hex = account_b.public_key().to_hex();
        let target_hex = target.public_key().to_hex();

        let unsigned = build_report_event(
            &ReportTarget::Video {
                video_ref: regular_video("vid-a", &target_hex),
            },
            ReportReason::Illegal,
            "illegal for A",
        )
        .expect("unsigned report");
        let report_by_a = sign_report(&account_a, &unsigned, 1_700_000_050);

        let mut state = ReportsState::new(Some(a_hex));
        assert!(state.apply_confirmed_report(&report_by_a));
        assert!(state.is_author_blocked_by_own_illegal_report(&target_hex));

        // Switch to account B: A's illegal block must be cleared immediately.
        state.switch_to_account(Some(b_hex));
        assert!(state.reports().is_empty());
        assert!(state.self_reported_illegal_pubkeys().is_empty());
        assert!(!state.is_author_blocked_by_own_illegal_report(&target_hex));

        // Ingesting A's event while signed in as B must also not block.
        state.ingest_events(&[report_by_a]);
        assert!(!state.is_author_blocked_by_own_illegal_report(&target_hex));

        // Logout clears state to guest mode.
        state.switch_to_account(None);
        assert_eq!(state.owner_pubkey(), None);
        assert!(state.reports().is_empty());
        assert!(state.self_reported_illegal_pubkeys().is_empty());
    }
}
