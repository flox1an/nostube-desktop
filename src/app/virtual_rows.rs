//! Keep the enclosing scroll container, including headers and pagination. GPUI
//! supplies its actual clip during prepaint, after sizing all preceding sections.
use super::video_rows::grid_card_height;
use crate::*;
use gpui::AvailableSpace::Definite;
use std::ops::Range;

struct RowOffsets(Vec<f32>);

impl RowOffsets {
    fn new(heights: impl Iterator<Item = f32>) -> Self {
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

fn virtual_rows(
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
    pub(super) fn virtual_sidebar(
        &self,
        indices: Vec<usize>,
        queue: ActiveQueue,
        cx: &Context<Self>,
    ) -> AnyElement {
        let playlist = matches!(queue, ActiveQueue::Playlist { .. });
        let videos = if playlist {
            &*self.playlist_videos
        } else {
            &self.videos
        };
        let offsets = RowOffsets::new(indices.iter().map(|&i| {
            let portrait = is_portrait_video(&videos[i]);
            // Allow two lines of title and the author beside landscape thumbnails.
            match (playlist, portrait) {
                (true, true) => 88.,
                (false, true) => 112.,
                _ => 80.,
            }
        }));
        virtual_rows(offsets, cx, move |this, row, cx| {
            let (prefix, video) = if playlist {
                ("pl-track", &this.playlist_videos[indices[row]])
            } else {
                ("feed-row", &this.videos[indices[row]])
            };
            let current = this
                .selected_video
                .as_ref()
                .is_some_and(|v| v.id == video.id);
            this.render_compact_video_row(
                prefix,
                row,
                video,
                current,
                queue.clone(),
                !playlist,
                playlist.then(|| format!("{}.", row + 1)),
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
                && chunk.iter().any(|&idx| is_portrait_video(&videos[idx]));
            grid_card_height(width, portrait) + if i + 1 < n { gap } else { 0. }
        }));
        virtual_rows(offsets, cx, move |this, row, cx| {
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
                        .map(|&i| {
                            let video = &videos[i];
                            let current = this
                                .selected_video
                                .as_ref()
                                .is_some_and(|v| v.id == video.id);
                            this.render_grid_card(
                                prefix,
                                i,
                                video,
                                current,
                                queue.clone(),
                                true,
                                width,
                                cx,
                            )
                        }),
                )
                .into_any_element()
        })
    }

    fn grid_source<'a>(&'a self, queue: &'a ActiveQueue) -> &'a [VideoItem] {
        match queue {
            ActiveQueue::GlobalFeed => &self.videos,
            ActiveQueue::ShortsFeed => &self.shorts_videos,
            ActiveQueue::Related { videos } => videos,
            _ => unreachable!("unsupported grid source"),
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
