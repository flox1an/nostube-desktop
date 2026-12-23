//! Zap receipts (kind 9735), checked as NIP-57 Appendix F asks for.

use std::collections::HashMap;

use nostr_sdk::prelude::Event;

use super::lnurl::invoice_msats;
use super::{KIND_ZAP_RECEIPT, KIND_ZAP_REQUEST, ZapTarget};

fn tag<'a>(event: &'a Event, name: &str) -> Option<&'a str> {
    event.tags.iter().find_map(|tag| {
        let parts = tag.as_slice();
        (parts.first().map(String::as_str) == Some(name))
            .then(|| parts.get(1).map(String::as_str))
            .flatten()
    })
}

/// The paid invoice (lowercase) and its sats, if the receipt is a zap of `target`. Anyone can
/// publish a receipt: only one signed by the recipient's provider proves a payment. Without
/// `provider_pubkey` that is not checked.
pub fn valid_receipt(
    receipt: &Event,
    target: &ZapTarget,
    provider_pubkey: Option<&str>,
) -> Option<(String, u64)> {
    if receipt.kind.as_u16() != KIND_ZAP_RECEIPT
        || provider_pubkey.is_some_and(|provider| receipt.pubkey.to_hex() != provider)
        || receipt.verify().is_err()
    {
        return None;
    }
    let bolt11 = tag(receipt, "bolt11")?;
    let msats = invoice_msats(bolt11)?;
    let request = Event::from_json(tag(receipt, "description")?).ok()?;
    if request.kind.as_u16() != KIND_ZAP_REQUEST || request.verify().is_err() {
        return None;
    }
    let both = |name: &str, value: &str| {
        tag(receipt, name) == Some(value) && tag(&request, name) == Some(value)
    };
    let same_event = both("e", &target.event_id)
        || target
            .address
            .as_deref()
            .is_some_and(|address| both("a", address));
    let same_amount = tag(&request, "amount").is_none_or(|amount| amount == msats.to_string());
    (both("p", &target.recipient) && same_event && same_amount)
        .then(|| (bolt11.trim().to_ascii_lowercase(), msats / 1_000))
}

/// Sats of all receipts for `target`. An invoice counts once, however many receipts it has.
/// The provider is not asked for its key, because this runs whenever a video is opened. The
/// sum is therefore only as honest as the people who publish receipts.
pub fn total_sats(receipts: &[Event], target: &ZapTarget) -> u64 {
    receipts
        .iter()
        .filter_map(|receipt| valid_receipt(receipt, target, None))
        .collect::<HashMap<_, _>>()
        .into_values()
        .fold(0, u64::saturating_add)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Kind, Tag};

    fn event(kind: u16, keys: &Keys, tags: &[[&str; 2]]) -> Event {
        EventBuilder::new(Kind::from_u16(kind), "")
            .tags(tags.iter().map(|t| Tag::parse(*t).unwrap()))
            .finalize(keys)
            .unwrap()
    }

    #[test]
    fn only_receipts_of_the_provider_for_this_event_count() {
        let (provider, sender) = (Keys::generate(), Keys::generate());
        let recipient = Keys::generate().public_key().to_hex();
        let id = "bb".repeat(32);
        let address = format!("34235:{recipient}:clip");
        let target = ZapTarget {
            recipient: recipient.clone(),
            event_id: id.clone(),
            address: Some(address.clone()),
            kind: 34235,
            relays: vec![],
        };
        let key = provider.public_key().to_hex();
        let request = |amount: &str| {
            event(
                9734,
                &sender,
                &[["p", &recipient], ["e", &id], ["amount", amount]],
            )
            .as_json()
        };
        let receipt = |signer: &Keys, invoice: &str, description: &str, event_id: &str| {
            event(
                9735,
                signer,
                &[
                    ["p", &recipient],
                    ["e", event_id],
                    ["bolt11", invoice],
                    ["description", description],
                ],
            )
        };

        let good = receipt(&provider, "lnbc210n1pabc", &request("21000"), &id);
        assert_eq!(
            valid_receipt(&good, &target, Some(&key)),
            Some(("lnbc210n1pabc".into(), 21))
        );
        let forged = receipt(&sender, "lnbc210n1pabd", &request("21000"), &id);
        let wrong_amount = receipt(&provider, "lnbc210n1pabe", &request("999000"), &id);
        let elsewhere = receipt(
            &provider,
            "lnbc210n1pabf",
            &request("21000"),
            &"cc".repeat(32),
        );
        let garbage = receipt(&provider, "lnbc210n1pabg", "{}", &id);
        for bad in [&forged, &wrong_amount, &elsewhere, &garbage] {
            assert_eq!(valid_receipt(bad, &target, Some(&key)), None);
        }

        // An older version of an addressable video has another id but the same address.
        let old = "dd".repeat(32);
        let old_request = event(
            9734,
            &sender,
            &[["p", &recipient], ["e", &old], ["a", &address]],
        )
        .as_json();
        let by_address = event(
            9735,
            &provider,
            &[
                ["p", &recipient],
                ["e", &old],
                ["a", &address],
                ["bolt11", "lnbc1u1pabc"],
                ["description", &old_request],
            ],
        );
        let twice = receipt(&provider, "LNBC210N1PABC", &request("21000"), &id);
        let all = [
            good,
            twice,
            forged,
            wrong_amount,
            elsewhere,
            garbage,
            by_address,
        ];
        // The forged receipt counts here: nobody asked for the key of the provider.
        assert_eq!(total_sats(&all, &target), 142);
    }
}
