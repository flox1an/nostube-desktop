//! Lightning addresses (LUD-16) and the invoices behind them (LUD-06, LUD-12, LUD-21).
//!
//! Address, provider and invoice come from strangers. Nothing is paid before the invoice
//! was checked against the amount the user chose.

use std::time::Duration;

use serde_json::Value;
use url::Url;

use super::ZapError;
use crate::media_url::{is_allowed, redirect_policy};

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ANSWER_BYTES: usize = 256 * 1024;

/// What a provider accepts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    callback: Url,
    min_msats: u64,
    max_msats: u64,
    /// The key that signs the receipts; `None` when the provider does not support zaps.
    pub nostr_pubkey: Option<String>,
    comment_chars: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invoice {
    pub bolt11: String,
    /// LUD-21: says whether the invoice was paid.
    pub verify: Option<Url>,
}

fn public_https(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "https" && url.username().is_empty() && is_allowed(&url)).then_some(url)
}

/// `name@example.com` → `https://example.com/.well-known/lnurlp/name`
pub fn address_url(lud16: &str) -> Option<Url> {
    let address = lud16.trim().to_ascii_lowercase();
    let (name, domain) = address.split_once('@')?;
    let name_ok = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b));
    let domain_ok = domain.contains('.')
        && domain.split('.').all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    if !name_ok || !domain_ok {
        return None;
    }
    public_https(&format!("https://{domain}/.well-known/lnurlp/{name}"))
}

/// The provider's own words, short enough for a notice.
fn reason(answer: &Value) -> String {
    let text = answer["reason"].as_str().unwrap_or("ERROR");
    crate::truncate_chars(&text.replace(char::is_control, " "), 120)
}

fn parse_endpoint(answer: &Value) -> Result<Endpoint, ZapError> {
    if answer["status"] == "ERROR" {
        return Err(ZapError::Provider(reason(answer)));
    }
    let invalid = || ZapError::Provider("invalid answer".into());
    let min_msats = answer["minSendable"].as_u64().ok_or_else(invalid)?;
    let max_msats = answer["maxSendable"].as_u64().ok_or_else(invalid)?;
    let callback = answer["callback"]
        .as_str()
        .and_then(public_https)
        .ok_or_else(invalid)?;
    if answer["tag"] != "payRequest" || min_msats > max_msats {
        return Err(invalid());
    }
    let nostr_pubkey = (answer["allowsNostr"] == true)
        .then(|| answer["nostrPubkey"].as_str())
        .flatten()
        .filter(|key| key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase);
    Ok(Endpoint {
        callback,
        min_msats,
        max_msats,
        nostr_pubkey,
        comment_chars: answer["commentAllowed"].as_u64().unwrap_or(0).min(1_000) as usize,
    })
}

impl Endpoint {
    pub fn check_amount(&self, sats: u64) -> Result<(), ZapError> {
        let msats = sats.saturating_mul(1_000);
        if (self.min_msats..=self.max_msats).contains(&msats) {
            return Ok(());
        }
        Err(ZapError::AmountOutOfRange {
            min: self.min_msats.div_ceil(1_000).max(1),
            max: self.max_msats / 1_000,
        })
    }

    /// With `zap_request` the payment is a zap, otherwise a plain one with a comment for
    /// the recipient only.
    fn invoice_url(&self, sats: u64, zap_request: Option<&str>, comment: &str) -> Url {
        let mut url = self.callback.clone();
        {
            // Keeps parameters that the callback already has.
            let mut query = url.query_pairs_mut();
            query.append_pair("amount", &(sats * 1_000).to_string());
            if let Some(event) = zap_request {
                query.append_pair("nostr", event);
            } else {
                let comment: String = comment.chars().take(self.comment_chars).collect();
                if !comment.is_empty() {
                    query.append_pair("comment", &comment);
                }
            }
        }
        url
    }
}

/// Amount of a mainnet invoice in millisats; `None` without an amount.
pub fn invoice_msats(bolt11: &str) -> Option<u64> {
    let lower = bolt11.trim().to_ascii_lowercase();
    // Bech32: the last `1` separates the readable part from the data.
    let (readable, data) = lower.rsplit_once('1')?;
    if data.is_empty() || !data.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let amount = readable.strip_prefix("lnbc")?;
    let digits = amount.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let number: u64 = digits.parse().ok()?;
    match &amount[digits.len()..] {
        "" => number.checked_mul(100_000_000_000),
        "m" => number.checked_mul(100_000_000),
        "u" => number.checked_mul(100_000),
        "n" => number.checked_mul(100),
        "p" => number.is_multiple_of(10).then_some(number / 10),
        _ => None,
    }
}

fn parse_invoice(answer: &Value, sats: u64) -> Result<Invoice, ZapError> {
    if answer["status"] == "ERROR" {
        return Err(ZapError::Provider(reason(answer)));
    }
    let bolt11 = answer["pr"].as_str().map(str::trim).unwrap_or_default();
    if invoice_msats(bolt11) != Some(sats * 1_000) {
        return Err(ZapError::InvoiceMismatch);
    }
    Ok(Invoice {
        bolt11: bolt11.to_string(),
        verify: answer["verify"].as_str().and_then(public_https),
    })
}

fn parse_settled(answer: &Value, bolt11: &str) -> bool {
    answer["settled"] == true
        && answer["pr"]
            .as_str()
            .is_none_or(|pr| pr.eq_ignore_ascii_case(bolt11))
}

async fn get_json(url: Url) -> Result<Value, ZapError> {
    let failed = |err: reqwest::Error| ZapError::Provider(err.without_url().to_string());
    let mut response = reqwest::Client::builder()
        .user_agent("nostube")
        .timeout(TIMEOUT)
        .https_only(true)
        .redirect(redirect_policy())
        .build()
        .map_err(failed)?
        .get(url)
        .send()
        .await
        .map_err(failed)?;
    let status = response.status();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if body.len() + chunk.len() > MAX_ANSWER_BYTES {
            return Err(ZapError::Provider("answer too long".into()));
        }
        body.extend_from_slice(&chunk);
    }
    // Some providers explain an error in the body of a 4xx answer.
    match serde_json::from_slice::<Value>(&body) {
        Ok(answer) if status.is_success() || answer["status"] == "ERROR" => Ok(answer),
        _ if !status.is_success() => Err(ZapError::Provider(format!("HTTP {}", status.as_u16()))),
        _ => Err(ZapError::Provider("invalid answer".into())),
    }
}

pub async fn fetch_endpoint(lud16: &str) -> Result<Endpoint, ZapError> {
    let url = address_url(lud16).ok_or(ZapError::NoLightningAddress)?;
    parse_endpoint(&get_json(url).await?)
}

/// An invoice for exactly `sats`.
pub async fn fetch_invoice(
    endpoint: &Endpoint,
    sats: u64,
    zap_request: Option<&str>,
    comment: &str,
) -> Result<Invoice, ZapError> {
    let url = endpoint.invoice_url(sats, zap_request, comment);
    parse_invoice(&get_json(url).await?, sats)
}

/// Whether the provider reports the invoice as paid; `false` when it cannot say.
pub async fn is_settled(verify: &Url, bolt11: &str) -> bool {
    get_json(verify.clone())
        .await
        .is_ok_and(|answer| parse_settled(&answer, bolt11))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn endpoint() -> Value {
        json!({
            "tag": "payRequest",
            "callback": "https://pay.example/cb?user=alice",
            "minSendable": 1_500,
            "maxSendable": 100_000_000,
            "allowsNostr": true,
            "nostrPubkey": "AB".repeat(32),
            "commentAllowed": 5,
        })
    }

    #[test]
    fn addresses_lead_to_their_provider() {
        assert_eq!(
            address_url(" Alice.B+tips@Pay.Example ").unwrap().as_str(),
            "https://pay.example/.well-known/lnurlp/alice.b+tips"
        );
        for bad in [
            "",
            "alice",
            "@pay.example",
            "alice@localhost",
            "alice@127.0.0.1",
            "alice@pay.example/evil",
            "alice@pay.example:8080",
            "a/../b@pay.example",
            "alice@evil@pay.example",
        ] {
            assert_eq!(address_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn endpoints_are_checked() {
        let parsed = parse_endpoint(&endpoint()).unwrap();
        assert_eq!(parsed.nostr_pubkey, Some("ab".repeat(32)));
        assert_eq!(parsed.check_amount(2), Ok(()));
        assert_eq!(
            parsed.check_amount(1),
            Err(ZapError::AmountOutOfRange {
                min: 2,
                max: 100_000
            })
        );

        for (field, value) in [
            ("callback", json!("http://pay.example/cb")),
            ("callback", json!("https://127.0.0.1/cb")),
            ("tag", json!("withdrawRequest")),
            ("minSendable", json!("1000")),
            ("minSendable", json!(200_000_000)),
        ] {
            let mut answer = endpoint();
            answer[field] = value;
            assert!(parse_endpoint(&answer).is_err(), "{field}");
        }
        assert_eq!(
            parse_endpoint(&json!({"status": "ERROR", "reason": "no such user"})),
            Err(ZapError::Provider("no such user".into()))
        );
        let mut plain = endpoint();
        plain["allowsNostr"] = json!(false);
        assert_eq!(parse_endpoint(&plain).unwrap().nostr_pubkey, None);
    }

    #[test]
    fn the_callback_keeps_its_own_parameters() {
        let endpoint = parse_endpoint(&endpoint()).unwrap();
        let pairs =
            |url: Url| -> Vec<(String, String)> { url.query_pairs().into_owned().collect() };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            pairs(endpoint.invoice_url(21, Some(r#"{"a":"b&c"}"#), "public")),
            [
                pair("user", "alice"),
                pair("amount", "21000"),
                pair("nostr", r#"{"a":"b&c"}"#)
            ]
        );
        assert_eq!(
            pairs(endpoint.invoice_url(21, None, "Grüße!")),
            [
                pair("user", "alice"),
                pair("amount", "21000"),
                pair("comment", "Grüße")
            ]
        );
    }

    #[test]
    fn invoice_amounts_are_exact() {
        for (invoice, msats) in [
            ("lnbc210n1pabc", Some(21_000)),
            ("LNBC1U1PABC", Some(100_000)),
            ("lnbc2m1pabc", Some(200_000_000)),
            ("lnbc10p1pabc", Some(1)),
            ("lnbc15p1pabc", None),
            // No amount: the `1` belongs to the data, not to the amount.
            ("lnbc1pabc", None),
            ("lntb210n1pabc", None),
            ("lnbcrt210n1pabc", None),
            ("lnbc999999999999999999m1pabc", None),
            ("", None),
        ] {
            assert_eq!(invoice_msats(invoice), msats, "{invoice}");
        }
    }

    #[test]
    fn an_invoice_over_another_amount_is_refused() {
        let answer = json!({"pr": "lnbc210n1pabc", "verify": "https://pay.example/v/1"});
        let invoice = parse_invoice(&answer, 21).unwrap();
        assert_eq!(invoice.verify.unwrap().as_str(), "https://pay.example/v/1");
        for sats in [20, 22, 210] {
            assert_eq!(parse_invoice(&answer, sats), Err(ZapError::InvoiceMismatch));
        }
        assert_eq!(
            parse_invoice(&json!({}), 21),
            Err(ZapError::InvoiceMismatch)
        );
        let odd = json!({"pr": "lnbc210001p1pabc"});
        assert_eq!(parse_invoice(&odd, 21), Err(ZapError::InvoiceMismatch));
    }

    #[test]
    fn only_this_invoice_can_be_settled() {
        let paid = json!({"settled": true, "pr": "LNBC210N1PABC"});
        assert!(parse_settled(&paid, "lnbc210n1pabc"));
        assert!(!parse_settled(&paid, "lnbc210n1pxyz"));
        assert!(parse_settled(&json!({"settled": true}), "lnbc210n1pabc"));
        assert!(!parse_settled(&json!({"settled": "yes"}), "lnbc210n1pabc"));
    }
}
