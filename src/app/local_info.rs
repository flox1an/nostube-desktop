//! The side panel of a video file from disk: facts about the file, nothing from Nostr.

use std::path::Path;

use crate::local_file::readable_size;
use crate::ui_controls::{ButtonVariant, action_button};
use crate::*;

impl NosTubeApp {
    pub(crate) fn render_local_file_panel(
        &self,
        video: &VideoItem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let path = Path::new(video.id.trim_start_matches("file:")).to_path_buf();
        let state = &self.playback;
        let folder = path
            .parent()
            .map(|dir| dir.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut facts = vec![("local.folder", folder)];
        // One look at the file per frame of an open panel; no video is read for it.
        if let Ok(meta) = std::fs::metadata(&path) {
            facts.push(("local.size", readable_size(meta.len())));
        }
        if state.video_width > 0 && state.video_height > 0 {
            let resolution = format!("{} × {}", state.video_width, state.video_height);
            facts.push(("local.resolution", resolution));
        }
        if state.duration > 0.0 {
            facts.push(("local.duration", format_time(state.duration)));
        }

        let rows = facts.into_iter().map(|(label, value)| {
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr(lang, label)),
                )
                .child(div().text_sm().text_color(rgb(TEXT_PRIMARY)).child(value))
        });

        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_3()
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(video.title.clone()),
            )
            .children(rows)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(action_button(
                        "local-reveal-btn",
                        tr(lang, "local.reveal"),
                        ButtonVariant::Secondary,
                        cx.listener(move |_, _, _, cx| cx.reveal_path(&path)),
                    ))
                    // A Chromecast cannot get files of this computer.
                    .when(cfg!(target_os = "macos"), |el| {
                        el.child(self.cast_button("local-cast-btn", cx))
                    }),
            )
            .into_any_element()
    }
}
