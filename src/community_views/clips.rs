//! Clips from a channel's streams, on its page and below the details of its stream.

use super::*;
use crate::community_ui::fetch_filters_once;
use crate::live::clips::{clip_filter, read_clips};
use crate::moderation::video::assess_video;

/// Next to a stream, only the newest ones.
const CLIPS_BELOW_STREAM: usize = 5;

impl NosTubeApp {
    pub(crate) fn load_clips(
        &mut self,
        host: &str,
        mut relays: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(filter) = clip_filter(host) else {
            return;
        };
        let plan = self.session_state.relay_plan(&self.settings.relays);
        relays.extend(plan.read_relays);
        let host = host.to_owned();
        let asked = host.clone();
        let task = self.runtime.spawn(async move {
            let events = fetch_filters_once(&relays, vec![filter], 5).await.ok()?;
            let clips = read_clips(&asked, &events);
            let mut videos = clips.files;
            if !clips.videos.is_empty() {
                let found = crate::nostr_feed::fetch_playlist_videos(&clips.videos, &relays).await;
                videos.extend(found.unwrap_or_default());
            }
            videos.sort_by_key(|video| std::cmp::Reverse(video.published_at));
            Some(videos)
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(videos)) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.community.clips.insert(host, videos);
                cx.notify();
            });
        })
        .detach();
    }

    /// Anyone can publish clips of a channel, so blocked and muted people are left out.
    pub(crate) fn clips_of(&self, host: &str) -> Vec<VideoItem> {
        let community = &self.community;
        let clips = community.clips.get(host).into_iter().flatten();
        clips
            .filter(|clip| {
                !assess_video(&community.moderation_policy, &community.mutes, clip).hidden
            })
            .cloned()
            .collect()
    }

    pub(super) fn render_stream_clips(
        &self,
        stream: &LiveStream,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let clips = self.clips_of(&stream.host_pubkey);
        if clips.is_empty() {
            return None;
        }
        let queue = ActiveQueue::Fixed {
            videos: clips.clone().into(),
        };
        let rows: Vec<AnyElement> = clips
            .iter()
            .take(CLIPS_BELOW_STREAM)
            .enumerate()
            .map(|(idx, clip)| {
                self.render_compact_video_row(
                    "live-clip",
                    idx,
                    clip,
                    false,
                    queue.clone(),
                    None,
                    cx,
                )
            })
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(tr(self.settings.language, "live.clips")),
                )
                .children(rows)
                .into_any_element(),
        )
    }
}
