//! Video quality picker in the transport bar: switches between distinct NIP-71 video variants
//! (preserving playback position) or embedded HLS/container video tracks from mpv.

use crate::accent;
use crate::mpv_player::TrackInfo;
use crate::nostr_feed::VideoVariant;
use crate::*;

/// Distinct playable variants in order (first occurrence per URL wins).
fn distinct_variants(variants: &[VideoVariant]) -> Vec<&VideoVariant> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for v in variants {
        if !v.url.is_empty() && seen.insert(v.url.as_str()) {
            out.push(v);
        }
    }
    out
}

/// Human-readable label for a NIP-71 `VideoVariant`.
fn variant_label(variant: &VideoVariant, idx: usize) -> String {
    if let Some(q) = variant.quality.as_deref().filter(|s| !s.is_empty()) {
        if variant.is_hls {
            return format!("{q} HLS");
        }
        return q.to_owned();
    }
    if let Some(dim) = variant.dimensions.as_deref().filter(|s| !s.is_empty()) {
        return dim.to_owned();
    }
    if variant.is_hls {
        return "HLS".to_owned();
    }
    format!("#{}", idx + 1)
}

/// Human-readable label for an mpv video track (e.g. HLS renditions).
fn video_track_label(track: &TrackInfo, idx: usize) -> String {
    if let Some(h) = track.height {
        return format!("{h}p");
    }
    if let Some(t) = track.title.as_deref() {
        return t.to_owned();
    }
    format!("#{}", idx + 1)
}

impl NosTubeApp {
    fn select_video_variant(&mut self, variant: VideoVariant, cx: &mut Context<Self>) {
        let pos = self.playback.position.max(0.0);
        let url = variant.url.clone();
        let mut candidates = vec![url.clone()];
        candidates.extend(variant.fallback_urls.iter().cloned());
        let load_url = if let Some(video) = &self.selected_video
            && !is_local_video_item(video)
            && self.settings.cache_videos
            && let Some(proxy) = &self.video_proxy
            && !variant.is_hls
            && !url.to_ascii_lowercase().contains(".m3u8")
        {
            proxy
                .proxy_url_for(candidates)
                .unwrap_or_else(|| url.clone())
        } else {
            url.clone()
        };
        self.selected_variant_url = Some(url);
        self.quality_menu_open = false;
        self.playback.buffering = true;
        self.player.select_url_at(load_url, pos);
        self.note_user_activity();
        cx.notify();
    }

    fn select_video_track(&mut self, track_id: i64, cx: &mut Context<Self>) {
        self.quality_menu_open = false;
        self.player.select_video_track(track_id);
        self.note_user_activity();
        cx.notify();
    }

    pub(super) fn render_quality_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let video = self.selected_video.as_ref()?;
        let variants = distinct_variants(&video.variants);
        let tracks = &self.playback.video_tracks;
        let use_variants = variants.len() > 1;
        let use_tracks = !use_variants && tracks.len() > 1;
        if !use_variants && !use_tracks {
            return None;
        }
        let menu_open = self.quality_menu_open;
        let lang = self.settings.language;
        let tip: SharedString = tr(lang, "transport.quality").into();

        let (button_label, items): (String, Vec<AnyElement>) = if use_variants {
            let active_url = self
                .selected_variant_url
                .as_deref()
                .or_else(|| variants.first().map(|v| v.url.as_str()));
            let mut active_label = tr(lang, "transport.quality").to_owned();
            let mut menu_items = Vec::with_capacity(variants.len());
            for (idx, v) in variants.iter().enumerate() {
                let label = variant_label(v, idx);
                let is_sel = active_url == Some(v.url.as_str());
                if is_sel {
                    active_label = label.clone();
                }
                let chosen = (*v).clone();
                menu_items.push(crate::components::popup_menu_item(
                    ("quality-variant", idx),
                    label,
                    is_sel,
                    cx.listener(move |this, _, _, cx| {
                        this.select_video_variant(chosen.clone(), cx);
                    }),
                ));
            }
            (active_label, menu_items)
        } else {
            let mut active_label = tr(lang, "transport.quality").to_owned();
            let mut menu_items = Vec::with_capacity(tracks.len());
            for (idx, t) in tracks.iter().enumerate() {
                let label = video_track_label(t, idx);
                if t.selected {
                    active_label = label.clone();
                }
                let id = t.id;
                menu_items.push(crate::components::popup_menu_item(
                    ("quality-track", idx),
                    label,
                    t.selected,
                    cx.listener(move |this, _, _, cx| {
                        this.select_video_track(id, cx);
                    }),
                ));
            }
            (active_label, menu_items)
        };

        Some(
            div()
                .relative()
                .flex_shrink_0()
                .when(menu_open, |el| {
                    el.child(crate::components::popup_menu(
                        "quality-picker-menu",
                        crate::components::MenuPlacement::AboveRight,
                        140.0,
                        None,
                        items,
                    ))
                })
                .child(
                    div()
                        .id("quality-btn")
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(if menu_open {
                            rgba(accent::tint(0x28))
                        } else {
                            rgb(BG_BUTTON)
                        })
                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                        .border_1()
                        .border_color(if menu_open {
                            rgba(accent::tint(0x66))
                        } else {
                            rgb(BORDER_SUBTLE)
                        })
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if menu_open {
                            rgb(accent::text())
                        } else {
                            rgb(TEXT_SECONDARY)
                        })
                        .whitespace_nowrap()
                        .tooltip(move |_, cx| Self::tooltip_view(tip.clone(), cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.quality_menu_open = !this.quality_menu_open;
                            this.subtitle_menu_open = false;
                            this.audio_menu_open = false;
                            this.note_user_activity();
                            cx.notify();
                        }))
                        .child(button_label),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variant(url: &str, quality: Option<&str>, dim: Option<&str>, is_hls: bool) -> VideoVariant {
        VideoVariant {
            url: url.to_owned(),
            mime_type: None,
            dimensions: dim.map(str::to_owned),
            quality: quality.map(str::to_owned),
            fallback_urls: Vec::new(),
            is_hls,
        }
    }

    #[test]
    fn distinct_variants_deduplicates_by_url() {
        let list = vec![
            variant("https://a/1080.mp4", Some("1080p"), None, false),
            variant("https://a/1080.mp4", Some("1080p"), None, false),
            variant("https://a/720.mp4", Some("720p"), None, false),
        ];
        assert_eq!(distinct_variants(&list).len(), 2);
    }

    #[test]
    fn variant_and_track_labels_prefer_resolution() {
        assert_eq!(
            variant_label(&variant("https://a/1", Some("1080p"), None, false), 0),
            "1080p"
        );
        assert_eq!(
            variant_label(&variant("https://a/2", Some("720p"), None, true), 1),
            "720p HLS"
        );
        assert_eq!(
            variant_label(&variant("https://a/3", None, Some("1280x720"), false), 2),
            "1280x720"
        );
        let track = TrackInfo {
            id: 2,
            lang: None,
            title: Some("High".to_owned()),
            codec: None,
            selected: true,
            width: Some(1920),
            height: Some(1080),
        };
        assert_eq!(video_track_label(&track, 0), "1080p");
    }
}
