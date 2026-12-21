//! The right panel (video info, comments, live chat) and its resize handle.

use crate::settings::DEFAULT_RIGHT_PANEL_WIDTH as DEFAULT_WIDTH;
use crate::*;

const MIN_WIDTH: f32 = 260.0;
const MAX_WIDTH: f32 = 720.0;
/// Room that always stays free for the video.
const MIN_VIDEO_WIDTH: f32 = 320.0;
const FEED_SIDEBAR_WIDTH: f32 = 310.0;
const HANDLE_WIDTH: f32 = 6.0;

/// The width to draw for a wanted width when `available` is left beside other sidebars.
fn fitted_width(wanted: f32, available: f32) -> f32 {
    let wanted = if wanted.is_finite() {
        wanted
    } else {
        DEFAULT_WIDTH
    };
    let max = (available - MIN_VIDEO_WIDTH).clamp(MIN_WIDTH, MAX_WIDTH);
    wanted.clamp(MIN_WIDTH, max)
}

impl NosTubeApp {
    fn fit_right_panel(&self, wanted: f32, window: &Window) -> f32 {
        let feed_open =
            self.show_feed_sidebar && matches!(self.main_view_mode, MainViewMode::Player);
        let feed_width = if feed_open { FEED_SIDEBAR_WIDTH } else { 0.0 };
        fitted_width(wanted, window.viewport_size().width.as_f32() - feed_width)
    }

    pub(crate) fn right_panel_width(&self, window: &Window) -> f32 {
        self.fit_right_panel(self.settings.right_panel_width, window)
    }

    pub(crate) fn render_right_panel(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        div()
            .relative()
            .flex_shrink_0()
            .h_full()
            .w(px(self.right_panel_width(window)))
            .child(self.render_info_sidebar(cx))
            .child(self.render_resize_handle(cx))
            .into_any_element()
    }

    /// Drag to resize, double-click for the default width.
    fn render_resize_handle(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let dragging = self.right_panel_drag.is_some();
        let app = cx.entity().downgrade();
        div()
            .id("right-panel-resize")
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(HANDLE_WIDTH))
            .cursor_col_resize()
            .occlude()
            .when(dragging, |el| el.bg(rgb(ACCENT_VIOLET)))
            .hover(|s| s.bg(rgb(ACCENT_VIOLET)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        this.right_panel_drag = None;
                        this.save_right_panel_width(DEFAULT_WIDTH, cx);
                    } else {
                        let right_of_cursor =
                            (window.viewport_size().width - event.position.x).as_f32();
                        this.right_panel_drag =
                            Some(this.right_panel_width(window) - right_of_cursor);
                    }
                    cx.notify();
                }),
            )
            // While dragging, follow the mouse wherever it is: hover-based listeners would
            // lose it over the video or when it outruns the handle.
            .when(dragging, |el| {
                el.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, window, _| {
                            let moved = app.clone();
                            window.on_mouse_event(
                                move |event: &MouseMoveEvent, phase, window, cx| {
                                    if phase == gpui::DispatchPhase::Capture {
                                        let _ = moved.update(cx, |this, cx| {
                                            this.drag_right_panel(event, window, cx);
                                        });
                                    }
                                },
                            );
                            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                if phase == gpui::DispatchPhase::Capture
                                    && event.button == MouseButton::Left
                                {
                                    let _ = app.update(cx, |this, cx| {
                                        this.finish_right_panel_drag(cx);
                                    });
                                }
                            });
                        },
                    )
                    .size_full(),
                )
            })
    }

    fn drag_right_panel(
        &mut self,
        event: &MouseMoveEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(grab_offset) = self.right_panel_drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // Released outside the window.
            self.finish_right_panel_drag(cx);
            return;
        }
        let wanted = (window.viewport_size().width - event.position.x).as_f32() + grab_offset;
        let width = self.fit_right_panel(wanted, window);
        if width != self.settings.right_panel_width {
            self.settings.right_panel_width = width;
            cx.notify();
        }
    }

    fn finish_right_panel_drag(&mut self, cx: &mut Context<Self>) {
        if self.right_panel_drag.take().is_some() {
            self.save_right_panel_width(self.settings.right_panel_width, cx);
            cx.notify();
        }
    }

    fn save_right_panel_width(&mut self, width: f32, cx: &mut Context<Self>) {
        self.apply_settings_change(false, cx, |s, _, _| s.right_panel_width = width);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_stays_usable_and_leaves_room_for_the_video() {
        assert_eq!(fitted_width(400.0, 1320.0), 400.0);
        assert_eq!(fitted_width(50.0, 1320.0), MIN_WIDTH);
        assert_eq!(fitted_width(5000.0, 3000.0), MAX_WIDTH);
        assert_eq!(fitted_width(700.0, 900.0), 580.0);
        // Tiny window: the panel keeps its minimum.
        assert_eq!(fitted_width(400.0, 300.0), MIN_WIDTH);
        assert_eq!(fitted_width(f32::NAN, 1320.0), DEFAULT_WIDTH);
    }
}
