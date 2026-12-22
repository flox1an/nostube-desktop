use super::*;

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

#[test]
fn report_names_sort_by_time() {
    let at = |ms| report_name(Timestamp::from_millisecond(ms).unwrap(), 42);
    assert_eq!(at(1_778_369_400_007), "crash-20260509-233000-007-42.txt");
    assert!(at(1_778_369_400_999) < at(1_778_369_401_000));
    assert!(is_report_name(&at(0)));
    assert!(!is_report_name(SEEN_FILE));
}

#[test]
fn only_the_newest_reports_are_kept() {
    let all = names(&["crash-3.txt", "crash-1.txt", "crash-2.txt"]);
    assert_eq!(outdated_reports(all.clone(), 2), names(&["crash-1.txt"]));
    assert!(outdated_reports(all, 5).is_empty());
}

#[test]
fn prune_leaves_other_files_alone() {
    let dir = std::env::temp_dir().join(format!("nostube-crash-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..8 {
        std::fs::write(dir.join(format!("crash-{i}.txt")), "").unwrap();
    }
    std::fs::write(dir.join(SEEN_FILE), "").unwrap();
    prune(&dir);
    let mut left = report_names(&dir);
    left.sort();
    assert_eq!(left.first().unwrap(), "crash-3.txt");
    assert_eq!(left.len(), MAX_REPORTS);
    assert!(dir.join(SEEN_FILE).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_report_is_announced_once() {
    let all = names(&["crash-1.txt", "crash-2.txt"]);
    let newest = Some("crash-2.txt".to_string());
    assert_eq!(unseen_report(all.clone(), ""), newest);
    assert_eq!(unseen_report(all.clone(), "crash-1.txt\n"), newest);
    assert_eq!(unseen_report(all, "crash-2.txt"), None);
    assert_eq!(unseen_report(Vec::new(), ""), None);
}

#[test]
fn report_contains_everything_needed() {
    let text = format_report(&Report {
        time: Timestamp::from_second(1_778_369_400).unwrap(),
        thread: "main",
        message: "index out of bounds",
        location: Some("src/main.rs:1:2".into()),
        backtrace: "0: nostube::main".into(),
    });
    for part in [
        "2026-05-09T23:30:00Z",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        "main",
        "src/main.rs:1:2",
        "index out of bounds",
        "0: nostube::main",
    ] {
        assert!(text.contains(part), "{part} missing in:\n{text}");
    }
    let long = "ä".repeat(MAX_MESSAGE_CHARS + 1);
    let text = format_report(&Report {
        time: Timestamp::UNIX_EPOCH,
        thread: "main",
        message: &long,
        location: None,
        backtrace: String::new(),
    });
    assert_eq!(text.matches('ä').count(), MAX_MESSAGE_CHARS);
}

#[test]
fn secrets_are_removed() {
    let hex = "0123456789abcdef".repeat(4);
    for (text, expected) in [
        ("key nsec1qqqsyq!".to_string(), "key [redacted]!"),
        ("NSEC1QQQ".into(), "[redacted]"),
        (format!("SecretKey({hex})"), "SecretKey([redacted])"),
        (
            "bad link bunker://abc?relay=wss://r.example&secret=s3 end".into(),
            "bad link bunker://[redacted]",
        ),
        (
            "\"nostrconnect://abc?metadata=x\" failed".into(),
            "\"nostrconnect://[redacted]\" failed",
        ),
        (
            "GET https://me:pw@example.com/a.mp4?sig=1 failed".into(),
            "GET https://[redacted]@example.com/a.mp4?[redacted] failed",
        ),
        ("{\"secret\": \"s3\"}".into(), "{\"secret\":[redacted]"),
        ("Secret=s3\nnext".into(), "Secret=[redacted]\nnext"),
        ("secret%3Ds3".into(), "secret%[redacted]"),
        ("Bearer abc".into(), "Bearer [redacted]"),
    ] {
        let redacted = redact(&text);
        assert!(redacted.starts_with(expected), "{text} -> {redacted}");
        assert!(!redacted.contains("s3"), "{text} -> {redacted}");
    }
}

#[test]
fn backtraces_stay_readable() {
    let text = "  12: nostr::SecretKey::parse::h0123456789abcdef\n    \
                at ./src/token.rs:12:5\n  13: token::parse\n";
    assert_eq!(redact(text), text);
}

#[test]
fn home_is_shortened() {
    let short = |text, home: &str| shorten_home(text, Some(Path::new(home)));
    assert_eq!(
        short("at /Users/anna/dev/a.rs and /Users/anna", "/Users/anna/"),
        "at ~/dev/a.rs and ~"
    );
    assert_eq!(
        short("/Users/annabel/a.rs", "/Users/anna"),
        "/Users/annabel/a.rs"
    );
    assert_eq!(
        short(
            r#"C:\Users\Anna\a "C:\\Users\\Anna\\b" C:/Users/Anna/c"#,
            r"C:\Users\Anna"
        ),
        r#"~\a "~\\b" ~/c"#
    );
    assert_eq!(shorten_home("/a", None), "/a");
    assert_eq!(short("/a", "/"), "/a");
}

#[test]
fn follow_up_panics_are_recognized() {
    assert!(is_follow_up("panic in a function that cannot unwind"));
    assert!(!is_follow_up("index out of bounds"));
}
