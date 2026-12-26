//! Dropping video and audio files from the file manager onto the window.

use crate::accent;
use std::path::{Path, PathBuf};

use gpui::{DispatchPhase, DragMoveEvent, ExternalPaths, canvas, deferred};

use crate::*;

/// The file a drop plays: the first one with a supported video or audio extension.
fn first_playable(paths: &[PathBuf]) -> Option<&Path> {
    paths
        .iter()
        .map(PathBuf::as_path)
        .find(|path| file_associations::is_playable_path(path))
}

impl NosTubeApp {
    pub(super) fn handle_file_drag(
        &mut self,
        event: &DragMoveEvent<ExternalPaths>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files = event.drag(cx);
        if self.dragged_files.as_ref() != Some(files) {
            self.dragged_files = Some(files.clone());
            cx.notify();
        }
    }

    fn handle_file_drop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.dragged_files.take() else {
            return;
        };
        // Shows the controls again, and with them the notice.
        self.note_user_activity();
        let Some(path) = first_playable(files.paths()) else {
            self.set_notice(tr(self.settings.language, "drop.unsupported"), cx);
            return;
        };
        if let Some(name) = path.file_name() {
            window.set_window_title(&single_line(&name.to_string_lossy()));
        }
        self.search_focused = false;
        self.close_account_overlays(cx);
        self.open_local_files(files.paths().to_vec(), cx);
        self.focus_handle.focus(window, cx);
    }

    /// Covers the window, open menus included, while files are dragged over it.
    pub(super) fn render_file_drop_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !cx.has_active_drag() {
            // The files have left the window.
            self.dragged_files = None;
        }
        let playable = first_playable(self.dragged_files.as_ref()?.paths()).is_some();
        let (key, border) = if playable {
            ("drop.play", accent::fill())
        } else {
            ("drop.unsupported", BORDER_SUBTLE)
        };
        // `on_drop` needs a hovered hitbox, and GPUI reports none while the last input was a
        // key press; a file drag does not change that. So listen for the release directly.
        let app = cx.weak_entity();
        let drop_listener = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && cx.has_active_drag() {
                        let _ = app.update(cx, |this, cx| this.handle_file_drop(window, cx));
                        cx.stop_propagation();
                    }
                });
            },
        );
        let overlay = div()
            .id("file-drop-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .p_4()
            .bg(rgba(0x000000b3))
            .child(drop_listener.absolute().size_0())
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .rounded_lg()
                    .border_2()
                    .border_dashed()
                    .border_color(rgb(border))
                    .text_color(rgb(TEXT_PRIMARY))
                    .when(playable, |el| {
                        el.child(icons::icon(icons::Icon::Play, 40.0))
                    })
                    .child(tr(self.settings.language, key)),
            );
        Some(deferred(overlay).with_priority(1).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_playable_skips_other_files() {
        let paths = ["notes.txt", "clips", "b.MKV", "a.mp4"].map(PathBuf::from);
        assert_eq!(first_playable(&paths), Some(Path::new("b.MKV")));
        assert_eq!(first_playable(&paths[..2]), None);
        assert_eq!(first_playable(&[]), None);
    }
}
