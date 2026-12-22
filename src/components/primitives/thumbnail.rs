use crate::accent;
use std::sync::Arc;

use gpui::{
    AnyElement, Div, FontWeight, IntoElement, ObjectFit, ParentElement, RenderImage, SharedString,
    Styled, StyledImage, div, img, prelude::FluentBuilder, px, relative, rgb, rgba,
};

use crate::{TEXT_MUTED, icons};

/// Radius of an image at the edge of a `rounded_xl` card: 12 px less the 1 px border.
/// GPUI clips children to a rectangle only, so images must round their own corners.
pub(crate) const CARD_IMAGE_RADIUS: f32 = 11.0;
const ROW_IMAGE_RADIUS: f32 = 8.0;

/// How large the overlays (duration, play icon, progress) are drawn, and which corners are
/// round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThumbnailSize {
    /// List rows: round on all sides.
    Small,
    /// Top of a `rounded_xl` grid card: round at the top.
    Large,
}

pub(crate) struct Thumbnail {
    /// `None` shows a play icon as placeholder.
    pub(crate) image: Option<Arc<RenderImage>>,
    /// Requests the image once the thumbnail is on screen.
    pub(crate) observer: Option<AnyElement>,
    pub(crate) duration_label: Option<SharedString>,
    /// Watched share from 0 to 1; `None` hides the bar.
    pub(crate) progress: Option<f32>,
    pub(crate) size: ThumbnailSize,
}

/// Video thumbnail with duration badge and watch progress. It fills the available width;
/// callers set the height and further overlays.
pub(crate) fn thumbnail(content: Thumbnail) -> Div {
    let large = content.size == ThumbnailSize::Large;
    let bottom_radius = px(if large { 0.0 } else { ROW_IMAGE_RADIUS });
    let top_radius = px(if large {
        CARD_IMAGE_RADIUS
    } else {
        ROW_IMAGE_RADIUS
    });
    div()
        .rounded_t(top_radius)
        .rounded_b(bottom_radius)
        .relative()
        .w_full()
        .bg(rgb(0x0b0b10))
        .overflow_hidden()
        .children(content.observer)
        .child(match content.image {
            Some(image) => img(image)
                .size_full()
                .rounded_t(top_radius)
                .rounded_b(bottom_radius)
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(TEXT_MUTED))
                .child(icons::icon(
                    icons::Icon::Play,
                    if large { 22.0 } else { 16.0 },
                ))
                .into_any_element(),
        })
        .when_some(content.duration_label, |el, label| {
            let inset = px(if large { 8.0 } else { 4.0 });
            // Clear of the progress bar.
            let raised = !large && content.progress.is_some();
            let badge = div()
                .absolute()
                .bottom(if raised { px(9.0) } else { inset })
                .right(inset)
                .bg(rgba(0x000000cc))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(0xffffff))
                .child(label);
            el.child(if large {
                badge.px_2().py_1().rounded_md()
            } else {
                badge.px_1().rounded_sm()
            })
        })
        .when_some(content.progress, |el, progress| {
            el.child(
                div()
                    .absolute()
                    .map(|bar| {
                        if large {
                            bar.bottom_0().left_0().right_0().h(px(4.0))
                        } else {
                            // Inside the round corners.
                            let bar = bar.bottom(px(4.0)).left(px(5.0)).right(px(5.0));
                            bar.h(px(3.0)).rounded_full()
                        }
                    })
                    .bg(rgba(0xffffff50))
                    .child(
                        div()
                            .h_full()
                            .when(!large, |fill| fill.rounded_full())
                            .w(relative(progress.clamp(0.0, 1.0)))
                            .bg(rgb(accent::fill())),
                    ),
            )
        })
}
