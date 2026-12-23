use qrcode::QrCode;

use super::*;

fn signed_event(signer: &Keys, recipient: &PublicKey, payload: &serde_json::Value) -> Event {
    let plaintext = serde_json::to_string(payload).unwrap();
    let encrypted = signer.nip44_encrypt(recipient, &plaintext).unwrap();
    EventBuilder::new(Kind::NostrConnect, encrypted)
        .tag(Tag::public_key(*recipient))
        .finalize(signer)
        .unwrap()
}

#[test]
fn connect_uri_encodes_metadata_and_permissions() {
    let keys = Keys::generate();
    let client_pubkey = keys.public_key().to_hex();
    let relays = vec![
        "wss://relay.one".to_string(),
        "wss://relay.two/path".to_string(),
    ];
    let uri = build_connect_uri(&client_pubkey, &relays, "s3cr3t").unwrap();

    assert!(uri.starts_with(&format!("nostrconnect://{client_pubkey}?")));
    // Query values must be URL-encoded in the raw URI.
    assert!(uri.contains("name=nostube-desktop"));
    assert!(uri.contains("url=https%3A%2F%2Fnostu.be"));
    assert!(uri.contains("image=https%3A%2F%2Fnostu.be%2Fapple-touch-icon.png"));
    assert!(uri.contains("sign_event%3A0"));
    assert!(!uri.contains("sign_event:0"));

    let parsed = url::Url::parse(&uri).unwrap();
    assert_eq!(parsed.scheme(), "nostrconnect");
    assert_eq!(parsed.host_str(), Some(client_pubkey.as_str()));
    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let value = |key: &str| {
        pairs
            .iter()
            .find(|(k, _)| k.as_str() == key)
            .map(|(_, v)| v.clone())
    };
    let expected_perms = CONNECT_PERMISSIONS.join(",");
    assert_eq!(value("secret").as_deref(), Some("s3cr3t"));
    assert_eq!(value("name").as_deref(), Some(APP_NAME));
    assert_eq!(value("url").as_deref(), Some(APP_URL));
    assert_eq!(value("image").as_deref(), Some(APP_ICON_URL));
    assert_eq!(value("perms").as_deref(), Some(expected_perms.as_str()));
    let relay_params: Vec<&str> = pairs
        .iter()
        .filter(|(k, _)| k.as_str() == "relay")
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(
        relay_params,
        relays.iter().map(String::as_str).collect::<Vec<_>>()
    );

    assert!(build_connect_uri("not-a-pubkey", &relays, "s3cr3t").is_err());
    assert!(build_connect_uri(&client_pubkey, &[], "s3cr3t").is_err());
    assert!(build_connect_uri(&client_pubkey, &relays, "  ").is_err());
}

#[test]
fn pairing_attempt_trims_dedupes_and_falls_back() {
    let relays = vec![
        "  wss://relay.one  ".to_string(),
        "wss://relay.one".to_string(),
        "   ".to_string(),
        "wss://relay.two".to_string(),
    ];
    let attempt = PairingAttempt::new(&relays).unwrap();
    assert_eq!(
        attempt.relays,
        vec!["wss://relay.one".to_string(), "wss://relay.two".to_string()]
    );
    assert_eq!(attempt.client_pubkey_hex.len(), 64);
    assert_eq!(attempt.secret.len(), 64);
    assert!(attempt.uri.contains(&format!("secret={}", attempt.secret)));
    assert!(
        attempt
            .uri
            .starts_with(&format!("nostrconnect://{}?", attempt.client_pubkey_hex))
    );

    let fallback = PairingAttempt::new(&[]).unwrap();
    let expected: Vec<String> = DEFAULT_RELAYS.iter().map(|r| (*r).to_owned()).collect();
    assert_eq!(fallback.relays, expected);
}

#[test]
fn session_json_roundtrip_and_validation() {
    let keys = Keys::generate();
    let user = Keys::generate();
    let session = Nip46Session {
        user_pubkey: user.public_key().to_hex(),
        remote_pubkey: keys.public_key().to_hex(),
        client_secret_hex: keys.secret_key().to_secret_hex(),
        relays: vec![
            "wss://relay.one".to_string(),
            "  wss://relay.two/  ".to_string(),
            "wss://relay.one".to_string(),
        ],
        created_at: 1_234,
        granted_permissions: vec!["sign_event:10020".to_string()],
    };

    let json = session.to_json().unwrap();
    let parsed = Nip46Session::from_json(&json).unwrap();
    assert_eq!(parsed.user_pubkey, session.user_pubkey);
    assert_eq!(parsed.remote_pubkey, session.remote_pubkey);
    assert_eq!(parsed.client_secret_hex, session.client_secret_hex);
    assert_eq!(
        parsed.relays,
        vec![
            "wss://relay.one".to_string(),
            "wss://relay.two/".to_string()
        ]
    );
    assert_eq!(parsed.created_at, session.created_at);
    assert_eq!(
        parsed.granted_permissions,
        vec!["sign_event:10020".to_string()]
    );
    assert_eq!(
        parsed.client_pubkey_hex().unwrap(),
        keys.public_key().to_hex()
    );

    // Legacy session JSON without `granted_permissions` still parses cleanly.
    let mut legacy = serde_json::to_value(&session).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("granted_permissions");
    let parsed_legacy = Nip46Session::from_json(&legacy.to_string()).unwrap();
    assert!(parsed_legacy.granted_permissions.is_empty());

    let bad = |field: &str, value: serde_json::Value| {
        let mut raw = serde_json::to_value(&session).unwrap();
        raw[field] = value;
        Nip46Session::from_json(&raw.to_string())
    };
    assert!(bad("user_pubkey", serde_json::json!("not-hex")).is_err());
    assert!(bad("remote_pubkey", serde_json::json!("00")).is_err());
    assert!(bad("client_secret_hex", serde_json::json!("not-hex")).is_err());
    assert!(bad("relays", serde_json::json!([])).is_err());
    assert!(bad("relays", serde_json::json!(["   "])).is_err());
    assert!(bad("relays", serde_json::json!(["https://not-a-relay"])).is_err());
}

#[test]
fn qr_bgra_has_expected_dimensions_and_colors() {
    let uri = "nostrconnect://abc?secret=xyz";
    let (width, height, pixels) = qr_bgra(uri, 260).unwrap();
    assert_eq!(width, height);
    assert!(width >= 260);
    assert_eq!(pixels.len(), (width * height * 4) as usize);
    assert!(pixels.as_chunks::<4>().0.iter().all(|px| px[3] == 255));

    let dark = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] == 0 && px[1] == 0 && px[2] == 0)
        .count();
    let light = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px.iter().all(|&b| b == 255))
        .count();
    assert!(dark > 0);
    assert!(light > dark);
    // Top-left corner lies in the quiet zone.
    assert_eq!(&pixels[0..4], &[255u8, 255, 255, 255][..]);

    let code = QrCode::new(uri.as_bytes()).unwrap();
    let total_modules = code.width() as u32 + 8;
    assert_eq!(width % total_modules, 0);
    assert_eq!(width / total_modules, 260u32.div_ceil(total_modules).max(1));
}

#[test]
fn pairing_messages_validate_secret_and_decode() {
    let client_keys = Keys::generate();
    let signer_keys = Keys::generate();
    let client_pubkey = client_keys.public_key();
    let secret = "correct-secret";

    let decode = |payload: serde_json::Value| {
        let event = signed_event(&signer_keys, &client_pubkey, &payload);
        assert_eq!(event.kind, Kind::NostrConnect);
        let plaintext = decrypt_event(&client_keys, &event.pubkey, &event.content).unwrap();
        classify_pairing_message(&parse_message(&plaintext).unwrap(), secret)
    };

    assert_eq!(
        decode(serde_json::json!({"result": secret})),
        PairingAction::Confirmed
    );
    assert_eq!(
        decode(serde_json::json!({"result": "wrong-secret"})),
        PairingAction::Ignore
    );
    assert_eq!(
        decode(serde_json::json!({"result": "ack"})),
        PairingAction::Ignore
    );
    assert_eq!(
        decode(serde_json::json!({"result": secret, "error": "denied"})),
        PairingAction::Ignore
    );
    assert_eq!(
        decode(serde_json::json!({
            "id": "req1",
            "method": "connect",
            "params": [signer_keys.public_key().to_hex(), secret],
        })),
        PairingAction::ConfirmedWithAck
    );
    assert_eq!(
        decode(serde_json::json!({
            "id": "req2",
            "method": "connect",
            "params": [signer_keys.public_key().to_hex(), "wrong-secret"],
        })),
        PairingAction::Ignore
    );

    let event = signed_event(
        &signer_keys,
        &client_pubkey,
        &serde_json::json!({"result": secret}),
    );
    let wrong_keys = Keys::generate();
    assert!(decrypt_event(&wrong_keys, &event.pubkey, &event.content).is_none());

    let flexible = parse_message(
        r#"{"id":"x","method":"connect","params":"oops","result":null,"error":null}"#,
    )
    .unwrap();
    assert_eq!(flexible.id.as_deref(), Some("x"));
    assert!(flexible.params.is_empty());
    assert!(flexible.error.is_none());
}

enum FakeSignerBehavior {
    Valid(Keys),
    TamperedContent(Keys),
    WrongAuthor(Keys),
    StaleGeneration(Keys, u64),
    Reject(String),
    Timeout,
    Cancel,
}

struct FakeSigner {
    behavior: FakeSignerBehavior,
}

impl EventSigner for FakeSigner {
    fn sign_event<'a>(
        &'a self,
        request: SignRequest,
        active_pubkey: &'a str,
        active_generation: u64,
        _timeout: Duration,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SignOutcome> + Send + 'a>> {
        let outcome = match &self.behavior {
            FakeSignerBehavior::Valid(keys) => {
                let event = build_signed_from_request(keys, &request, &request.unsigned_content);
                match verify_signed_event(&request, &event, active_pubkey, active_generation) {
                    Ok(()) => SignOutcome::Signed {
                        event,
                        generation: active_generation,
                    },
                    Err(err) => err,
                }
            }
            FakeSignerBehavior::TamperedContent(keys) => {
                let event = build_signed_from_request(keys, &request, "tampered content");
                match verify_signed_event(&request, &event, active_pubkey, active_generation) {
                    Ok(()) => SignOutcome::Signed {
                        event,
                        generation: active_generation,
                    },
                    Err(err) => err,
                }
            }
            FakeSignerBehavior::WrongAuthor(other_keys) => {
                let event =
                    build_signed_from_request(other_keys, &request, &request.unsigned_content);
                match verify_signed_event(&request, &event, active_pubkey, active_generation) {
                    Ok(()) => SignOutcome::Signed {
                        event,
                        generation: active_generation,
                    },
                    Err(err) => err,
                }
            }
            FakeSignerBehavior::StaleGeneration(keys, response_generation) => {
                let event = build_signed_from_request(keys, &request, &request.unsigned_content);
                match verify_signed_event(&request, &event, active_pubkey, *response_generation) {
                    Ok(()) => SignOutcome::Signed {
                        event,
                        generation: *response_generation,
                    },
                    Err(err) => err,
                }
            }
            FakeSignerBehavior::Reject(reason) => SignOutcome::Rejected {
                reason: reason.clone(),
            },
            FakeSignerBehavior::Timeout => SignOutcome::Timeout,
            FakeSignerBehavior::Cancel => SignOutcome::Cancelled,
        };
        Box::pin(async move { outcome })
    }
}

fn build_signed_from_request(keys: &Keys, request: &SignRequest, content: &str) -> Event {
    let mut builder = EventBuilder::new(Kind::from_u16(request.unsigned_kind), content);
    for raw_tag in &request.unsigned_tags {
        if let Ok(tag) = Tag::parse(raw_tag.clone()) {
            builder = builder.tag(tag);
        }
    }
    builder.finalize(keys).unwrap()
}

fn sample_follow_set_request(author_pubkey: &str, generation: u64) -> SignRequest {
    SignRequest {
        action: CommunityAction::FollowSet,
        expected_author_pubkey: author_pubkey.to_string(),
        unsigned_kind: CommunityAction::FollowSet.kind(),
        unsigned_content: "".to_string(),
        unsigned_tags: vec![vec!["p".to_string(), "a".repeat(64)]],
        session_generation: generation,
    }
}

fn sample_session(user: &Keys, transport: &Keys, permissions: Vec<String>) -> Nip46Session {
    Nip46Session {
        user_pubkey: user.public_key().to_hex(),
        remote_pubkey: Keys::generate().public_key().to_hex(),
        client_secret_hex: transport.secret_key().to_secret_hex(),
        relays: vec!["wss://relay.example".to_string()],
        created_at: 1_700_000_000,
        granted_permissions: permissions,
    }
}

#[test]
fn permissions_include_targeted_community_kinds_without_blanket_sign_event() {
    assert!(!CONNECT_PERMISSIONS.contains(&"sign_event"));
    for perm in community_permissions() {
        assert!(
            CONNECT_PERMISSIONS.contains(&perm.as_str()),
            "missing permission {perm} in CONNECT_PERMISSIONS"
        );
        assert!(perm.starts_with("sign_event:"));
    }
    assert!(CONNECT_PERMISSIONS.contains(&"sign_event:10020"));
}

#[test]
fn follow_set_permission_check_requires_explicit_10020() {
    let user = Keys::generate();
    let transport = Keys::generate();

    let with_10020 = sample_session(&user, &transport, vec!["sign_event:10020".to_string()]);
    assert!(has_permission_for_action(
        &with_10020,
        CommunityAction::FollowSet
    ));
    assert!(!has_permission_for_action(
        &with_10020,
        CommunityAction::MuteList
    ));

    let without_10020 = sample_session(
        &user,
        &transport,
        vec!["get_public_key".to_string(), "sign_event:1".to_string()],
    );
    assert!(!has_permission_for_action(
        &without_10020,
        CommunityAction::FollowSet
    ));

    // Blanket wildcard `sign_event` is intentionally NOT accepted.
    let blanket = sample_session(&user, &transport, vec!["sign_event".to_string()]);
    assert!(!has_permission_for_action(
        &blanket,
        CommunityAction::FollowSet
    ));
}

#[tokio::test]
async fn valid_sign_succeeds() {
    let user = Keys::generate();
    let author = user.public_key().to_hex();
    let request = sample_follow_set_request(&author, 1);
    let signer = FakeSigner {
        behavior: FakeSignerBehavior::Valid(user),
    };

    let outcome = signer
        .sign_event(request.clone(), &author, 1, Duration::from_secs(5))
        .await;
    match outcome {
        SignOutcome::Signed { event, generation } => {
            assert_eq!(generation, 1);
            assert_eq!(event.pubkey.to_hex(), author);
            assert_eq!(event.kind.as_u16(), 10020);
            assert!(event.verify().is_ok());
        }
        other => panic!("expected Signed outcome, got {other:?}"),
    }
}

#[tokio::test]
async fn tampered_content_fails_verification() {
    let user = Keys::generate();
    let author = user.public_key().to_hex();
    let request = sample_follow_set_request(&author, 2);
    let signer = FakeSigner {
        behavior: FakeSignerBehavior::TamperedContent(user),
    };

    let outcome = signer
        .sign_event(request, &author, 2, Duration::from_secs(5))
        .await;
    assert!(matches!(outcome, SignOutcome::VerificationFailed { .. }));
}

#[tokio::test]
async fn wrong_author_pubkey_fails_verification() {
    let user = Keys::generate();
    let attacker = Keys::generate();
    let author = user.public_key().to_hex();
    let request = sample_follow_set_request(&author, 3);
    let signer = FakeSigner {
        behavior: FakeSignerBehavior::WrongAuthor(attacker),
    };

    let outcome = signer
        .sign_event(request, &author, 3, Duration::from_secs(5))
        .await;
    assert!(matches!(outcome, SignOutcome::VerificationFailed { .. }));
}

#[tokio::test]
async fn late_response_with_stale_generation_returns_account_changed() {
    let user = Keys::generate();
    let author = user.public_key().to_hex();
    let request = sample_follow_set_request(&author, 1);
    let signer = FakeSigner {
        behavior: FakeSignerBehavior::StaleGeneration(user, 2),
    };

    let outcome = signer
        .sign_event(request, &author, 2, Duration::from_secs(5))
        .await;
    assert!(matches!(outcome, SignOutcome::AccountChanged));
}

#[tokio::test]
async fn rejection_timeout_and_cancellation_produce_no_signed_event() {
    let user = Keys::generate();
    let author = user.public_key().to_hex();
    let request = sample_follow_set_request(&author, 1);

    let rejected = FakeSigner {
        behavior: FakeSignerBehavior::Reject("user denied".to_string()),
    }
    .sign_event(request.clone(), &author, 1, Duration::from_secs(5))
    .await;
    assert!(matches!(rejected, SignOutcome::Rejected { .. }));

    let timed_out = FakeSigner {
        behavior: FakeSignerBehavior::Timeout,
    }
    .sign_event(request.clone(), &author, 1, Duration::from_secs(5))
    .await;
    assert!(matches!(timed_out, SignOutcome::Timeout));

    let cancelled = FakeSigner {
        behavior: FakeSignerBehavior::Cancel,
    }
    .sign_event(request, &author, 1, Duration::from_secs(5))
    .await;
    assert!(matches!(cancelled, SignOutcome::Cancelled));
}

#[tokio::test]
async fn transport_key_must_be_distinct_from_user_author_pubkey() {
    let user = Keys::generate();
    let transport = Keys::generate();
    assert_ne!(user.public_key(), transport.public_key());

    let same_key_session =
        sample_session(&transport, &transport, vec!["sign_event:10020".to_string()]);
    let transport_hex = transport.public_key().to_hex();
    let request = sample_follow_set_request(&transport_hex, 1);

    let outcome = sign_event_with_session(
        &same_key_session,
        request,
        &transport_hex,
        1,
        Duration::from_secs(5),
    )
    .await;
    assert!(matches!(outcome, SignOutcome::VerificationFailed { .. }));
}
