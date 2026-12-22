use super::*;

type Lookup = fn(&str) -> Option<&'static str>;

fn placeholder_count(text: &str) -> usize {
    text.matches("{}").count()
}

#[test]
fn language_metadata_is_stable() {
    assert_eq!(Language::default(), Language::De);
    assert_eq!(Language::De.label(), "Deutsch");
    assert_eq!(Language::En.label(), "English");
    assert_eq!(Language::De.code(), "de");
    assert_eq!(Language::En.code(), "en");
}

#[test]
fn every_key_has_both_translations_with_matching_placeholders() {
    let mut seen = std::collections::HashSet::new();
    for &key in keys() {
        assert!(seen.insert(key), "duplicate translation key: {key}");
        let de = tr(Language::De, key);
        let en = tr(Language::En, key);
        assert!(!de.is_empty(), "missing German text for {key}");
        assert!(!en.is_empty(), "missing English text for {key}");
        assert_eq!(
            placeholder_count(de),
            placeholder_count(en),
            "placeholder count mismatch for {key}: de={de:?} en={en:?}"
        );
    }
}

#[test]
fn every_language_is_complete() {
    for lang in [
        Language::Es,
        Language::Pt,
        Language::Ru,
        Language::Ja,
        Language::It,
        Language::Fr,
    ] {
        let (main, shortcuts): (Lookup, Lookup) = match lang {
            Language::Es => (es::main, es::shortcuts),
            Language::Pt => (pt::main, pt::shortcuts),
            Language::Ru => (ru::main, ru::shortcuts),
            Language::Ja => (ja::main, ja::shortcuts),
            Language::It => (it::main, it::shortcuts),
            _ => (fr::main, fr::shortcuts),
        };
        for (keys, lookup, english) in [
            (
                keys(),
                main,
                tr as fn(Language, &'static str) -> &'static str,
            ),
            (shortcuts::keys(), shortcuts, shortcuts::tr),
        ] {
            for &key in keys {
                let text = lookup(key).unwrap_or_else(|| panic!("{lang:?}: missing {key}"));
                assert!(!text.trim().is_empty(), "{lang:?}: empty {key}");
                assert_eq!(
                    placeholder_count(text),
                    placeholder_count(english(Language::En, key)),
                    "{lang:?}: placeholder count of {key}"
                );
            }
        }
    }
}

#[test]
fn locales_select_their_language() {
    assert_eq!(Language::from_locale("pt_BR.UTF-8"), Some(Language::Pt));
    assert_eq!(Language::from_locale("JA-jp"), Some(Language::Ja));
    assert_eq!(Language::from_locale("fr-CA"), Some(Language::Fr));
    assert_eq!(Language::from_locale("nl-NL"), None);
    assert_eq!(Language::from_locale(""), None);
}

#[test]
fn ages_use_the_plural_forms_of_the_language() {
    assert_eq!(ago(Language::De, 1, 0), "vor 1 Minute");
    assert_eq!(ago(Language::Es, 2, 5), "hace 2 años");
    assert_eq!(ago(Language::It, 3, 1), "3 ore fa");
    assert_eq!(ago(Language::Fr, 2, 4), "il y a 2 mois");
    assert_eq!(ago(Language::Ja, 5, 1), "5時間前");
    let ru = |n| ago(Language::Ru, n, 2);
    assert_eq!(ru(1), "1 день назад");
    assert_eq!(ru(3), "3 дня назад");
    assert_eq!(ru(11), "11 дней назад");
    assert_eq!(ru(21), "21 день назад");
}

#[test]
fn tf_replaces_placeholders_in_order_and_preserves_missing_ones() {
    assert_eq!(
        tf(
            Language::En,
            "notice.auto_play_playlist",
            &["2", "5", "Mix"]
        ),
        "Auto-play 2/5: Mix"
    );
    assert_eq!(
        tf(
            Language::De,
            "settings.cache.storage_heading",
            &["3", "10 MB", "1 GB"]
        ),
        "SPEICHERPLATZ (3 Dateien · 10 MB / 1 GB)"
    );
    assert_eq!(tf(Language::En, "common.videos_count", &[]), "{} videos");
    assert_eq!(tf(Language::En, "common.videos_count", &["4"]), "4 videos");
    assert_eq!(
        tf(Language::En, "common.videos_count", &["4", "ignored"]),
        "4 videos"
    );
    assert_eq!(
        tf(Language::De, "settings.cache.storage_heading", &["3"]),
        "SPEICHERPLATZ (3 Dateien · {} / {})"
    );
    assert_eq!(
        tf(Language::En, "login.title", &["ignored", "extra"]),
        "Sign in with Nostr"
    );
    assert_eq!(
        tf(Language::En, "does.not.exist", &["arg"]),
        "does.not.exist"
    );
}

#[test]
fn unknown_keys_fall_back_to_the_key_itself() {
    for lang in [Language::De, Language::En] {
        let fallback = tr(lang, "does.not.exist");
        assert!(!fallback.is_empty());
        assert_eq!(fallback, "does.not.exist");
    }
}

#[test]
fn delivery_keys_exist_and_are_non_empty_and_distinct() {
    let expected_keys = [
        "delivery.signing",
        "delivery.sending",
        "delivery.confirmed",
        "delivery.partial",
        "delivery.failed",
        "delivery.rejected",
        "delivery.timeout",
        "delivery.retry",
        "delivery.queue_title",
        "delivery.clear_done",
        "delivery.relays_confirmed",
        "delivery.action.follow",
        "delivery.action.reaction",
        "delivery.action.comment",
        "delivery.action.live_chat",
        "delivery.action.report",
        "delivery.action.other",
    ];
    let known = keys();
    for key in expected_keys {
        assert!(known.contains(&key), "missing delivery key: {key}");
        let de = tr(Language::De, key);
        let en = tr(Language::En, key);
        assert!(!de.is_empty(), "empty German text for {key}");
        assert!(!en.is_empty(), "empty English text for {key}");
        assert_ne!(de, key, "German fallback used for {key}");
        assert_ne!(en, key, "English fallback used for {key}");
        assert_ne!(
            de, en,
            "expected distinct German and English text for {key}"
        );
    }
}

#[test]
fn tf_handles_zero_to_three_extra_and_missing_args() {
    // 0 args on a key without placeholders
    assert_eq!(tf(Language::En, "delivery.confirmed", &[]), "Confirmed");
    // 1 arg
    assert_eq!(
        tf(Language::De, "search.heading_tag", &["nostr"]),
        "Tag #nostr"
    );
    // 2 args
    assert_eq!(
        tf(Language::En, "delivery.relays_confirmed", &["2", "3"]),
        "2/3 relays confirmed"
    );
    // 3 args
    assert_eq!(
        tf(
            Language::De,
            "settings.filter.preset_stats",
            &["4", "12", "5"]
        ),
        "4 Relays · 12 blockiert · 5 NSFW"
    );
    // Extra args are ignored
    assert_eq!(
        tf(
            Language::En,
            "delivery.relays_confirmed",
            &["2", "3", "extra1", "extra2"]
        ),
        "2/3 relays confirmed"
    );
    // Missing args leave remaining placeholders intact
    assert_eq!(
        tf(Language::En, "delivery.relays_confirmed", &["2"]),
        "2/{} relays confirmed"
    );
    assert_eq!(
        tf(Language::En, "delivery.relays_confirmed", &[]),
        "{}/{} relays confirmed"
    );
    assert_eq!(
        tf(Language::De, "settings.filter.preset_stats", &["4", "12"]),
        "4 Relays · 12 blockiert · {} NSFW"
    );
}

#[test]
fn ui_navigation_keys_have_no_leftover_emoji_or_box_glyphs() {
    let prefixes = ["author.", "playlist.", "live.", "nav."];
    let forbidden = ['⊞', '▶', '💬', '🔔', '👍'];
    let mut checked = 0usize;

    for &key in keys() {
        if !prefixes.iter().any(|prefix| key.starts_with(prefix)) {
            continue;
        }
        checked += 1;
        for lang in [Language::De, Language::En] {
            let text = tr(lang, key);
            assert!(
                !forbidden.iter().any(|ch| text.contains(*ch)),
                "forbidden glyph in {key} ({lang:?}): {text:?}"
            );
            if let Some(first) = text.chars().next() {
                let cp = first as u32;
                assert!(
                    !(0x2500..=0x25FF).contains(&cp)
                        && !(0x2600..=0x27BF).contains(&cp)
                        && cp < 0x1F000,
                    "unexpected leading glyph {first:?} (U+{cp:04X}) in {key} ({lang:?}): {text:?}"
                );
            }
        }
    }
    assert!(checked > 0, "expected matching keys for checked prefixes");
}
