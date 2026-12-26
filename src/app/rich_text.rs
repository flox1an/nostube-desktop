use crate::accent;
use std::ops::Range;

use gpui::{ElementId, HighlightStyle, InteractiveText, StyledText};
use nostr_sdk::prelude::{FromBech32, Nip19};

use crate::*;

const MAX_URL_DISPLAY_CHARS: usize = 42;
const VIDEO_KINDS: [u16; 4] = [21, 22, 34235, 34236];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RichLinkAction {
    Timestamp(u64),
    Profile {
        pubkey_hex: String,
        relays: Vec<String>,
    },
    Nip19Video(String),
    Url(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RichLinkSpan {
    pub(crate) range: Range<usize>,
    pub(crate) action: RichLinkAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BuiltRichText {
    pub(crate) text: String,
    pub(crate) spans: Vec<RichLinkSpan>,
}

impl BuiltRichText {
    /// Puts `lead` and the author's name in front, so that a chat message starts on the
    /// author's line: "lead" + "name: text". The name links to the profile and is the
    /// first span.
    pub(crate) fn with_author(mut self, lead: &str, name: &str, pubkey: &str) -> Self {
        let start = lead.len();
        let end = start + name.len();
        self.text = format!("{lead}{name}: {}", self.text);
        for span in &mut self.spans {
            span.range = span.range.start + end + 2..span.range.end + end + 2;
        }
        self.spans.insert(
            0,
            RichLinkSpan {
                range: start..end,
                action: RichLinkAction::Profile {
                    pubkey_hex: pubkey.to_owned(),
                    relays: Vec::new(),
                },
            },
        );
        self
    }
}

/// Parses plain text containing inline timestamps (optional), `nostr:` NIP-19 URIs
/// (`npub1`, `nprofile1`, `nevent1`, `naddr1`, `note1`), and `http(s)://` URLs.
///
/// Profiles are resolved via `resolve_profile(pubkey_hex)` and rendered as `@Name`.
/// Video/event references are resolved via `resolve_video_title(raw_bech32)` and
/// rendered as `▶ <title>` when known locally.
pub(crate) fn build_rich_text<FP, FV>(
    input: &str,
    include_timestamps: bool,
    nostr_video_label: &str,
    mut resolve_profile: FP,
    mut resolve_video_title: FV,
) -> BuiltRichText
where
    FP: FnMut(&str) -> String,
    FV: FnMut(&str) -> Option<String>,
{
    let mut out = String::with_capacity(input.len());
    let mut spans = Vec::new();
    let mut cursor = 0;

    while cursor < input.len() {
        let Some((tok_start, tok_end, raw_token)) = next_rich_token(input, cursor) else {
            push_plain_segment(&input[cursor..], include_timestamps, &mut out, &mut spans);
            break;
        };

        if tok_start > cursor {
            push_plain_segment(
                &input[cursor..tok_start],
                include_timestamps,
                &mut out,
                &mut spans,
            );
        }

        if raw_token.len() > 6 && raw_token[..6].eq_ignore_ascii_case("nostr:") {
            let bech32 = &raw_token[6..];
            match Nip19::from_bech32(bech32) {
                Ok(Nip19::Pubkey(pk)) => {
                    let pubkey_hex = pk.to_hex();
                    let label = format_mention_label(&resolve_profile(&pubkey_hex));
                    push_link_span(
                        &mut out,
                        &mut spans,
                        &label,
                        RichLinkAction::Profile {
                            pubkey_hex,
                            relays: Vec::new(),
                        },
                    );
                }
                Ok(Nip19::Profile(profile)) => {
                    let pubkey_hex = profile.public_key.to_hex();
                    let relays = profile
                        .relays
                        .into_iter()
                        .map(|r| r.to_string())
                        .collect::<Vec<_>>();
                    let label = format_mention_label(&resolve_profile(&pubkey_hex));
                    push_link_span(
                        &mut out,
                        &mut spans,
                        &label,
                        RichLinkAction::Profile { pubkey_hex, relays },
                    );
                }
                Ok(Nip19::Event(ev)) => {
                    let label = format_event_label(
                        bech32,
                        ev.kind.map(|k| k.as_u16()),
                        None,
                        nostr_video_label,
                        resolve_video_title(bech32),
                    );
                    push_link_span(
                        &mut out,
                        &mut spans,
                        &label,
                        RichLinkAction::Nip19Video(bech32.to_string()),
                    );
                }
                Ok(Nip19::Coordinate(coord)) => {
                    let label = format_event_label(
                        bech32,
                        Some(coord.coordinate.kind.as_u16()),
                        Some(coord.coordinate.identifier.as_str()),
                        nostr_video_label,
                        resolve_video_title(bech32),
                    );
                    push_link_span(
                        &mut out,
                        &mut spans,
                        &label,
                        RichLinkAction::Nip19Video(bech32.to_string()),
                    );
                }
                Ok(Nip19::EventId(_)) => {
                    let label = format_event_label(
                        bech32,
                        None,
                        None,
                        nostr_video_label,
                        resolve_video_title(bech32),
                    );
                    push_link_span(
                        &mut out,
                        &mut spans,
                        &label,
                        RichLinkAction::Nip19Video(bech32.to_string()),
                    );
                }
                _ => out.push_str(raw_token),
            }
            cursor = tok_end;
        } else {
            let (url, trailing) = split_trailing_url_punctuation(raw_token);
            if !url.is_empty() {
                let display = format_url_label(url);
                push_link_span(
                    &mut out,
                    &mut spans,
                    &display,
                    RichLinkAction::Url(url.to_string()),
                );
            }
            out.push_str(trailing);
            cursor = tok_end;
        }
    }

    BuiltRichText { text: out, spans }
}

fn push_plain_segment(
    segment: &str,
    include_timestamps: bool,
    out: &mut String,
    spans: &mut Vec<RichLinkSpan>,
) {
    let base = out.len();
    out.push_str(segment);
    if include_timestamps {
        for (range, secs) in find_inline_timestamps(segment) {
            spans.push(RichLinkSpan {
                range: (base + range.start)..(base + range.end),
                action: RichLinkAction::Timestamp(secs),
            });
        }
    }
}

fn push_link_span(
    out: &mut String,
    spans: &mut Vec<RichLinkSpan>,
    label: &str,
    action: RichLinkAction,
) {
    let start = out.len();
    out.push_str(label);
    let end = out.len();
    if end > start {
        spans.push(RichLinkSpan {
            range: start..end,
            action,
        });
    }
}

fn format_mention_label(name: &str) -> String {
    let clean = single_line(name);
    let trimmed = clean.trim_start_matches('@');
    if trimmed.is_empty() {
        "@?".to_string()
    } else {
        format!("@{trimmed}")
    }
}

fn format_event_label(
    bech32: &str,
    kind: Option<u16>,
    identifier: Option<&str>,
    nostr_video_label: &str,
    local_title: Option<String>,
) -> String {
    if let Some(title) = local_title
        .map(|t| single_line(&t))
        .filter(|t| !t.is_empty())
    {
        return format!("▶ {}", truncate_chars(&title, 48));
    }
    if kind.is_some_and(|k| VIDEO_KINDS.contains(&k)) {
        return format!("▶ {nostr_video_label}");
    }
    if let Some(ident) = identifier.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("↗ {}", truncate_chars(ident, 24));
    }
    format!("↗ {}…", truncate_chars(bech32, 12))
}

fn format_url_label(url: &str) -> String {
    let stripped = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("HTTPS://"))
        .or_else(|| url.strip_prefix("HTTP://"))
        .unwrap_or(url);
    let char_count = stripped.chars().count();
    if char_count > MAX_URL_DISPLAY_CHARS {
        format!("{}…", truncate_chars(stripped, MAX_URL_DISPLAY_CHARS))
    } else {
        stripped.to_string()
    }
}

/// Strips trailing sentence punctuation from a matched URL while keeping
/// balanced closing parentheses (e.g. Wikipedia links).
fn split_trailing_url_punctuation(raw: &str) -> (&str, &str) {
    let mut end = raw.len();
    let mut open_parens = raw.bytes().filter(|&b| b == b'(').count();
    let mut close_parens = raw.bytes().filter(|&b| b == b')').count();
    while end > 0 {
        let ch = raw[..end].chars().next_back().unwrap();
        let strip = match ch {
            '.' | ',' | ';' | '!' | '?' => true,
            ')' if close_parens > open_parens => {
                close_parens -= 1;
                true
            }
            _ => false,
        };
        if strip {
            end -= ch.len_utf8();
        } else {
            break;
        }
    }
    let _ = &mut open_parens;
    raw.split_at(end)
}

/// Scans `input` from byte offset `from` for the next `nostr:<nip19>` or `http(s)://` token.
fn next_rich_token(input: &str, from: usize) -> Option<(usize, usize, &str)> {
    let bytes = input.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        let b = bytes[i];
        if (b == b'n' || b == b'N') && starts_with_ignore_ascii_case(&bytes[i..], b"nostr:") {
            let prefix_end = i + 6;
            let rest = &bytes[prefix_end..];
            let valid_nip19 = ["npub1", "nprofile1", "note1", "nevent1", "naddr1"]
                .iter()
                .any(|p| starts_with_ignore_ascii_case(rest, p.as_bytes()));
            if valid_nip19 {
                let mut end = prefix_end;
                while end < bytes.len() && bytes[end].is_ascii_alphanumeric() {
                    end += 1;
                }
                if end - prefix_end >= 20 {
                    return Some((i, end, &input[i..end]));
                }
            }
        } else if (b == b'h' || b == b'H')
            && (starts_with_ignore_ascii_case(&bytes[i..], b"https://")
                || starts_with_ignore_ascii_case(&bytes[i..], b"http://"))
        {
            // Avoid matching inside another word/URL token.
            let prev_ok = i == 0
                || input[..i]
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_ascii_alphanumeric());
            if prev_ok {
                let mut end = i;
                while end < input.len() {
                    let ch = input[end..].chars().next().unwrap();
                    if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'') {
                        break;
                    }
                    end += ch.len_utf8();
                }
                if end > i + 8 {
                    return Some((i, end, &input[i..end]));
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        i += ch.len_utf8();
    }
    None
}

fn starts_with_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(needle)
}

fn find_local_video_title(bech32: &str, lists: &[&[VideoItem]]) -> Option<String> {
    let parsed = Nip19::from_bech32(bech32).ok()?;
    for list in lists {
        for video in *list {
            let matches = match &parsed {
                Nip19::Event(ev) => {
                    let id = ev.event_id.to_hex();
                    video.id == id || video.alias_ids.iter().any(|a| a == &id)
                }
                Nip19::EventId(ev_id) => {
                    let id = ev_id.to_hex();
                    video.id == id || video.alias_ids.iter().any(|a| a == &id)
                }
                Nip19::Coordinate(coord) => {
                    video.kind == coord.coordinate.kind.as_u16()
                        && video.pubkey == coord.coordinate.public_key.to_hex()
                        && video.identifier.as_deref() == Some(coord.coordinate.identifier.as_str())
                }
                _ => false,
            };
            if matches {
                return Some(video.title.clone());
            }
        }
    }
    None
}

/// How links look. Those that start before `from` are left out.
fn link_highlights(built: &BuiltRichText, from: usize) -> Vec<(Range<usize>, HighlightStyle)> {
    let ts_style = HighlightStyle {
        color: Some(rgb(accent::text()).into()),
        font_weight: Some(FontWeight::MEDIUM),
        background_color: Some(rgba(accent::tint(0x22)).into()),
        ..Default::default()
    };
    let mention_style = HighlightStyle {
        color: Some(rgb(accent::text()).into()),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    let link_style = HighlightStyle {
        color: Some(rgb(accent::text()).into()),
        font_weight: Some(FontWeight::MEDIUM),
        underline: Some(gpui::UnderlineStyle {
            thickness: px(1.0),
            color: Some(rgb(accent::text()).into()),
            wavy: false,
        }),
        ..Default::default()
    };
    built
        .spans
        .iter()
        .filter(|s| s.range.start >= from)
        .map(|s| {
            let style = match s.action {
                RichLinkAction::Timestamp(_) => ts_style,
                RichLinkAction::Profile { .. } => mention_style,
                RichLinkAction::Nip19Video(_) | RichLinkAction::Url(_) => link_style,
            };
            (s.range.clone(), style)
        })
        .collect()
}

impl NosTubeApp {
    fn find_local_video_by_nip19(&self, bech32: &str) -> Option<VideoItem> {
        let parsed = Nip19::from_bech32(bech32).ok()?;
        let lists: [&[VideoItem]; 3] = [
            &self.videos,
            &self.related_videos,
            &self.community.subscriptions.items,
        ];
        for list in lists {
            for video in list {
                let matches = match &parsed {
                    Nip19::Event(ev) => {
                        let id = ev.event_id.to_hex();
                        video.id == id || video.alias_ids.iter().any(|a| a == &id)
                    }
                    Nip19::EventId(ev_id) => {
                        let id = ev_id.to_hex();
                        video.id == id || video.alias_ids.iter().any(|a| a == &id)
                    }
                    Nip19::Coordinate(coord) => {
                        video.kind == coord.coordinate.kind.as_u16()
                            && video.pubkey == coord.coordinate.public_key.to_hex()
                            && video.identifier.as_deref()
                                == Some(coord.coordinate.identifier.as_str())
                    }
                    _ => false,
                };
                if matches {
                    return Some(video.clone());
                }
            }
        }
        None
    }

    pub(crate) fn open_nip19_video_link(
        &mut self,
        token: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(local) = self.find_local_video_by_nip19(&token) {
            self.open_video(local, ActiveQueue::GlobalFeed, window, cx);
            return;
        }
        let lang = self.settings.language;
        self.set_notice(tr(lang, "notice.loading_clipboard"), cx);
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = nostr_feed::fetch_video_by_nip19(&token).await;
            let _ = tx.send(res);
        });

        let window_handle = window.window_handle();
        self._nip19_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            match result {
                Ok(video) => {
                    let _ = cx.update_window(window_handle, |_, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.add_linked_video(&video);
                            this.open_video(video, ActiveQueue::GlobalFeed, window, cx);
                        });
                    });
                }
                Err(err) => {
                    let _ = this.update(cx, |this, cx| {
                        let lang = this.settings.language;
                        let detail = truncate_chars(&err.to_string(), 44);
                        this.set_notice(tf(lang, "notice.nip19_error", &[&detail]), cx);
                    });
                }
            }
        }));
    }

    pub(crate) fn render_rich_text(
        &self,
        id: impl Into<ElementId>,
        input: &str,
        include_timestamps: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.rich_text_element(id, self.build_rich_text(input, include_timestamps), &[], cx)
    }

    pub(crate) fn build_rich_text(&self, input: &str, include_timestamps: bool) -> BuiltRichText {
        let lang = self.settings.language;
        let nostr_video_label = tr(lang, "richtext.nostr_video");
        let lists: [&[VideoItem]; 3] = [
            &self.videos,
            &self.related_videos,
            &self.community.subscriptions.items,
        ];
        build_rich_text(
            input,
            include_timestamps,
            nostr_video_label,
            |pk| self.profile_labels(pk, None).0,
            |bech32| find_local_video_title(bech32, &lists),
        )
    }

    /// Text with clickable links. `lead_styles` replace the default style of whatever they
    /// cover; they must be sorted and come before all other links.
    pub(crate) fn rich_text_element(
        &self,
        id: impl Into<ElementId>,
        built: BuiltRichText,
        lead_styles: &[(Range<usize>, HighlightStyle)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let styled_to = lead_styles.last().map_or(0, |(range, _)| range.end);
        let highlights = lead_styles
            .iter()
            .cloned()
            .chain(link_highlights(&built, styled_to))
            .collect();
        self.clickable_text(id, built, highlights, cx)
    }

    /// Text with clickable links, on top of `styles` for any part of it.
    pub(crate) fn linked_text(
        &self,
        id: impl Into<ElementId>,
        built: BuiltRichText,
        styles: Vec<(Range<usize>, HighlightStyle)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let highlights = gpui::combine_highlights(styles, link_highlights(&built, 0)).collect();
        self.clickable_text(id, built, highlights, cx)
    }

    fn clickable_text(
        &self,
        id: impl Into<ElementId>,
        built: BuiltRichText,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ranges: Vec<Range<usize>> = built.spans.iter().map(|s| s.range.clone()).collect();
        let actions: Vec<RichLinkAction> = built.spans.into_iter().map(|s| s.action).collect();
        let app = cx.entity().downgrade();

        InteractiveText::new(id, StyledText::new(built.text).with_highlights(highlights))
            .on_click(ranges, move |idx, window, cx| {
                let Some(action) = actions.get(idx).cloned() else {
                    return;
                };
                match action {
                    RichLinkAction::Timestamp(secs) => {
                        let target = secs as f64;
                        app.update(cx, |this, cx| {
                            this.player.seek_absolute(target);
                            this.playback.position = target;
                            this.note_user_activity();
                            cx.notify();
                        })
                        .ok();
                    }
                    RichLinkAction::Profile { pubkey_hex, relays } => {
                        app.update(cx, |this, cx| {
                            this.open_author(pubkey_hex, relays, cx);
                        })
                        .ok();
                    }
                    RichLinkAction::Nip19Video(token) => {
                        app.update(cx, |this, cx| {
                            this.open_nip19_video_link(token, window, cx);
                        })
                        .ok();
                    }
                    RichLinkAction::Url(url) => {
                        cx.open_url(&url);
                    }
                }
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{
        Coordinate, EventId, Kind, Nip19Coordinate, Nip19Event, Nip19Profile, PublicKey, RelayUrl,
        ToBech32,
    };

    fn test_pubkey(seed: u8) -> PublicKey {
        let mut bytes = [0u8; 32];
        bytes[31] = seed.max(1);
        PublicKey::from_slice(&bytes).expect("valid pubkey")
    }

    #[test]
    fn author_prefix_shifts_links_and_links_to_the_profile() {
        let built = build_rich_text(
            "see https://example.com/a",
            false,
            "",
            |_| "".into(),
            |_| None,
        );
        let built = built.with_author("  ", "Zoë", "abc");
        assert_eq!(built.text, "  Zoë: see example.com/a");
        assert_eq!(&built.text[built.spans[0].range.clone()], "Zoë");
        assert!(matches!(
            &built.spans[0].action,
            RichLinkAction::Profile { pubkey_hex, .. } if pubkey_hex == "abc"
        ));
        assert_eq!(&built.text[built.spans[1].range.clone()], "example.com/a");
    }

    #[test]
    fn resolves_npub_and_nprofile_mentions_with_display_name_and_relays() {
        let pk = test_pubkey(7);
        let pk_hex = pk.to_hex();
        let npub = pk.to_bech32().unwrap();
        let relay = RelayUrl::parse("wss://relay.example.com").unwrap();
        let nprofile = Nip19Profile::new(pk, vec![relay]).to_bech32().unwrap();

        let input = format!("Hallo nostr:{npub} und nostr:{nprofile}!");
        let built = build_rich_text(
            &input,
            true,
            "Nostr-Video",
            |k| {
                if k == pk_hex {
                    "Alice Grüß".to_string()
                } else {
                    "Unknown".to_string()
                }
            },
            |_| None,
        );

        assert_eq!(built.text, "Hallo @Alice Grüß und @Alice Grüß!");
        assert_eq!(built.spans.len(), 2);
        assert_eq!(&built.text[built.spans[0].range.clone()], "@Alice Grüß");
        assert_eq!(
            built.spans[0].action,
            RichLinkAction::Profile {
                pubkey_hex: pk_hex.clone(),
                relays: vec![],
            }
        );
        assert_eq!(&built.text[built.spans[1].range.clone()], "@Alice Grüß");
        assert_eq!(
            built.spans[1].action,
            RichLinkAction::Profile {
                pubkey_hex: pk_hex,
                relays: vec!["wss://relay.example.com".to_string()],
            }
        );
    }

    #[test]
    fn formats_mention_without_double_at_prefix() {
        let pk = test_pubkey(3);
        let npub = pk.to_bech32().unwrap();
        let built = build_rich_text(
            &format!("Hi nostr:{npub}"),
            false,
            "Nostr-Video",
            |_| "@bob".to_string(),
            |_| None,
        );
        assert_eq!(built.text, "Hi @bob");
    }

    #[test]
    fn resolves_nevent_and_naddr_using_local_title_or_video_label() {
        let pk = test_pubkey(5);
        let ev_id = EventId::from_byte_array([9u8; 32]);
        let nevent = Nip19Event::new(ev_id)
            .kind(Kind::from_u16(34235))
            .to_bech32()
            .unwrap();
        let coord = Coordinate::new(Kind::from_u16(34235), pk).identifier("my-video");
        let naddr = Nip19Coordinate::new(coord, vec![]).to_bech32().unwrap();

        let input = format!("Sieh dir nostr:{nevent} und nostr:{naddr} an");
        let built = build_rich_text(
            &input,
            false,
            "Nostr-Video",
            |_| "?".to_string(),
            |tok| (tok == nevent).then(|| "Mein Demo-Video".to_string()),
        );

        assert_eq!(
            built.text,
            "Sieh dir ▶ Mein Demo-Video und ▶ Nostr-Video an"
        );
        assert_eq!(built.spans.len(), 2);
        assert_eq!(
            &built.text[built.spans[0].range.clone()],
            "▶ Mein Demo-Video"
        );
        assert_eq!(built.spans[0].action, RichLinkAction::Nip19Video(nevent));
        assert_eq!(&built.text[built.spans[1].range.clone()], "▶ Nostr-Video");
        assert_eq!(built.spans[1].action, RichLinkAction::Nip19Video(naddr));
    }

    #[test]
    fn parses_external_urls_strips_punctuation_and_skips_port_as_timestamp() {
        let input = "Docs: https://example.com/some/very/long/path/that/exceeds/limit. und http://localhost:8080/test, dann 01:30!";
        let built = build_rich_text(input, true, "Nostr-Video", |_| "?".to_string(), |_| None);

        assert_eq!(built.spans.len(), 3);
        assert_eq!(
            built.spans[0].action,
            RichLinkAction::Url(
                "https://example.com/some/very/long/path/that/exceeds/limit".into()
            )
        );
        let url_label = &built.text[built.spans[0].range.clone()];
        assert!(url_label.ends_with('…'));
        assert!(!url_label.starts_with("https://"));

        assert_eq!(
            built.spans[1].action,
            RichLinkAction::Url("http://localhost:8080/test".into())
        );
        assert_eq!(
            &built.text[built.spans[1].range.clone()],
            "localhost:8080/test"
        );

        assert_eq!(built.spans[2].action, RichLinkAction::Timestamp(90));
        assert_eq!(&built.text[built.spans[2].range.clone()], "01:30");
    }

    #[test]
    fn preserves_balanced_parentheses_in_urls() {
        let input = "Siehe (https://en.wikipedia.org/wiki/Nostr_(protocol)).";
        let built = build_rich_text(input, false, "Nostr-Video", |_| "?".to_string(), |_| None);

        assert_eq!(built.spans.len(), 1);
        assert_eq!(
            built.spans[0].action,
            RichLinkAction::Url("https://en.wikipedia.org/wiki/Nostr_(protocol)".into())
        );
        assert!(built.text.ends_with(")."));
    }

    #[test]
    fn handles_utf8_umlauts_emoji_and_comments_without_timestamps() {
        let pk = test_pubkey(11);
        let npub = pk.to_bech32().unwrap();
        let input = format!("🔥 Großartig 02:15 von nostr:{npub} 🎉");
        let built = build_rich_text(
            &input,
            false,
            "Nostr-Video",
            |_| "Ümlaut-Künstler".to_string(),
            |_| None,
        );

        assert_eq!(built.text, "🔥 Großartig 02:15 von @Ümlaut-Künstler 🎉");
        assert_eq!(built.spans.len(), 1);
        assert_eq!(
            &built.text[built.spans[0].range.clone()],
            "@Ümlaut-Künstler"
        );
    }

    #[test]
    fn leaves_invalid_nostr_uri_untouched() {
        let input = "Kaputt nostr:npub1invalidshorttoken1234567890abc Ende";
        let built = build_rich_text(input, false, "Nostr-Video", |_| "?".to_string(), |_| None);
        assert_eq!(built.text, input);
        assert!(built.spans.is_empty());
    }
}
