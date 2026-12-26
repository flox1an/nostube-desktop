//! Switching the main window between its full library size and a remembered mini-player
//! rectangle in the corner of the screen (`View → Mini Player`, `Cmd+Shift+M` / `Ctrl+Shift+M`,
//! or clicking the album cover in the mini player).

use crate::window_fit::{self, MINI_DEFAULT_HEIGHT, MINI_DEFAULT_WIDTH, WindowRect};
use crate::*;

const NORMAL_FALLBACK_WIDTH: f64 = 1320.0;
const NORMAL_FALLBACK_HEIGHT: f64 = 840.0;
/// Viewport height below which a manually shrunk window is already treated as mini-sized.
const MANUAL_MINI_THRESHOLD_PX: f32 = 220.0;

fn centered_normal_frame(visible: WindowRect) -> WindowRect {
    let width = NORMAL_FALLBACK_WIDTH.min(visible.width);
    let height = NORMAL_FALLBACK_HEIGHT.min(visible.height);
    WindowRect {
        x: visible.x + (visible.width - width) / 2.0,
        y: visible.y + (visible.height - height) / 2.0,
        width,
        height,
    }
}

impl NosTubeApp {
    pub(crate) fn sync_menus(&self, cx: &mut App) {
        cx.set_menus(app_menu::menus(
            self.settings.language,
            self.keep_on_top,
            self.mini_window_active,
        ));
    }

    pub(crate) fn toggle_mini_player(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let viewport = window.viewport_size();
        let currently_mini =
            self.mini_window_active || viewport.height.as_f32() < MANUAL_MINI_THRESHOLD_PX;
        let enter_mini = !currently_mini;

        if enter_mini {
            self.normal_window_size = Some(viewport);
            if self.audio.selected.is_some() {
                self.mini_return_mode = Some(match self.main_view_mode {
                    MainViewMode::AudioPlayer => MainViewMode::AudioGrid,
                    other => other,
                });
                self.main_view_mode = MainViewMode::AudioPlayer;
                self.audio.filter_focused = false;
                self.search_focused = false;
            }
            self.mini_window_active = true;
        } else {
            self.mini_window_active = false;
            if let Some(return_mode) = self.mini_return_mode.take() {
                self.main_view_mode = return_mode;
            } else if self.main_view_mode == MainViewMode::AudioPlayer
                && self.audio.selected.is_some()
            {
                self.main_view_mode = MainViewMode::AudioGrid;
            }
            self.note_user_activity();
        }
        self.sync_menus(cx);
        cx.notify();

        let saved_mini = self.mini_window_frame;
        let saved_normal = self.normal_window_frame;
        let saved_normal_size = self.normal_window_size;

        // Resize outside the current GPUI update so synchronous AppKit resize callbacks apply
        // cleanly (see `window_fit::NativeWindow`).
        cx.spawn_in(window, async move |this, cx| {
            let native = cx
                .update(|window, _| window_fit::native(window))
                .ok()
                .flatten();

            if let Some(native) = native
                && let Some((current, visible)) = native.frame_and_visible()
            {
                let target = if enter_mini {
                    let _ = this.update(cx, |app, _| {
                        app.normal_window_frame = Some(current);
                    });
                    saved_mini.unwrap_or_else(|| window_fit::default_mini_frame(visible))
                } else {
                    let _ = this.update(cx, |app, _| {
                        app.mini_window_frame = Some(current);
                    });
                    saved_normal.unwrap_or_else(|| centered_normal_frame(visible))
                };
                native.set_frame(target);
                return;
            }

            // Cross-platform fallback when native window frame positioning isn't available.
            let _ = cx.update(|window, _| {
                if enter_mini {
                    window.resize(size(
                        px(MINI_DEFAULT_WIDTH as f32),
                        px(MINI_DEFAULT_HEIGHT as f32),
                    ));
                } else {
                    let target = saved_normal_size.unwrap_or_else(|| {
                        size(
                            px(NORMAL_FALLBACK_WIDTH as f32),
                            px(NORMAL_FALLBACK_HEIGHT as f32),
                        )
                    });
                    window.resize(target);
                }
            });
        })
        .detach();
    }
}
