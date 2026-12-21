use super::super::socket::parse_filter;
use super::*;

fn check<F: Future<Output = ()>>(run: impl FnOnce(Ws, String) -> F) {
    let dir = Fixture::new();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let proxy =
        VideoProxy::with_relay(&rt, MediaCache::new(dir.0.clone()), Some(dir.db())).unwrap();
    let url = proxy.relay_url().unwrap();
    rt.block_on(async {
        let (ws, _) = connect_async(&url).await.unwrap();
        run(ws, url).await;
    });
}

async fn publish(ws: &mut Ws, e: &Event) {
    send(ws, json!(["EVENT", e])).await;
    assert_eq!(read(ws).await, json!(["OK", e.id, true, ""]));
}
async fn empty(ws: &mut Ws, id: &str, f: Value) {
    send(ws, json!(["REQ", id, f])).await;
    assert_eq!(read(ws).await, json!(["EOSE", id]));
}

#[test]
fn filter_limits_are_bounded_and_zero_is_preserved() {
    for (f, n) in [
        (json!({}), 100),
        (json!({"limit":0}), 0),
        (json!({"limit":1}), 1),
        (json!({"limit":999}), 500),
    ] {
        assert_eq!(parse_filter(&f).unwrap().limit, Some(n));
    }
}

#[test]
fn filter_hex_fields_require_full_lowercase_values() {
    for key in ["ids", "authors", "#e", "#p"] {
        for v in [
            "a".repeat(63),
            "A".repeat(64),
            "f".repeat(65),
            "z".repeat(64),
        ] {
            assert!(parse_filter(&json!({(key):[v]})).is_none());
        }
        assert!(parse_filter(&json!({(key):["a".repeat(64)]})).is_some());
    }
}

#[test]
fn invalid_filter_types_cannot_broaden_a_query() {
    for f in [
        json!([]),
        json!(false),
        json!({"#tag":["x"]}),
        json!({"#1":["x"]}),
        json!({"#x":[123]}),
        json!({"kinds":null}),
        json!({"kinds":[65536]}),
        json!({"since":-1}),
        json!({"limit":0.5}),
        json!({"authors":"x"}),
        json!({"search":null}),
    ] {
        assert!(parse_filter(&f).is_none(), "{f}");
    }
}

#[test]
fn malformed_frames_recover_on_same_socket() {
    check(|mut ws, _| async move {
        for raw in ["{", "{}", "[]", "[null]", r#"["BOGUS"]"#] {
            ws.send(Message::Text(raw.into())).await.unwrap();
            assert_eq!(read(&mut ws).await[0], "NOTICE");
        }
        ws.send(Message::Binary(vec![1].into())).await.unwrap();
        assert_eq!(read(&mut ws).await[0], "NOTICE");
        empty(&mut ws, "ok", json!({})).await;
    })
}

#[test]
fn invalid_requests_receive_closed_and_64_characters_work() {
    check(|mut ws, _| async move {
        for req in [
            json!(["REQ", "", {}]),
            json!(["REQ", "a".repeat(65), {}]),
            json!(["REQ", 42, {}]),
            json!(["REQ", "x"]),
            json!(["REQ", "x", {}, null]),
            json!(["REQ", "x", {}, {}, {}, {}, {}, {}, {}, {}, {}]),
        ] {
            send(&mut ws, req).await;
            let response = read(&mut ws).await;
            assert_eq!(response[0], "CLOSED");
            assert!(response[2].as_str().unwrap().starts_with("invalid:"));
        }
        empty(&mut ws, &"ü".repeat(64), json!({})).await;
    })
}

#[test]
fn subscription_capacity_allows_replacement_and_is_released_by_close() {
    check(|mut ws, _| async move {
        for i in 0..32 {
            empty(&mut ws, &i.to_string(), json!({})).await;
        }
        empty(&mut ws, "0", json!({})).await;
        send(&mut ws, json!(["REQ", "extra", {}])).await;
        let reply = read(&mut ws).await;
        assert_eq!(reply[0], "CLOSED");
        assert!(reply[2].as_str().unwrap().starts_with("rate-limited:"));
        send(&mut ws, json!(["CLOSE", "0"])).await;
        empty(&mut ws, "extra", json!({})).await;
    })
}

#[test]
fn same_id_is_scoped_to_connection() {
    check(|mut ws, url| async move {
        let (mut peer, _) = connect_async(url).await.unwrap();
        empty(&mut ws, "x", json!({})).await;
        empty(&mut peer, "x", json!({})).await;
        send(&mut ws, json!(["CLOSE", "x"])).await;
        let e = event(&Keys::generate(), 1, 1, &[], "hello");
        publish(&mut ws, &e).await;
        assert_eq!(read(&mut peer).await, json!(["EVENT", "x", e]));
        empty(&mut ws, "barrier", json!({"limit":0})).await;
    })
}

#[test]
fn new_request_overwrites_previous_live_filter() {
    check(|mut ws, url| async move {
        let (mut peer, _) = connect_async(url).await.unwrap();
        empty(&mut ws, "x", json!({"kinds":[1]})).await;
        empty(&mut ws, "x", json!({"kinds":[21]})).await;
        let k = Keys::generate();
        publish(&mut peer, &event(&k, 1, 1, &[], "skip")).await;
        let e = event(&k, 21, 2, &[], "include");
        publish(&mut peer, &e).await;
        assert_eq!(read(&mut ws).await, json!(["EVENT", "x", e]));
    })
}

#[test]
fn zero_limit_skips_history_empty_lists_never_match_live() {
    check(|mut ws, url| async move {
        let (mut peer, _) = connect_async(url).await.unwrap();
        let k = Keys::generate();
        publish(&mut peer, &event(&k, 1, 1, &[&["t", "one"]], "old")).await;
        for key in ["ids", "authors", "kinds", "#t"] {
            empty(&mut ws, key, json!({(key):[]})).await;
        }
        empty(&mut ws, "live", json!({"limit":0})).await;
        for ts in 2..5 {
            let e = event(&k, 1, ts, &[&["t", "one"]], "new");
            publish(&mut peer, &e).await;
            assert_eq!(read(&mut ws).await, json!(["EVENT", "live", e]));
        }
    })
}

#[test]
fn search_in_live_mode_checks_title_and_kind() {
    check(|mut ws, url| async move {
        let (mut peer, _) = connect_async(url).await.unwrap();
        empty(
            &mut ws,
            "search",
            json!({"kinds":[21],"search":"Meer","limit":0}),
        )
        .await;
        let k = Keys::generate();
        publish(&mut peer, &event(&k, 1, 1, &[], "Meer")).await;
        publish(&mut peer, &event(&k, 21, 2, &[], "Berg")).await;
        let e = event(&k, 21, 3, &[&["title", "Am Meer"]], "");
        publish(&mut peer, &e).await;
        assert_eq!(read(&mut ws).await, json!(["EVENT", "search", e]));
    })
}

#[test]
fn or_filters_have_independent_limits_and_one_sorted_result() {
    check(|mut ws, _| async move {
        let k = Keys::generate();
        let a = event(&k, 1, 2, &[], "a");
        let b = event(&k, 21, 3, &[], "b");
        for e in [&b, &a, &event(&k, 1, 1, &[], "old")] {
            publish(&mut ws, e).await;
        }
        send(
            &mut ws,
            json!(["REQ","x",{"kinds":[1],"limit":1},{"since":2,"until":3}]),
        )
        .await;
        for e in [b, a] {
            assert_eq!(read(&mut ws).await, json!(["EVENT", "x", e]));
        }
        assert_eq!(read(&mut ws).await, json!(["EOSE", "x"]));
    })
}

#[test]
fn duplicate_ok_does_not_repeat_delivery() {
    check(|mut ws, _| async move {
        empty(&mut ws, "x", json!({})).await;
        let e = event(&Keys::generate(), 1, 1, &[], "hello");
        publish(&mut ws, &e).await;
        assert_eq!(read(&mut ws).await, json!(["EVENT", "x", e]));
        send(&mut ws, json!(["EVENT", e])).await;
        let reply = read(&mut ws).await;
        assert_eq!(reply[2], true);
        assert!(reply[3].as_str().unwrap().starts_with("duplicate:"));
        empty(&mut ws, "barrier", json!({"limit":0})).await;
    })
}

#[test]
fn invalid_and_restricted_events_leave_no_history() {
    check(|mut ws, _| async move {
        let k = Keys::generate();
        let e = event(&k, 1, 1, &[], "tampered");
        let mut bad = json!(e);
        bad["sig"] = json!("0".repeat(128));
        for (msg, prefix) in [
            (json!(["EVENT", bad]), "invalid:"),
            (json!(["EVENT", e, {}]), "invalid:"),
            (
                json!(["EVENT", event(&k, 4, 1, &[], "private")]),
                "restricted:",
            ),
        ] {
            send(&mut ws, msg).await;
            let reply = read(&mut ws).await;
            assert_eq!(reply[0], "OK");
            assert_eq!(reply[2], false);
            assert!(reply[3].as_str().unwrap().starts_with(prefix));
        }
        empty(&mut ws, "history", json!({})).await;
    })
}

#[test]
fn negentropy_protocol_errors_leave_regular_subscription_alive() {
    check(|mut ws, _| async move {
        empty(&mut ws, "same", json!({})).await;
        for msg in [
            json!(["NEG-MSG", "same", "61"]),
            json!(["NEG-OPEN", "same", {}, "zz"]),
            json!(["NEG-OPEN", "same", {}, "1"]),
            json!(["NEG-OPEN", "same", null, "61"]),
        ] {
            send(&mut ws, msg).await;
            let reply = read(&mut ws).await;
            assert_eq!(reply[0], "NEG-ERR");
            assert_eq!(reply[1], "same");
        }
        send(&mut ws, json!(["NEG-CLOSE", "same"])).await;
        let e = event(&Keys::generate(), 1, 1, &[], "hello");
        publish(&mut ws, &e).await;
        assert_eq!(read(&mut ws).await, json!(["EVENT", "same", e]));
    })
}

#[test]
fn browser_origin_wrong_host_and_stale_token_are_denied() {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    check(|_, url| async move {
        for (name, value) in [
            ("origin", "https://example.invalid"),
            ("host", "example.invalid"),
        ] {
            let mut req = url.clone().into_client_request().unwrap();
            req.headers_mut().insert(name, value.parse().unwrap());
            assert!(connect_async(req).await.is_err());
        }
        assert!(connect_async(format!("{url}0")).await.is_err());
    })
}

#[test]
fn nip11_public_document_matches_limits_and_hides_credentials() {
    check(|_, url| async move {
        let (bare, token) = url.split_once('?').unwrap();
        let res = reqwest::Client::new()
            .get(bare.replace("ws:", "http:"))
            .header("Accept", "application/nostr+json")
            .send()
            .await
            .unwrap();
        assert_eq!(res.headers()["access-control-allow-origin"], "*");
        assert_eq!(res.headers()["content-type"], "application/nostr+json");
        let body = res.text().await.unwrap();
        assert!(!body.contains(token.split_once('=').unwrap().1));
        let info: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            info["limitation"]["max_limit"],
            parse_filter(&json!({"limit":9999})).unwrap().limit.unwrap()
        );
        assert_eq!(
            info["limitation"]["default_limit"],
            parse_filter(&json!({})).unwrap().limit.unwrap()
        );
    })
}
