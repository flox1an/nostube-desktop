//! The panels a streamer shows below their streams, as zap.stream stores them: a list
//! (kind 17777) names the panels (kind 37777) in order. Their text is Markdown.

use super::model::safe_live_media_url;
use crate::markdown::{self, Block};
use nostr_sdk::prelude::{Event, Filter, Kind, PublicKey};
use std::collections::HashSet;

const KIND_PANEL_LIST: u16 = 17777;
const KIND_PANEL: u16 = 37777;
const MAX_PANELS: usize = 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    pub author: String,
    pub title: Option<String>,
    pub image: Option<String>,
    /// Where a click on the picture leads.
    pub link: Option<String>,
    pub(crate) blocks: Vec<Block>,
}

/// Address of one panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelRef {
    author: PublicKey,
    id: String,
}

pub fn list_filter(host: &str) -> Option<Filter> {
    Some(
        Filter::new()
            .kind(Kind::from_u16(KIND_PANEL_LIST))
            .author(PublicKey::from_hex(host).ok()?)
            .limit(1),
    )
}

/// The panels of the newest list of this host.
pub fn listed_panels(host: &str, events: &[Event]) -> Vec<PanelRef> {
    let newest = events
        .iter()
        .filter(|event| event.kind.as_u16() == KIND_PANEL_LIST && event.pubkey.to_hex() == host)
        .max_by_key(|event| (event.created_at, std::cmp::Reverse(event.id)));
    let Some(list) = newest else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    list.tags
        .iter()
        .filter_map(|tag| {
            let [name, address, ..] = tag.as_slice() else {
                return None;
            };
            let mut parts = address.splitn(3, ':');
            if name != "a" || parts.next()?.parse() != Ok(KIND_PANEL) || !seen.insert(address) {
                return None;
            }
            Some(PanelRef {
                author: PublicKey::from_hex(parts.next()?).ok()?,
                id: parts.next()?.to_owned(),
            })
        })
        .take(MAX_PANELS)
        .collect()
}

pub fn panel_filters(refs: &[PanelRef]) -> Vec<Filter> {
    refs.iter()
        .map(|panel| {
            Filter::new()
                .kind(Kind::from_u16(KIND_PANEL))
                .author(panel.author)
                .identifier(&panel.id)
                .limit(1)
        })
        .collect()
}

fn tag<'a>(event: &'a Event, name: &str) -> Option<&'a str> {
    event.tags.iter().find_map(|tag| match tag.as_slice() {
        [key, value, ..] if key == name && !value.trim().is_empty() => Some(value.trim()),
        _ => None,
    })
}

/// The panels in the order of the list. Missing and empty ones are left out.
pub fn build_panels(refs: &[PanelRef], events: &[Event]) -> Vec<Panel> {
    refs.iter()
        .filter_map(|panel| {
            let event = events
                .iter()
                .filter(|event| {
                    event.kind.as_u16() == KIND_PANEL
                        && event.pubkey == panel.author
                        && tag(event, "d").unwrap_or_default() == panel.id.trim()
                })
                .max_by_key(|event| (event.created_at, std::cmp::Reverse(event.id)))?;
            let built = Panel {
                author: event.pubkey.to_hex(),
                title: tag(event, "title")
                    .or_else(|| tag(event, "subject"))
                    .map(str::to_owned),
                image: tag(event, "image").and_then(safe_live_media_url),
                link: tag(event, "r").and_then(web_link),
                blocks: markdown::parse(&event.content),
            };
            let empty = built.title.is_none() && built.image.is_none() && built.blocks.is_empty();
            (!empty).then_some(built)
        })
        .collect()
}

/// Only web pages are opened from a panel, never files or other programs.
pub(crate) fn web_link(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.has_host()).then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Tag, Timestamp};

    fn event(keys: &Keys, kind: u16, at: u64, content: &str, tags: &[&[&str]]) -> Event {
        EventBuilder::new(Kind::from_u16(kind), content)
            .tags(tags.iter().map(|t| Tag::parse(t.iter().copied()).unwrap()))
            .custom_created_at(Timestamp::from(at))
            .finalize(keys)
            .unwrap()
    }

    #[test]
    fn newest_list_gives_the_order_and_the_newest_panel_its_content() {
        let host = Keys::generate();
        let hex = host.public_key().to_hex();
        let a = |id: &str| format!("37777:{hex}:{id}");
        let (one, two, gone) = (a("1"), a("2"), a("3"));
        let other = format!("30023:{hex}:x");
        let lists = [
            event(&host, 17777, 10, "", &[&["a", &one]]),
            event(
                &host,
                17777,
                20,
                "",
                &[
                    &["a", &two],
                    &["a", &gone],
                    &["a", &other],
                    &["a", &one],
                    &["a", &two],
                ],
            ),
            event(&Keys::generate(), 17777, 30, "", &[&["a", &gone]]),
        ];
        let refs = listed_panels(&hex, &lists);
        assert_eq!(refs.len(), 3);
        assert_eq!(panel_filters(&refs).len(), 3);
        let cards = [
            event(&host, 37777, 1, "old", &[&["d", "1"], &["title", "Old"]]),
            event(
                &host,
                37777,
                2,
                "**new**",
                &[&["d", "1"], &["title", "New"], &["r", "file:///etc/passwd"]],
            ),
            event(
                &host,
                37777,
                2,
                "",
                &[
                    &["d", "2"],
                    &["image", "https://a.example/p.png"],
                    &["r", "https://shop.example/"],
                ],
            ),
            event(&Keys::generate(), 37777, 9, "fake", &[&["d", "1"]]),
        ];
        let panels = build_panels(&refs, &cards);
        assert_eq!(panels.len(), 2);
        assert_eq!(panels[0].image.as_deref(), Some("https://a.example/p.png"));
        assert_eq!(panels[0].link.as_deref(), Some("https://shop.example/"));
        assert_eq!(panels[1].title.as_deref(), Some("New"));
        assert_eq!(panels[1].link, None);
        assert_eq!(panels[1].blocks.len(), 1);
    }

    #[test]
    fn nothing_without_a_list() {
        assert!(listed_panels("x", &[]).is_empty());
        assert!(list_filter("x").is_none());
        assert_eq!(web_link("javascript:alert(1)"), None);
    }
}
