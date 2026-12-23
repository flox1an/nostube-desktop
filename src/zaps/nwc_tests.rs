use super::*;
use futures::SinkExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio_tungstenite::tungstenite::Message;

/// How the simulated wallet reacts to a request.
#[derive(Clone, Copy)]
enum Behaviour {
    Pay,
    Refuse,
    Silent,
}

struct FakeWallet {
    uri: String,
    requests: Arc<AtomicUsize>,
}

/// A relay with a wallet behind it. It moves no money.
async fn fake_wallet(behaviour: Behaviour, info: Option<(&str, &str)>, nip44: bool) -> FakeWallet {
    let (wallet, app) = (Keys::generate(), Keys::generate());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay = format!("ws://{}", listener.local_addr().unwrap());
    let uri = NostrWalletConnectUri::new(
        wallet.public_key(),
        vec![RelayUrl::parse(&relay).unwrap()],
        app.secret_key().clone(),
        None,
    )
    .to_string();
    let info = info.map(|(methods, encryption)| {
        EventBuilder::new(Kind::WalletConnectInfo, methods)
            .tag(Tag::parse(["encryption", encryption]).unwrap())
            .finalize(&wallet)
            .unwrap()
    });
    let requests = Arc::new(AtomicUsize::new(0));
    let seen = requests.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let mut answers_to = Value::Null;
            while let Some(Ok(frame)) = socket.next().await {
                let Message::Text(text) = frame else { continue };
                let message: Value = serde_json::from_str(&text).unwrap();
                let mut replies = Vec::new();
                if message[0] == "REQ" {
                    if message[2]["kinds"][0] == 13194 {
                        replies.extend(info.iter().map(|info| json!(["EVENT", message[1], info])));
                    } else {
                        answers_to = message[1].clone();
                    }
                    replies.push(json!(["EOSE", message[1]]));
                } else if message[0] == "EVENT" {
                    let event: Event = serde_json::from_value(message[1].clone()).unwrap();
                    seen.fetch_add(1, Ordering::SeqCst);
                    replies.push(json!(["OK", event.id, true, ""]));
                    let cipher = if nip44 {
                        Nip47Ciphers::NIP44V2
                    } else {
                        Nip47Ciphers::NIP04
                    };
                    let decrypted =
                        cipher.decrypt(wallet.secret_key(), &app.public_key(), &event.content);
                    // A wallet that cannot read the request stays silent.
                    let Ok(plaintext) = decrypted else { continue };
                    let request: Value = serde_json::from_str(&plaintext).unwrap();
                    assert!(event.tags.expiration().is_some());
                    let answer = match behaviour {
                        Behaviour::Pay => json!({
                            "result_type": request["method"], "error": null,
                            "result": {"preimage": "00"}
                        }),
                        Behaviour::Refuse => json!({
                            "result_type": request["method"], "result": null,
                            "error": {"code": "A_NEW_CODE", "message": "Not enough sats"}
                        }),
                        Behaviour::Silent => continue,
                    };
                    let content = cipher
                        .encrypt(wallet.secret_key(), &app.public_key(), &answer.to_string())
                        .unwrap();
                    let response = EventBuilder::new(Kind::WalletConnectResponse, content)
                        .tag(Tag::public_key(app.public_key()))
                        .tag(Tag::event(event.id))
                        .finalize(&wallet)
                        .unwrap();
                    replies.push(json!(["EVENT", answers_to, response]));
                }
                for reply in replies {
                    let frame = Message::Text(reply.to_string().into());
                    if socket.send(frame).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    FakeWallet { uri, requests }
}

const PAY: Option<(&str, &str)> = Some(("pay_invoice get_info", "nip44_v2 nip04"));

fn wallet(uri: &str, nip44: bool) -> Wallet {
    Wallet {
        uri: uri.to_string(),
        nip44,
    }
}

#[tokio::test]
async fn a_connected_wallet_pays() {
    let fake = fake_wallet(Behaviour::Pay, PAY, true).await;
    let connected = Wallet::connect(&format!(" {} ", fake.uri)).await.unwrap();
    assert!(connected.nip44);
    assert_eq!(connected.pay("lnbc210n1pabc", None).await, PayOutcome::Paid);
    assert_eq!(fake.requests.load(Ordering::SeqCst), 1);

    let restored = Wallet::from_json(&connected.to_json().unwrap()).unwrap();
    assert!(restored == connected);
    assert_eq!(restored.label(), "127.0.0.1");
}

#[tokio::test]
async fn old_wallets_get_nip04() {
    let info = Some(("pay_invoice", "nip04"));
    let fake = fake_wallet(Behaviour::Pay, info, false).await;
    let connected = Wallet::connect(&fake.uri).await.unwrap();
    assert!(!connected.nip44);
    assert_eq!(connected.pay("lnbc210n1pabc", None).await, PayOutcome::Paid);
}

#[tokio::test]
async fn a_wallet_without_an_info_event_is_asked() {
    let fake = fake_wallet(Behaviour::Pay, None, true).await;
    assert!(Wallet::connect(&fake.uri).await.unwrap().nip44);
}

#[tokio::test]
async fn a_read_only_connection_is_refused() {
    let info = Some(("get_balance get_info", "nip44_v2"));
    let fake = fake_wallet(Behaviour::Pay, info, true).await;
    let result = Wallet::connect(&fake.uri).await;
    assert_eq!(result.err(), Some(ConnectError::CannotPay));
}

#[tokio::test]
async fn an_unknown_error_code_is_still_a_refusal() {
    let fake = fake_wallet(Behaviour::Refuse, PAY, true).await;
    let outcome = wallet(&fake.uri, true).pay("lnbc210n1pabc", None).await;
    assert_eq!(outcome, PayOutcome::Refused("Not enough sats".into()));
}

#[tokio::test]
async fn silence_is_unconfirmed_and_sent_only_once() {
    let fake = fake_wallet(Behaviour::Silent, PAY, true).await;
    let outcome = wallet(&fake.uri, true)
        .pay_within("lnbc210n1pabc", None, Duration::from_millis(700))
        .await;
    assert_eq!(outcome, PayOutcome::Unconfirmed);
    assert_eq!(fake.requests.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_early_connection_is_used_only_while_it_lasts() {
    let fake = fake_wallet(Behaviour::Pay, PAY, true).await;
    let wallet = wallet(&fake.uri, true);
    let line = wallet.open_line().await;
    assert!(line.is_some());
    assert_eq!(fake.requests.load(Ordering::SeqCst), 0);
    assert_eq!(wallet.pay("lnbc210n1pabc", line).await, PayOutcome::Paid);

    let line = wallet.open_line().await.unwrap();
    line.0.disconnect().await;
    let outcome = wallet.pay("lnbc210n1pabc", Some(line)).await;
    assert_eq!(outcome, PayOutcome::Paid);
    assert_eq!(fake.requests.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn bad_connection_strings_are_refused_at_once() {
    for bad in [
        "",
        "https://example.com",
        "nostr+walletconnect://abc?relay=x",
    ] {
        let result = Wallet::connect(bad).await;
        assert_eq!(result.err(), Some(ConnectError::InvalidUri), "{bad}");
    }
}
