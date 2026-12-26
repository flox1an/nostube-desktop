//! Changes to the user's own playlists (kind 30005). An event replaces the whole playlist,
//! so everything this app does not know must be carried over.

use super::library::KIND_PLAYLIST;
use super::reactions::KIND_DELETION;
use crate::nip46::{CommunityAction, SignRequest};
use crate::video_ref::VideoRef;
use nostr_sdk::prelude::Event;

pub const MAX_TITLE_CHARS: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaylistChange {
    Add(VideoRef),
    /// Every reference to this video.
    Remove(VideoRef),
    /// One entry, given as it is written in the playlist. For videos nobody has any more.
    RemoveEntry(String),
    Move {
        entry: String,
        up: bool,
    },
    Rename(String),
}

/// How a playlist refers to a video.
pub fn entry_of(video: &VideoRef) -> String {
    video.canonical_key()
}

pub fn refers_to(entry: &str, video: &VideoRef) -> bool {
    entry == video.canonical_key() || video.matches_event_id(entry)
}

pub fn contains(entries: &[String], video: &VideoRef) -> bool {
    entries.iter().any(|entry| refers_to(entry, video))
}

/// A one-line title, or None if nothing is left.
pub fn clean_title(raw: &str) -> Option<String> {
    let title: Vec<&str> = raw.split_whitespace().collect();
    let title: String = title.join(" ").chars().take(MAX_TITLE_CHARS).collect();
    (!title.is_empty()).then_some(title)
}

fn entry(tag: &[String]) -> Option<&str> {
    match tag {
        [name, value, ..] if name == "a" || name == "e" => Some(value.trim()),
        _ => None,
    }
}

fn entry_tag(video: &VideoRef) -> Vec<String> {
    let key = entry_of(video);
    let name = if video.address().is_some() { "a" } else { "e" };
    vec![name.to_owned(), key]
}

/// The new tags, or None if there is nothing to change.
fn changed_tags(tags: &[Vec<String>], change: &PlaylistChange) -> Option<Vec<Vec<String>>> {
    let mut tags = tags.to_vec();
    match change {
        PlaylistChange::Add(video) => {
            let known = tags
                .iter()
                .filter_map(|tag| entry(tag))
                .any(|key| refers_to(key, video));
            if known {
                return None;
            }
            tags.push(entry_tag(video));
        }
        PlaylistChange::Remove(video) => {
            let before = tags.len();
            tags.retain(|tag| !entry(tag).is_some_and(|key| refers_to(key, video)));
            if tags.len() == before {
                return None;
            }
        }
        PlaylistChange::RemoveEntry(gone) => {
            let before = tags.len();
            tags.retain(|tag| entry(tag) != Some(gone));
            if tags.len() == before {
                return None;
            }
        }
        PlaylistChange::Move { entry: moved, up } => {
            // Other tags may stand between the entries and stay where they are.
            let places: Vec<usize> = (0..tags.len())
                .filter(|&i| entry(&tags[i]).is_some())
                .collect();
            let at = places
                .iter()
                .position(|&i| entry(&tags[i]) == Some(moved))?;
            let other = if *up { at.checked_sub(1)? } else { at + 1 };
            tags.swap(places[at], *places.get(other)?);
        }
        PlaylistChange::Rename(title) => {
            let title = clean_title(title)?;
            let title_tag = tags
                .iter_mut()
                .find(|tag| tag.first().is_some_and(|name| name == "title"));
            match title_tag {
                Some(tag) if tag.get(1) == Some(&title) => return None,
                Some(tag) => *tag = vec!["title".to_owned(), title],
                None => tags.push(vec!["title".to_owned(), title]),
            }
        }
    }
    Some(tags)
}

/// The latest version of a playlist among events from several relays.
pub fn newest<'a>(
    events: impl IntoIterator<Item = &'a Event>,
    owner: &str,
    identifier: &str,
) -> Option<&'a Event> {
    events
        .into_iter()
        .filter(|event| {
            event.kind.as_u16() == KIND_PLAYLIST
                && event.pubkey.to_hex() == owner
                && identifier_of(event) == identifier
        })
        .max_by_key(|event| (event.created_at, std::cmp::Reverse(event.id)))
}

pub fn identifier_of(event: &Event) -> String {
    event
        .tags
        .iter()
        .find_map(|tag| match tag.as_slice() {
            [name, value, ..] if name == "d" => Some(value.trim().to_owned()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The identifier in `30005:<owner>:<identifier>`.
pub fn identifier_in(address: &str) -> &str {
    address.splitn(3, ':').nth(2).unwrap_or_default()
}

fn request(
    action: CommunityAction,
    kind: u16,
    owner: &str,
    generation: u64,
    content: String,
    tags: Vec<Vec<String>>,
) -> SignRequest {
    SignRequest {
        action,
        expected_author_pubkey: owner.to_owned(),
        unsigned_kind: kind,
        unsigned_content: content,
        unsigned_tags: tags,
        session_generation: generation,
    }
}

/// The changed playlist, or None if there is nothing to change.
pub fn change_request(
    current: &Event,
    change: &PlaylistChange,
    owner: &str,
    generation: u64,
) -> Option<SignRequest> {
    let tags: Vec<Vec<String>> = current
        .tags
        .iter()
        .map(|tag| tag.as_slice().to_vec())
        .collect();
    // The content may be an encrypted private part.
    Some(request(
        CommunityAction::Playlist,
        KIND_PLAYLIST,
        owner,
        generation,
        current.content.clone(),
        changed_tags(&tags, change)?,
    ))
}

pub fn create_request(
    title: &str,
    identifier: &str,
    first: Option<&VideoRef>,
    owner: &str,
    generation: u64,
) -> Option<SignRequest> {
    let mut tags = vec![
        vec!["d".to_owned(), identifier.to_owned()],
        vec!["title".to_owned(), clean_title(title)?],
    ];
    tags.extend(first.map(entry_tag));
    Some(request(
        CommunityAction::Playlist,
        KIND_PLAYLIST,
        owner,
        generation,
        String::new(),
        tags,
    ))
}

pub fn delete_request(address: &str, owner: &str, generation: u64) -> SignRequest {
    let tags = vec![
        vec!["a".to_owned(), address.to_owned()],
        vec!["k".to_owned(), KIND_PLAYLIST.to_string()],
    ];
    request(
        CommunityAction::Deletion,
        KIND_DELETION,
        owner,
        generation,
        String::new(),
        tags,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};

    fn addressable() -> VideoRef {
        VideoRef::new("ev1", "author", 34235, Some("clip".into()))
    }

    fn plain() -> VideoRef {
        VideoRef::new("ev2", "author", 21, None)
    }

    fn tags(raw: &[&[&str]]) -> Vec<Vec<String>> {
        raw.iter()
            .map(|tag| tag.iter().map(|s| s.to_string()).collect())
            .collect()
    }

    #[test]
    fn adding_keeps_unknown_tags_and_adds_only_once() {
        let old = tags(&[&["d", "x"], &["zzz", "1", "2"], &["e", "ev9", "wss://r"]]);
        let new = changed_tags(&old, &PlaylistChange::Add(addressable())).unwrap();
        assert_eq!(new[..3], old[..]);
        assert_eq!(new[3], ["a", "34235:author:clip"]);
        assert_eq!(
            changed_tags(&new, &PlaylistChange::Add(addressable())),
            None
        );
        // An older entry may name one version of the video by its event id.
        let by_id = tags(&[&["e", "ev1"]]);
        assert_eq!(
            changed_tags(&by_id, &PlaylistChange::Add(addressable())),
            None
        );
        let new = changed_tags(&old, &PlaylistChange::Add(plain())).unwrap();
        assert_eq!(new[3], ["e", "ev2"]);
    }

    #[test]
    fn removing_takes_every_reference() {
        let old = tags(&[
            &["d", "x"],
            &["e", "ev1"],
            &["a", "34235:author:clip"],
            &["e", "ev2"],
        ]);
        let new = changed_tags(&old, &PlaylistChange::Remove(addressable())).unwrap();
        assert_eq!(new, tags(&[&["d", "x"], &["e", "ev2"]]));
        assert_eq!(
            changed_tags(&new, &PlaylistChange::Remove(addressable())),
            None
        );
        let new = changed_tags(&new, &PlaylistChange::RemoveEntry("ev2".into())).unwrap();
        assert_eq!(new, tags(&[&["d", "x"]]));
    }

    #[test]
    fn moving_skips_other_tags_and_stops_at_the_ends() {
        let old = tags(&[&["e", "1"], &["title", "t"], &["e", "2"], &["e", "3"]]);
        let step = |entry: &str, up| {
            changed_tags(
                &old,
                &PlaylistChange::Move {
                    entry: entry.into(),
                    up,
                },
            )
        };
        assert_eq!(
            step("2", true).unwrap(),
            tags(&[&["e", "2"], &["title", "t"], &["e", "1"], &["e", "3"]])
        );
        assert_eq!(step("2", false).unwrap()[2], ["e", "3"]);
        assert_eq!(step("1", true), None);
        assert_eq!(step("3", false), None);
        assert_eq!(step("9", true), None);
    }

    #[test]
    fn titles_are_cleaned() {
        let old = tags(&[&["d", "x"], &["title", "Old"]]);
        let rename = |title: &str| {
            changed_tags(&old, &PlaylistChange::Rename(title.into())).map(|t| t[1][1].clone())
        };
        assert_eq!(rename("  New \n one ").as_deref(), Some("New one"));
        assert_eq!(rename("Old"), None);
        assert_eq!(rename("  "), None);
        assert_eq!(clean_title(&"ü".repeat(300)).unwrap().chars().count(), 100);
    }

    #[test]
    fn requests_build_on_the_newest_version() {
        let keys = Keys::generate();
        let owner = keys.public_key().to_hex();
        let make = |keys: &Keys, at: u64, d: &str, content: &str| {
            EventBuilder::new(Kind::from_u16(30005), content)
                .tag(Tag::parse(["d", d]).unwrap())
                .custom_created_at(Timestamp::from(at))
                .finalize(keys)
                .unwrap()
        };
        let events = [
            make(&keys, 1, "x", "old"),
            make(&keys, 3, "x", "secret"),
            make(&keys, 9, "y", "other list"),
            make(&Keys::generate(), 9, "x", "someone else"),
        ];
        let current = newest(&events, &owner, "x").unwrap();
        let req = change_request(current, &PlaylistChange::Add(plain()), &owner, 4).unwrap();
        assert_eq!(req.unsigned_content, "secret");
        assert_eq!((req.unsigned_kind, req.session_generation), (30005, 4));
        assert!(newest(&events, &owner, "z").is_none());

        let address = format!("30005:{owner}:a:b");
        assert_eq!(identifier_in(&address), "a:b");
        let delete = delete_request(&address, &owner, 1);
        assert_eq!(delete.unsigned_kind, 5);
        assert_eq!(delete.unsigned_tags[0], ["a", address.as_str()]);

        let new = create_request(" My list ", "id", Some(&plain()), &owner, 1).unwrap();
        assert_eq!(
            new.unsigned_tags,
            tags(&[&["d", "id"], &["title", "My list"], &["e", "ev2"]])
        );
        assert!(create_request(" ", "id", None, &owner, 1).is_none());
    }
}
