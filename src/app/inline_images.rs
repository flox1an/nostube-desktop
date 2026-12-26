//! Previews of the pictures linked in a chat message or comment.

use crate::accent;
use crate::chat_images::{Author, host_of, image_links, shows_at_once, without_links};
use crate::settings::ChatImages;
use crate::*;

/// Fixed, so that a loading picture does not move the messages around it.
const PICTURE_HEIGHT: f32 = 140.0;
/// Narrower than the panel, so that a very wide picture is not cut off.
const PICTURE_MAX_WIDTH: f32 = 260.0;

/// The box of a preview: as wide as the picture's shape asks for, within limits.
fn preview_width(width: i32, height: i32) -> f32 {
    let aspect = width.max(1) as f32 / height.max(1) as f32;
    (PICTURE_HEIGHT * aspect).clamp(24.0, PICTURE_MAX_WIDTH)
}

impl NosTubeApp {
    /// Splits a text into what is shown as text and the previews below it. `host` is the
    /// streamer, or the author of the video.
    pub(crate) fn inline_images(
        &self,
        id: &str,
        content: &str,
        author: &str,
        host: Option<&str>,
        cx: &mut Context<Self>,
    ) -> (String, Option<AnyElement>) {
        let setting = self.settings.chat.images;
        let links = image_links(content);
        if setting == ChatImages::Off || links.is_empty() {
            return (content.to_owned(), None);
        }
        let me = self.session_state.scope.pubkey();
        let at_once = shows_at_once(
            setting,
            &Author {
                pubkey: author,
                me,
                host,
                followed: &self.community.follows.followed_pubkeys,
                // Never ask about the user's own account: it would tell the service who asks.
                score: (setting == ChatImages::Trusted && me != Some(author))
                    .then(|| self.personal_scores.get(author))
                    .flatten(),
            },
        );
        let mut shown = Vec::new();
        let mut previews = Vec::new();
        for (index, link) in links.into_iter().enumerate() {
            let key = SharedString::from(format!("{id}-picture-{index}"));
            if !at_once && !self.revealed_images.contains(link) {
                previews.push(self.hidden_picture(key, link, cx));
                shown.push(link);
                continue;
            }
            // A picture that cannot be loaded stays a link in the text.
            let Some(slot) = self.chat_image(link, author) else {
                continue;
            };
            previews.push(picture(key, link.to_owned(), slot, cx));
            shown.push(link);
        }
        let text = without_links(content, &shown);
        let previews = (!previews.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_1()
                .children(previews)
                .into_any_element()
        });
        (text, previews)
    }

    pub(crate) fn hidden_picture(
        &self,
        id: SharedString,
        link: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = tf(
            self.settings.language,
            "live.chat_show_image",
            &[&host_of(link)],
        );
        let link = link.to_owned();
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(BG_BUTTON))
            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
            .cursor_pointer()
            .text_xs()
            .text_color(rgb(accent::text()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.revealed_images.insert(link.clone());
                cx.notify();
            }))
            .child(label)
            .into_any_element()
    }
}

fn picture(
    id: SharedString,
    link: String,
    slot: crate::app::image_loader::ImageSlot,
    cx: &mut Context<NosTubeApp>,
) -> AnyElement {
    let frame = div()
        .relative()
        .h(px(PICTURE_HEIGHT))
        .max_w_full()
        .rounded_md()
        .overflow_hidden()
        .children(slot.observer);
    let Some(image) = slot.loaded else {
        return frame
            .w(px(PICTURE_HEIGHT))
            .bg(rgb(BG_BUTTON))
            .into_any_element();
    };
    let size = image.size(0);
    frame
        .w(px(preview_width(size.width.0, size.height.0)))
        .child(
            div()
                .id(id.clone())
                .size_full()
                .cursor_pointer()
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&link)))
                // GPUI plays an animation only for an element with an id.
                .child(
                    img(image)
                        .id(SharedString::from(format!("{id}-img")))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_width_follows_the_shape_within_limits() {
        assert_eq!(preview_width(320, 320), PICTURE_HEIGHT);
        assert_eq!(preview_width(320, 240), PICTURE_HEIGHT * 4.0 / 3.0);
        assert_eq!(preview_width(320, 40), PICTURE_MAX_WIDTH);
        assert_eq!(preview_width(1, 320), 24.0);
    }
}
