//! The network steps of a zap: from the recipient to an invoice, and from the invoice to
//! its confirmation.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use nostr_sdk::prelude::{Event, Filter, Kind, SingleLetterTag, Timestamp};

use super::lnurl::{self, Invoice};
use super::receipt::{total_sats, valid_receipt};
use super::{KIND_ZAP_RECEIPT, ZapError, ZapTarget, receipt_relays, zap_request};
use crate::nip46::{Nip46Session, SignOutcome, sign_event_with_session};
use crate::nostr_feed::pool::ScopedClient;

/// Someone may have to pick up a phone and approve.
const SIGN_WAIT: Duration = Duration::from_secs(90);
const WATCH_FOR: Duration = Duration::from_secs(10 * 60);
const WATCH_EVERY: Duration = Duration::from_secs(4);
const RECEIPT_LIMIT: usize = 500;
/// How long an address is reused for the next zap to the same person. Looking it up takes
/// seconds when a relay does not answer.
const ADDRESS_FRESH: Duration = Duration::from_secs(10 * 60);

static ADDRESSES: LazyLock<Mutex<HashMap<String, (Instant, String)>>> =
    LazyLock::new(Mutex::default);

/// What the user wants to send.
#[derive(Clone)]
pub struct Order {
    pub target: ZapTarget,
    pub sats: u64,
    pub comment: String,
    /// Position in the video.
    pub timestamp_secs: Option<u64>,
    pub relays: Vec<String>,
    /// Lightning address seen earlier, used if the profile cannot be loaded now.
    pub known_address: Option<String>,
    /// The signed-in account and its session generation.
    pub signer: Option<(Nip46Session, u64)>,
}

/// An invoice that is ready to be paid.
#[derive(Clone, Debug)]
pub struct Prepared {
    pub invoice: Invoice,
    /// The key that will sign the public receipt; `None` for a plain payment.
    pub receipt_pubkey: Option<String>,
    relays: Vec<String>,
}

impl Prepared {
    /// Whether the app can find out that the invoice was paid.
    pub fn is_observable(&self) -> bool {
        self.invoice.verify.is_some() || self.receipt_pubkey.is_some()
    }

    #[cfg(test)]
    pub fn for_tests(bolt11: &str, receipt_pubkey: Option<&str>) -> Self {
        Self {
            invoice: Invoice {
                bolt11: bolt11.into(),
                verify: None,
            },
            receipt_pubkey: receipt_pubkey.map(str::to_string),
            relays: Vec::new(),
        }
    }
}

fn recent_address(recipient: &str) -> Option<String> {
    let addresses = ADDRESSES.lock().ok()?;
    let (seen, address) = addresses.get(recipient)?;
    (seen.elapsed() < ADDRESS_FRESH).then(|| address.clone())
}

/// The current Lightning address: people change it, and a stale one pays a stranger.
async fn lightning_address(
    recipient: &str,
    relays: &[String],
    known: Option<String>,
) -> Result<String, ZapError> {
    if let Some(address) = recent_address(recipient) {
        return Ok(address);
    }
    let fresh = crate::nostr_feed::fetch_profile_brief(recipient, relays)
        .await
        .ok()
        .filter(|profile| profile.from_event);
    match fresh {
        Some(profile) => {
            let address = profile.lud16.ok_or(ZapError::NoLightningAddress)?;
            if let Ok(mut addresses) = ADDRESSES.lock() {
                addresses.retain(|_, (seen, _)| seen.elapsed() < ADDRESS_FRESH);
                addresses.insert(recipient.to_string(), (Instant::now(), address.clone()));
            }
            Ok(address)
        }
        None => known.ok_or(ZapError::ProfileUnavailable),
    }
}

pub async fn prepare(order: Order) -> Result<Prepared, ZapError> {
    let target = &order.target;
    let address = lightning_address(&target.recipient, &order.relays, order.known_address).await?;
    let endpoint = lnurl::fetch_endpoint(&address).await?;
    endpoint.check_amount(order.sats)?;

    let relays = receipt_relays(target, &order.relays);
    let mut request_json = None;
    let mut receipt_pubkey = None;
    if let (Some((session, generation)), Some(pubkey)) = (&order.signer, &endpoint.nostr_pubkey) {
        let request = zap_request(
            target,
            order.sats,
            &order.comment,
            &relays,
            order.timestamp_secs,
            &session.user_pubkey,
            *generation,
        );
        let signing = sign_event_with_session(
            session,
            request,
            &session.user_pubkey,
            *generation,
            SIGN_WAIT,
        );
        match signing.await {
            SignOutcome::Signed { event, .. } => {
                request_json = Some(event.as_json());
                receipt_pubkey = Some(pubkey.clone());
            }
            SignOutcome::AccountChanged => return Err(ZapError::AccountChanged),
            _ => return Err(ZapError::NotSigned),
        }
    }
    let invoice = lnurl::fetch_invoice(
        &endpoint,
        order.sats,
        request_json.as_deref(),
        &order.comment,
    )
    .await?;
    Ok(Prepared {
        invoice,
        receipt_pubkey,
        relays,
    })
}

/// Receipts for the target, by its address if it has one, else by its id.
async fn fetch_receipts(
    target: &ZapTarget,
    relays: &[String],
    since: Option<Timestamp>,
) -> Vec<Event> {
    let client = ScopedClient::new();
    for relay in relays {
        let _ = client.add_relay(relay).await;
    }
    client.connect_and_wait(Duration::from_secs(3)).await;
    let mut events: Vec<Event> = Vec::new();
    let tags = std::iter::once(('e', target.event_id.clone()))
        .chain(target.address.clone().map(|address| ('a', address)));
    for (letter, value) in tags {
        let Ok(letter) = SingleLetterTag::from_char(letter) else {
            continue;
        };
        let mut filter = Filter::new()
            .kind(Kind::from_u16(KIND_ZAP_RECEIPT))
            .custom_tag(letter, value)
            .limit(RECEIPT_LIMIT);
        if let Some(since) = since {
            filter = filter.since(since);
        }
        let answer = client
            .fetch_events(filter)
            .timeout(Duration::from_secs(5))
            .await;
        if let Ok(answer) = answer {
            events.extend(answer);
        }
    }
    client.disconnect().await;
    events
}

/// Waits until the provider or a valid receipt says that the invoice was paid.
/// `false` after ten minutes without either.
pub async fn wait_until_paid(target: ZapTarget, prepared: Prepared) -> bool {
    let started = Instant::now();
    // The clock of the provider may be behind.
    let since = Timestamp::now() - Duration::from_secs(120);
    let bolt11 = prepared.invoice.bolt11.to_ascii_lowercase();
    while started.elapsed() < WATCH_FOR {
        tokio::time::sleep(WATCH_EVERY).await;
        if let Some(verify) = &prepared.invoice.verify
            && lnurl::is_settled(verify, &bolt11).await
        {
            return true;
        }
        if let Some(pubkey) = &prepared.receipt_pubkey {
            let receipts = fetch_receipts(&target, &prepared.relays, Some(since)).await;
            if receipts
                .iter()
                .filter_map(|receipt| valid_receipt(receipt, &target, pubkey))
                .any(|(paid, _)| paid == bolt11)
            {
                return true;
            }
        }
    }
    false
}

/// Sats zapped so far, counting valid receipts only. `None` if that cannot be checked.
pub async fn fetch_total(
    target: ZapTarget,
    relays: Vec<String>,
    known_address: Option<String>,
) -> Option<u64> {
    let receipts = fetch_receipts(&target, &receipt_relays(&target, &relays), None).await;
    if receipts.is_empty() {
        return Some(0);
    }
    let address = match known_address {
        Some(address) => address,
        None => lightning_address(&target.recipient, &relays, None)
            .await
            .ok()?,
    };
    let provider = lnurl::fetch_endpoint(&address).await.ok()?.nostr_pubkey?;
    Some(total_sats(&receipts, &target, &provider))
}
