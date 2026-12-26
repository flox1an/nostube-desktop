//! Clips that viewers cut from a channel's streams (kind 1313). There are two forms in use:
//! zap.stream names the video file itself, Shosho refers to a video published on its own.
//! Kind 1313 is used for other things as well, so only references to a stream count.

use super::model::safe_live_media_url;
use crate::nostr_feed::{PlaylistRef, VideoItem};
use crate::video_ref::is_addressable_video_kind;
use nostr_sdk::prelude::{Event, Filter, Kind, PublicKey};
use std::collections::HashSet;

const KIND_CLIP: u16 = 1313;
const CLIP_LIMIT: usize = 60;

/// Clips name the streamer they were taken from.
pub fn clip_filter(host: &str) -> Option<Filter> {
    Some(
        Filter::new()
            .kind(Kind::from_u16(KIND_CLIP))
            .pubkey(PublicKey::from_hex(host).ok()?)
            .limit(CLIP_LIMIT),
    )
}

#[derive(Default)]
pub struct Clips {
    /// Playable as they are.
    pub files: Vec<VideoItem>,
    /// Published as videos of their own, which still have to be fetched.
    pub videos: Vec<PlaylistRef>,
}

pub fn read_clips(host: &str, events: &[Event]) -> Clips {
    let mut clips = Clips::default();
    let mut seen = HashSet::new();
    for event in events {
        if event.kind.as_u16() != KIND_CLIP || !seen.insert(event.id) {
            continue;
        }
        let values = |name: &'static str| {
            event.tags.iter().filter_map(move |tag| {
                let [key, value, ..] = tag.as_slice() else {
                    return None;
                };
                let value = value.trim();
                (key == name && !value.is_empty()).then_some(value)
            })
        };
        let of_stream = values("a").any(|address| address.starts_with("30311:"));
        if !of_stream || !values("p").any(|pubkey| pubkey == host) {
            continue;
        }
        let video = values("a")
            .filter_map(PlaylistRef::from_address)
            .find(|item| item.kind.is_some_and(is_addressable_video_kind));
        if let Some(video) = video {
            if !clips.videos.contains(&video) {
                clips.videos.push(video);
            }
        } else if let Some(url) = values("r").find_map(safe_live_media_url) {
            clips.files.push(clip_file(event, url, &values));
        }
    }
    clips
}

fn clip_file<'a, I: Iterator<Item = &'a str>>(
    event: &Event,
    url: String,
    values: &impl Fn(&'static str) -> I,
) -> VideoItem {
    let title = values("title").next().map(str::to_owned);
    VideoItem {
        id: event.id.to_hex(),
        kind: KIND_CLIP,
        identifier: None,
        title: title.unwrap_or_else(|| "Clip".to_owned()),
        description: event.content.trim().to_owned(),
        pubkey: event.pubkey.to_hex(),
        author_name: None,
        author_profile: None,
        thumbnail_url: values("image")
            .chain(values("thumb"))
            .find_map(safe_live_media_url),
        thumbnail_fallbacks: Vec::new(),
        duration_secs: 0,
        published_at: event.created_at.as_secs(),
        video_urls: vec![url],
        variants: Vec::new(),
        text_tracks: Vec::new(),
        tags: values("t").map(str::to_owned).collect(),
        content_warning: event.tags.iter().find_map(|tag| {
            let tag = tag.as_slice();
            (tag.first()? == "content-warning").then(|| tag.get(1).cloned().unwrap_or_default())
        }),
        alias_ids: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Tag};

    fn clip(tags: &[&[&str]]) -> Event {
        EventBuilder::new(Kind::from_u16(KIND_CLIP), "")
            .tags(tags.iter().map(|t| Tag::parse(t.iter().copied()).unwrap()))
            .finalize(&Keys::generate())
            .unwrap()
    }

    #[test]
    fn reads_both_forms_and_leaves_out_everything_else() {
        let host = Keys::generate().public_key().to_hex();
        let stream = format!("30311:{host}:s");
        let video = format!("34235:{host}:v");
        let file = "https://example.com/clip.mp4";
        let events = [
            clip(&[
                &["p", &host],
                &["a", &stream],
                &["r", file],
                &["title", "Goal"],
            ]),
            clip(&[&["p", &host], &["a", &stream, "", "root"], &["a", &video]]),
            clip(&[&["p", &host], &["a", &stream], &["a", &video]]),
            // Not from a stream, without a video, from another channel, or not on the web.
            clip(&[&["p", &host], &["r", file]]),
            clip(&[&["p", &host], &["a", &stream]]),
            clip(&[&["a", &stream], &["r", file]]),
            clip(&[&["p", &host], &["a", &stream], &["r", "file:///etc/passwd"]]),
            clip(&[
                &["p", &host],
                &["a", &stream],
                &["r", "http://127.0.0.1/a.mp4"],
            ]),
        ];
        let clips = read_clips(&host, &events);
        assert_eq!(clips.files.len(), 1);
        assert_eq!(clips.files[0].title, "Goal");
        assert_eq!(clips.files[0].video_urls, [file]);
        assert_eq!(clips.videos, [PlaylistRef::from_address(&video).unwrap()]);
    }
}
