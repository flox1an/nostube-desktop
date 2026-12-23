//! Lightning zaps (NIP-57) without any UI: the recipient's Lightning address, the zap
//! request, the receipts, and paying through a connected wallet (NIP-47).
//!
//! A signed zap request is only a wish. It counts as a zap once the wallet, the provider or
//! a valid receipt says that its invoice was paid (see [`ZapPhase`]).

pub mod flow;
pub mod lnurl;
pub mod nwc;
pub mod receipt;

use crate::nip46::{CommunityAction, SignRequest};

pub const KIND_ZAP_REQUEST: u16 = 9734;
pub const KIND_ZAP_RECEIPT: u16 = 9735;
pub const DEFAULT_ZAP_SATS: u64 = 21;
pub const MAX_ZAP_SATS: u64 = 10_000_000;
pub const ZAP_PRESETS: [u64; 5] = [21, 100, 500, 1_000, 5_000];
pub const MAX_COMMENT_CHARS: usize = 140;
const MAX_RECEIPT_RELAYS: usize = 10;

/// What a zap is for. Everything that is an event fits, not only videos.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZapTarget {
    /// Who gets the money. For a stream this is its host, not always its publisher.
    pub recipient: String,
    pub event_id: String,
    /// `kind:pubkey:d` of an addressable event.
    pub address: Option<String>,
    pub kind: u16,
    /// Relays that should get the receipt in addition to the user's own.
    pub relays: Vec<String>,
}

impl ZapTarget {
    /// Stays the same when an addressable event is replaced by a newer version.
    pub fn key(&self) -> String {
        self.address
            .clone()
            .unwrap_or_else(|| self.event_id.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZapError {
    ProfileUnavailable,
    NoLightningAddress,
    Provider(String),
    AmountOutOfRange { min: u64, max: u64 },
    InvoiceMismatch,
    NotSigned,
    AccountChanged,
    WalletUnreachable,
    Wallet(String),
}

/// How far a zap has come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZapPhase {
    /// Waiting for the signer and the invoice. No money can have moved.
    Preparing,
    /// The wallet was asked to pay.
    Paying,
    /// The invoice is shown as a QR code.
    AwaitingPayment,
    Confirmed,
    /// The wallet was asked but did not answer: the invoice may have been paid.
    Unconfirmed,
    Failed(ZapError),
}

/// What a plain click on the zap button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickAction {
    Zap,
    /// Show the open invoice or the warning instead of paying again.
    ShowDialog,
    Ignore,
}

pub fn click_action(phase: Option<&ZapPhase>) -> ClickAction {
    match phase {
        None | Some(ZapPhase::Confirmed | ZapPhase::Failed(_)) => ClickAction::Zap,
        Some(ZapPhase::AwaitingPayment | ZapPhase::Unconfirmed) => ClickAction::ShowDialog,
        Some(ZapPhase::Preparing | ZapPhase::Paying) => ClickAction::Ignore,
    }
}

/// A whole number of sats that may be zapped.
pub fn parse_sats(text: &str) -> Option<u64> {
    let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let sats = digits.parse().ok()?;
    (1..=MAX_ZAP_SATS).contains(&sats).then_some(sats)
}

/// Relays named in the zap request. Relays on this computer are of no use to the provider.
pub fn receipt_relays(target: &ZapTarget, own: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in own.iter().chain(&target.relays) {
        let Some(relay) = crate::community::session::normalize_relay_url(raw) else {
            continue;
        };
        let local =
            url::Url::parse(&relay).is_ok_and(|url| crate::media_url::is_this_computer(&url));
        if !local && !out.contains(&relay) {
            out.push(relay);
        }
    }
    out.truncate(MAX_RECEIPT_RELAYS);
    out
}

/// The kind 9734 event to sign. It goes to the Lightning provider and is never published.
pub fn zap_request(
    target: &ZapTarget,
    sats: u64,
    comment: &str,
    relays: &[String],
    timestamp_secs: Option<u64>,
    owner: &str,
    session_generation: u64,
) -> SignRequest {
    let tag = |name: &str, value: String| vec![name.to_string(), value];
    let mut relay_tag = vec!["relays".to_string()];
    relay_tag.extend(relays.iter().cloned());
    let mut tags = vec![
        relay_tag,
        tag("amount", (sats * 1_000).to_string()),
        tag("p", target.recipient.clone()),
        tag("e", target.event_id.clone()),
    ];
    if let Some(address) = &target.address {
        tags.push(tag("a", address.clone()));
    }
    tags.push(tag("k", target.kind.to_string()));
    if let Some(secs) = timestamp_secs {
        tags.push(tag("timestamp", secs.to_string()));
    }
    SignRequest {
        action: CommunityAction::ZapRequest,
        expected_author_pubkey: owner.to_string(),
        unsigned_kind: KIND_ZAP_REQUEST,
        unsigned_content: comment.to_string(),
        unsigned_tags: tags,
        session_generation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> ZapTarget {
        ZapTarget {
            recipient: "aa".repeat(32),
            event_id: "bb".repeat(32),
            address: Some(format!("34235:{}:clip", "aa".repeat(32))),
            kind: 34235,
            relays: vec!["wss://stream.example/".into()],
        }
    }

    #[test]
    fn an_open_or_unclear_payment_is_never_repeated_by_a_click() {
        assert_eq!(click_action(None), ClickAction::Zap);
        assert_eq!(click_action(Some(&ZapPhase::Confirmed)), ClickAction::Zap);
        let failed = ZapPhase::Failed(ZapError::NotSigned);
        assert_eq!(click_action(Some(&failed)), ClickAction::Zap);
        for phase in [ZapPhase::Unconfirmed, ZapPhase::AwaitingPayment] {
            assert_eq!(click_action(Some(&phase)), ClickAction::ShowDialog);
        }
        for phase in [ZapPhase::Preparing, ZapPhase::Paying] {
            assert_eq!(click_action(Some(&phase)), ClickAction::Ignore);
        }
    }

    #[test]
    fn amounts_are_whole_and_limited() {
        assert_eq!(parse_sats(" 1 000 "), Some(1_000));
        for bad in [
            "",
            "0",
            "-5",
            "1.5",
            "21k",
            "10000001",
            "99999999999999999999",
        ] {
            assert_eq!(parse_sats(bad), None, "{bad}");
        }
    }

    #[test]
    fn receipts_go_to_public_relays_once() {
        let own = [
            "wss://a.example/".to_string(),
            "ws://127.0.0.1:7777".into(),
            "ws://localhost:4869".into(),
            "wss://a.example".into(),
            "nonsense".into(),
        ];
        assert_eq!(
            receipt_relays(&target(), &own),
            ["wss://a.example", "wss://stream.example"]
        );
        let many: Vec<_> = (0..30).map(|i| format!("wss://r{i}.example")).collect();
        assert_eq!(receipt_relays(&target(), &many).len(), MAX_RECEIPT_RELAYS);
    }

    #[test]
    fn the_request_names_amount_recipient_and_event() {
        let relays = ["wss://a.example".to_string()];
        let request = zap_request(&target(), 21, "Danke", &relays, Some(83), "cc", 7);
        assert_eq!(request.unsigned_kind, KIND_ZAP_REQUEST);
        assert_eq!(request.unsigned_content, "Danke");
        assert_eq!(request.session_generation, 7);
        let address = target().address.unwrap();
        let expected: Vec<Vec<String>> = [
            vec!["relays", "wss://a.example"],
            vec!["amount", "21000"],
            vec!["p", &"aa".repeat(32)],
            vec!["e", &"bb".repeat(32)],
            vec!["a", &address],
            vec!["k", "34235"],
            vec!["timestamp", "83"],
        ]
        .into_iter()
        .map(|tag| tag.into_iter().map(str::to_string).collect())
        .collect();
        assert_eq!(request.unsigned_tags, expected);
    }
}
