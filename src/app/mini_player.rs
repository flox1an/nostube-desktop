//! Small picture of the running video while the user browses a full view.
//!
//! The picture itself is the regular [`VideoLayer`](super::video_layer::VideoLayer): the
//! window root moves it in front of the app and gives it the frame built here. Where the
//! video output is a surface of its own (Linux with Wayland), that surface is raised above
//! the window instead. It covers everything the app draws there, so the controls then sit in
//! a bar below the picture.

use super::video_layer::{AppWindowRoot, SharedViewport, VideoLayer, VideoViewport};
use crate::*;
use gpui::Entity;

const MAX_WIDTH: f32 = 320.0;
const MAX_HEIGHT: f32 = 260.0;
/// Largest share of the window's width and height.
const MAX_SHARE: f32 = 0.4;
const MARGIN: f32 = 16.0;
const CONTROL_SIZE: f32 = 28.0;
/// Height of the bar below a picture that covers the app.
const BAR_HEIGHT: f32 = 36.0;

/// What the window root needs to know to draw the mini player.
pub(crate) struct MiniPlayer {
    width: f32,
    height: f32,
    paused: bool,
    /// Shown while there is no picture.
    status: Option<&'static str>,
    title: SharedString,
    lang: i18n::Language,
}

/// Fits a video of the given size into the mini player's box (16:9 while it is unknown).
fn mini_size(video: (u32, u32), window: (f32, f32)) -> (f32, f32) {
    let aspect = if video.0 > 0 && video.1 > 0 {
        (video.0 as f32 / video.1 as f32).clamp(0.4, 3.0)
    } else {
        16.0 / 9.0
    };
    let max_w = MAX_WIDTH.min(window.0 * MAX_SHARE);
    let max_h = MAX_HEIGHT.min(window.1 * MAX_SHARE);
    let width = max_w.min(max_h * aspect);
    (width.round(), (width / aspect).round())
}

impl NosTubeApp {
    /// Whether the running video plays in the corner of a full view.
    pub(crate) fn mini_player_visible(&self) -> bool {
        self.is_gallery_mode()
            && (self.selected_video.is_some() || self.is_live_mode())
            && !self.mini_player_hidden
            // It is drawn in front of the app, so it would cover these.
            && !self.login_panel_open
            && !self.profile_panel_open
            && !self.community_overlay_open()
    }

    pub(crate) fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        if self.playback.eof {
            self.player.seek_absolute(0.0);
            self.playback.eof = false;
        }
        self.player.toggle_pause();
        self.playback.paused = !self.playback.paused;
        // Never sound without a picture.
        self.mini_player_hidden = false;
        self.note_user_activity();
        cx.notify();
    }

    /// Pauses too: without the picture nothing on screen could stop the sound.
    fn close_mini_player(&mut self, cx: &mut Context<Self>) {
        if !self.playback.paused {
            self.player.toggle_pause();
            self.playback.paused = true;
        }
        self.mini_player_hidden = true;
        cx.notify();
    }

    /// Bottom padding for a scrolling view, so that its last row can move out from under
    /// the mini player.
    pub(crate) fn mini_player_room(&self, padding: f32) -> Pixels {
        if !self.mini_player_visible() {
            return px(padding);
        }
        let state = &self.playback;
        let unlimited = (f32::MAX, f32::MAX);
        let (_, height) = mini_size((state.video_width, state.video_height), unlimited);
        px(height + BAR_HEIGHT + 2.0 * MARGIN)
    }

    pub(crate) fn mini_player(&self, window: &Window, cx: &App) -> Option<MiniPlayer> {
        // The file drop overlay covers the window, but not the mini player.
        let files_over_window = self.dragged_files.is_some() && cx.has_active_drag();
        if files_over_window || !self.mini_player_visible() {
            return None;
        }
        let state = &self.playback;
        let viewport = window.viewport_size();
        let (width, height) = mini_size(
            (state.video_width, state.video_height),
            (viewport.width.as_f32(), viewport.height.as_f32()),
        );
        let lang = self.settings.language;
        Some(MiniPlayer {
            width,
            height,
            paused: state.paused,
            status: if is_playback_error(&state.status_text) {
                Some(tr(lang, "mini.unable_to_play"))
            } else if awaits_picture(self.has_video_frame, &state.status_text) {
                Some(tr(lang, "player.connecting"))
            } else {
                None
            },
            title: self
                .selected_video
                .as_ref()
                .map(|video| single_line(&video.title).into())
                .unwrap_or_default(),
            lang,
        })
    }
}

impl MiniPlayer {
    /// A click leads back to the player, which has all other controls. Buttons to pause and
    /// close appear on hover, and stay while the video is paused. Without a `layer` the
    /// picture covers the app, and the buttons have a bar of their own.
    pub(crate) fn render(
        self,
        app: &Entity<NosTubeApp>,
        layer: Option<Entity<VideoLayer>>,
        viewport: SharedViewport,
        cx: &mut Context<AppWindowRoot>,
    ) -> AnyElement {
        let control =
            |id: &'static str,
             icon: icons::Icon,
             tip: &'static str,
             cx: &mut Context<AppWindowRoot>,
             action: fn(&mut NosTubeApp, &mut Context<NosTubeApp>)| {
                let app = app.clone();
                let tip: SharedString = tr(self.lang, tip).into();
                div()
                    .id(id)
                    .size(px(CONTROL_SIZE))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgba(0x000000a6))
                    .hover(|s| s.bg(rgba(0x000000e6)))
                    .text_color(rgb(0xffffff))
                    .cursor_pointer()
                    .tooltip(move |_, cx| NosTubeApp::tooltip_view(tip.clone(), cx))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        app.update(cx, |app, cx| {
                            app.search_focused = false;
                            action(app, cx);
                        });
                    }))
                    .child(icons::icon(icon, 15.0))
            };
        let pause = control(
            "mini-player-pause",
            if self.paused {
                icons::Icon::Play
            } else {
                icons::Icon::Pause
            },
            "menu.play_pause",
            cx,
            |app, cx| app.toggle_playback(cx),
        );
        let close = control(
            "mini-player-close",
            icons::Icon::X,
            "mini.close",
            cx,
            |app, cx| app.close_mini_player(cx),
        );
        let open = app.clone();
        let in_front = layer.is_none();
        let bar = if in_front { BAR_HEIGHT } else { 0.0 };
        // Keeps the border visible.
        let inset = px(if in_front { 1.0 } else { 0.0 });

        div()
            .absolute()
            .right(px(MARGIN))
            .bottom(px(MARGIN))
            .w(px(self.width))
            .h(px(self.height + bar))
            // Strong, or it would be lost on the dark background.
            .shadow(vec![
                gpui::BoxShadow::new(px(0.0), px(10.0), rgba(0x000000e6).into())
                    .blur_radius(px(36.0))
                    .spread_radius(px(6.0)),
            ])
            .bg(rgb(if in_front { BG_ELEVATED } else { BG_CANVAS }))
            .child(
                canvas(
                    move |bounds, _, _| {
                        viewport.set(Some(VideoViewport {
                            bounds,
                            letterbox: rgb(BG_CANVAS),
                            corner_radius: px(0.0),
                            in_front,
                        }));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top(inset)
                .left(inset)
                .right(inset)
                .bottom(px(bar) + inset),
            )
            .children(layer.map(|layer| div().absolute().inset_0().child(layer)))
            // The layer blocks the mouse, so everything clickable is in front of it.
            .child(
                div()
                    .id("mini-player")
                    .group("mini-player")
                    .occlude()
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        open.update(cx, |app, cx| {
                            app.search_focused = false;
                            app.exit_gallery_to_player(cx);
                        });
                    }))
                    .absolute()
                    .inset_0()
                    .border_1()
                    .border_color(rgba(0xffffff33))
                    .text_xs()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .bottom(px(bar))
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(self.status),
                    )
                    .when(in_front, |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left(px(10.0))
                                .right(px(2.0 * CONTROL_SIZE + 18.0))
                                .h(px(BAR_HEIGHT))
                                .flex()
                                .items_center()
                                .child(div().w_full().truncate().child(self.title)),
                        )
                    })
                    .child(
                        div()
                            .absolute()
                            .right(px(if in_front { 4.0 } else { 8.0 }))
                            .map(|el| {
                                if in_front {
                                    el.bottom(px((BAR_HEIGHT - CONTROL_SIZE) / 2.0))
                                } else {
                                    el.top(px(8.0))
                                }
                            })
                            .flex()
                            .flex_row()
                            .gap_1p5()
                            .when(!self.paused && !in_front, |el| {
                                el.invisible().group_hover("mini-player", |s| s.visible())
                            })
                            .child(pause)
                            .child(close),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mini_size_keeps_the_aspect_ratio_inside_its_box() {
        let window = (1400.0, 900.0);
        assert_eq!(mini_size((1920, 1080), window), (320.0, 180.0));
        assert_eq!(mini_size((0, 0), window), (320.0, 180.0));
        let (w, h) = mini_size((1080, 1920), window);
        assert_eq!((w, h), (146.0, 260.0));
        // Small window: never more than its share.
        let (w, _) = mini_size((1920, 1080), (500.0, 900.0));
        assert_eq!(w, 200.0);
    }
}
