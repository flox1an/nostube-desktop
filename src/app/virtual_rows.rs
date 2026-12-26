//! Keep the enclosing scroll container, including headers and pagination. GPUI
//! supplies its actual clip during prepaint, after sizing all preceding sections.
use super::card_nav::{Cards, frame_card};
use super::video_rows::grid_card_height;
use crate::*;
use gpui::AvailableSpace::Definite;
use std::ops::Range;

pub(crate) struct RowOffsets(Vec<f32>);

impl RowOffsets {
    pub(crate) fn new(heights: impl Iterator<Item = f32>) -> Self {
        let mut offsets = Vec::with_capacity(heights.size_hint().0 + 1);
        offsets.push(0.);
        for height in heights {
            offsets.push(offsets.last().unwrap() + height);
        }
        Self(offsets)
    }

    fn visible(&self, top: f32, bottom: f32) -> Range<usize> {
        let count = self.0.len() - 1;
        if bottom <= top {
            return 0..0;
        }
        let first = self.0[1..].partition_point(|end| *end <= top);
        let end = self.0[..count].partition_point(|start| *start < bottom);
        first..end
    }
}

pub(crate) fn virtual_rows(
    offsets: RowOffsets,
    cx: &Context<NosTubeApp>,
    render: impl Fn(&NosTubeApp, usize, &mut Context<NosTubeApp>) -> AnyElement + 'static,
) -> AnyElement {
    let height = *offsets.0.last().unwrap();
    let app = cx.entity();
    canvas(
        move |bounds, window, cx| {
            let clip = window.content_mask().bounds;
            let range = offsets.visible(
                (clip.top() - bounds.top()).as_f32(),
                (clip.bottom() - bounds.top()).as_f32(),
            );
            let mut rows = Vec::with_capacity(range.len());
            if !range.is_empty() {
                app.update(cx, |this, cx| {
                    for i in range {
                        rows.push((i, render(this, i, cx)));
                    }
                });
            }
            for (i, row) in &mut rows {
                let top = offsets.0[*i];
                let height = offsets.0[*i + 1] - top;
                row.prepaint_as_root(
                    bounds.origin + point(px(0.), px(top)),
                    size(Definite(bounds.size.width), Definite(px(height))),
                    window,
                    cx,
                );
            }
            rows
        },
        |_, rows, window, cx| {
            for (_, mut row) in rows {
                row.paint(window, cx);
            }
        },
    )
    .w_full()
    .h(px(height))
    .flex_shrink_0()
    .into_any_element()
}

impl NosTubeApp {
    pub(super) fn virtual_playlist(
        &self,
        title: &str,
        videos: &Arc<[VideoItem]>,
        cx: &Context<Self>,
    ) -> AnyElement {
        // Allow two lines of title and the author beside landscape thumbnails.
        let offsets = RowOffsets::new(
            videos
                .iter()
                .map(|v| if is_short_video(v) { 88. } else { 80. }),
        );
        let videos = videos.clone();
        let queue = ActiveQueue::Playlist {
            title: title.to_string(),
            videos: videos.clone(),
        };
        virtual_rows(offsets, cx, move |this, row, cx| {
            let video = &videos[row];
            let current = this
                .selected_video
                .as_ref()
                .is_some_and(|v| v.id == video.id);
            this.render_compact_video_row(
                "pl-track",
                row,
                video,
                current,
                queue.clone(),
                Some(format!("{}.", row + 1)),
                cx,
            )
        })
    }

    pub(crate) fn virtual_grid(
        &self,
        indices: Vec<usize>,
        prefix: &'static str,
        queue: ActiveQueue,
        width: f32,
        columns: usize,
        gap: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let videos = self.grid_source(&queue);
        let n = indices.len().div_ceil(columns);
        let offsets = RowOffsets::new(indices.chunks(columns).enumerate().map(|(i, chunk)| {
            let portrait = !matches!(self.main_view_mode, MainViewMode::Subscriptions)
                && chunk.iter().any(|&idx| is_short_video(&videos[idx]));
            grid_card_height(width, portrait) + if i + 1 < n { gap } else { 0. }
        }));
        let cards = Cards::of_queue(indices.iter().map(|&i| &videos[i]), queue.clone());
        let (selected, measure) = self.register_cards(prefix, columns, cards);
        let row_tops = offsets.0.clone();
        let rows = virtual_rows(offsets, cx, move |this, row, cx| {
            let videos = this.grid_source(&queue);
            let start = row * columns;
            div()
                .flex()
                .items_start()
                .w_full()
                .gap(px(gap))
                .children(
                    indices[start..(start + columns).min(indices.len())]
                        .iter()
                        .enumerate()
                        .map(|(column, &i)| {
                            let video = &videos[i];
                            let current = this
                                .selected_video
                                .as_ref()
                                .is_some_and(|v| v.id == video.id);
                            let card = this.render_grid_card(
                                prefix,
                                i,
                                video,
                                current,
                                queue.clone(),
                                width,
                                cx,
                            );
                            frame_card(card, selected == Some(start + column))
                        }),
                )
                .into_any_element()
        });
        div()
            .w_full()
            .flex_shrink_0()
            .child(rows)
            .on_children_prepainted(move |bounds, _, _| {
                let top = bounds[0].top();
                let row = |span: &[f32]| top + px(span[0])..top + px(span[1]);
                measure(row_tops.windows(2).map(row).collect());
            })
            .into_any_element()
    }

    /// The videos behind a queue, muted ones included.
    pub(super) fn grid_source<'a>(&'a self, queue: &'a ActiveQueue) -> &'a [VideoItem] {
        match queue {
            ActiveQueue::GlobalFeed => &self.videos,
            ActiveQueue::ShortsFeed => &self.shorts_videos,
            ActiveQueue::AuthorVideos => self.author_catalog.as_ref().map_or(&[], |c| &c.videos),
            ActiveQueue::AuthorShorts => self.author_catalog.as_ref().map_or(&[], |c| &c.shorts),
            ActiveQueue::Related { videos } => videos,
            ActiveQueue::Playlist { videos, .. } | ActiveQueue::Fixed { videos } => videos,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clips_mixed_heights_at_row_boundaries() {
        let rows = RowOffsets::new([80., 112., 80.].into_iter());
        assert_eq!(rows.visible(-40., 0.), 0..0);
        assert_eq!(rows.visible(-40., 1.), 0..1);
        assert_eq!(rows.visible(80., 192.), 1..2);
        assert_eq!(rows.visible(79., 193.), 0..3);
        assert_eq!(rows.visible(272., 400.), 3..3);
        assert!(rows.visible(90., 90.).is_empty());
        assert!(
            RowOffsets::new(std::iter::empty())
                .visible(0., 20.)
                .is_empty()
        );
    }
}
