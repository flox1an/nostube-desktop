//! Video frames live in their own view, painted *behind* the cached app view.
//!
//! GPUI marks every ancestor of a notified view dirty, so a video view nested inside
//! `NosTubeApp` would rebuild the whole UI on every frame. Instead the window root
//! (`AppWindowRoot`) holds two siblings: this layer (painted first) and the app view
//! wrapped in `.cached(..)`. A new frame only dirties the layer and the thin root; the
//! app view is reused from the previous frame. The app leaves its video viewport
//! transparent and publishes the viewport bounds through [`SharedViewport`] during
//! prepaint; the layer reads them during paint (which runs after every prepaint), so
//! the picture follows layout changes in the same frame.

use std::cell::Cell;
use std::rc::Rc;

#[cfg(target_os = "macos")]
use gpui::NativeView;
#[cfg(any(not(target_os = "macos"), test))]
use gpui::Point;
use gpui::{Corners, Entity, Rgba, StyleRefinement, fill};

use crate::gpu_video::GpuVideo;
use crate::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VideoViewport {
    pub bounds: Bounds<Pixels>,
    /// Colour of the bars around a letterboxed frame.
    pub letterbox: Rgba,
    /// Rounding of the viewport (Shorts sit in a rounded frame).
    pub corner_radius: Pixels,
    /// Whether the picture belongs in front of the app instead of behind it (mini player).
    pub in_front: bool,
}

/// Written by the app while its video canvas is laid out; `None` when no canvas is shown.
pub(crate) type SharedViewport = Rc<Cell<Option<VideoViewport>>>;

pub(crate) struct VideoLayer {
    viewport: SharedViewport,
    frame: Option<Arc<RenderImage>>,
    stale: Vec<Arc<RenderImage>>,
    gpu: Option<GpuLayer>,
}

/// GPU output (see `gpu_video`): on macOS the frames live in a native view that fills the
/// window, elsewhere they sit underneath the window.
struct GpuLayer {
    video: Arc<GpuVideo>,
    #[cfg(target_os = "macos")]
    view: Option<NativeView>,
    /// Whether the output was put underneath the window; `None` before the first attempt.
    #[cfg(not(target_os = "macos"))]
    attached: Option<bool>,
    visible: bool,
}

impl VideoLayer {
    pub(crate) fn new(viewport: SharedViewport, gpu: Option<Arc<GpuVideo>>) -> Self {
        Self {
            viewport,
            frame: None,
            stale: Vec::new(),
            gpu: gpu.map(|video| GpuLayer {
                video,
                #[cfg(target_os = "macos")]
                view: None,
                #[cfg(not(target_os = "macos"))]
                attached: None,
                visible: false,
            }),
        }
    }

    /// Reveals the GPU output once it holds a frame of the current source.
    pub(crate) fn show_gpu_video(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.visible = true;
        }
    }

    pub(crate) fn set_frame(&mut self, frame: Arc<RenderImage>) {
        if let Some(old) = self.frame.replace(frame) {
            self.stale.push(old);
        }
    }

    pub(crate) fn clear(&mut self) {
        if let Some(old) = self.frame.take() {
            self.stale.push(old);
        }
        if let Some(gpu) = &mut self.gpu {
            gpu.visible = false;
            gpu.video.clear();
        }
    }

    /// Whether this layer paints the window background itself, to leave a hole for the video
    /// underneath the window.
    fn paints_backdrop(&self) -> bool {
        cfg!(not(target_os = "macos")) && self.gpu.is_some()
    }

    /// The window background, with a hole through which the video underneath shows.
    #[cfg(not(target_os = "macos"))]
    fn render_gpu(&mut self, window: &mut Window, _: &mut Context<Self>) -> Option<AnyElement> {
        let gpu = self.gpu.as_mut()?;
        let attached = *gpu.attached.get_or_insert_with(|| gpu.video.attach(window));
        let shown = attached && gpu.visible;
        let video = gpu.video.clone();
        let viewport = self.viewport.clone();
        Some(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let viewport = viewport.get().filter(|_| shown);
                    video.place(viewport, window);
                    let hole = viewport.filter(|viewport| !viewport.in_front);
                    paint_backdrop(bounds, hole, window);
                },
            )
            .size_full()
            .into_any_element(),
        )
    }

    /// The native view, and a canvas that keeps the picture on the viewport. Placing it
    /// during paint uses the bounds the app published in this frame's prepaint.
    #[cfg(target_os = "macos")]
    fn render_gpu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let gpu = self.gpu.as_mut().filter(|gpu| gpu.visible)?;
        if gpu.view.is_none() {
            gpu.view = gpu.video.attach(window, cx);
        }
        let view = gpu.view.clone()?;
        let video = gpu.video.clone();
        let viewport = self.viewport.clone();
        Some(
            div()
                .size_full()
                .child(div().absolute().inset_0().child(view))
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, _, _| {
                            // The native view fills this layer, which is the window or the
                            // mini player's frame.
                            let viewport = viewport.get().map(|mut viewport| {
                                viewport.bounds.origin -= bounds.origin;
                                viewport
                            });
                            video.place(viewport, bounds.size.height.as_f32());
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                // The app in front handles all mouse input; without this the native view
                // would swallow moves and clicks wherever the app doesn't block them.
                .child(div().absolute().inset_0().occlude())
                .into_any_element(),
        )
    }
}

impl Render for VideoLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::render_stats::tick("VideoLayer");
        // Release replaced frames from the GPU atlas.
        for old in self.stale.drain(..) {
            let _ = window.drop_image(old);
        }
        // With GPU output there are only frames here if mpv fell back to the software renderer.
        if self.frame.is_none()
            && let Some(element) = self.render_gpu(window, cx)
        {
            return element;
        }
        let viewport = self.viewport.clone();
        let frame = self.frame.clone();
        #[cfg(not(target_os = "macos"))]
        let unused_gpu = self.gpu.as_ref().map(|gpu| gpu.video.clone());
        canvas(
            |_, _, _| {},
            move |_bounds, _, window, _| {
                #[cfg(not(target_os = "macos"))]
                if let Some(video) = unused_gpu {
                    video.place(None, window);
                    paint_backdrop(_bounds, None, window);
                }
                let (Some(vp), Some(frame)) = (viewport.get(), frame) else {
                    return;
                };
                let radii = Corners::all(vp.corner_radius);
                window.paint_quad(fill(vp.bounds, vp.letterbox).corner_radii(radii));
                let size = frame.size(0);
                let fitted = contain_fit(vp.bounds, size.width.0 as f32, size.height.0 as f32);
                let _ = window.paint_image(vp.bounds, fitted, radii, frame, 0, false);
            },
        )
        .size_full()
        .into_any_element()
    }
}

/// Fills the window except for the video viewport, whose corners stay rounded.
#[cfg(not(target_os = "macos"))]
fn paint_backdrop(window_bounds: Bounds<Pixels>, hole: Option<VideoViewport>, window: &mut Window) {
    let Some(hole) = hole else {
        window.paint_quad(fill(window_bounds, rgb(BG_CANVAS)));
        return;
    };
    for strip in strips_around(window_bounds, hole.bounds) {
        window.paint_quad(fill(strip, rgb(BG_CANVAS)));
    }
    if hole.corner_radius <= px(0.0) {
        return;
    }
    for [corner, start, end] in corner_masks(hole.bounds, hole.corner_radius) {
        let mut path = gpui::PathBuilder::fill();
        path.move_to(corner);
        path.line_to(start);
        // Control points at 0.5523 of the radius approximate a quarter circle.
        let toward = |from: Point<Pixels>| from + (corner - from) * 0.5523;
        path.cubic_bezier_to(end, toward(start), toward(end));
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, rgb(BG_CANVAS));
        }
    }
}

/// The parts of `outer` above, below, left and right of `hole`.
#[cfg(any(not(target_os = "macos"), test))]
fn strips_around(outer: Bounds<Pixels>, hole: Bounds<Pixels>) -> [Bounds<Pixels>; 4] {
    let hole = hole.intersect(&outer);
    let strip =
        |left, top, right, bottom| Bounds::from_corners(point(left, top), point(right, bottom));
    [
        strip(outer.left(), outer.top(), outer.right(), hole.top()),
        strip(outer.left(), hole.bottom(), outer.right(), outer.bottom()),
        strip(outer.left(), hole.top(), hole.left(), hole.bottom()),
        strip(hole.right(), hole.top(), outer.right(), hole.bottom()),
    ]
}

/// For each corner of `bounds`: the corner itself and the two ends of its rounding.
#[cfg(any(not(target_os = "macos"), test))]
fn corner_masks(bounds: Bounds<Pixels>, radius: Pixels) -> [[Point<Pixels>; 3]; 4] {
    let r = radius
        .min(bounds.size.width / 2.0)
        .min(bounds.size.height / 2.0);
    let mask = |x: Pixels, y: Pixels, dx: Pixels, dy: Pixels| {
        [point(x, y), point(x + dx, y), point(x, y + dy)]
    };
    [
        mask(bounds.left(), bounds.top(), r, r),
        mask(bounds.right(), bounds.top(), -r, r),
        mask(bounds.right(), bounds.bottom(), -r, -r),
        mask(bounds.left(), bounds.bottom(), r, -r),
    ]
}

/// Window root: the video layer behind the (cached) app view, or in front of it as the
/// mini player while the user browses. A layer that paints the backdrop always stays behind;
/// for the mini player, the video output itself is raised above the window.
pub(crate) struct AppWindowRoot {
    app: Entity<NosTubeApp>,
    layer: Entity<VideoLayer>,
}

impl AppWindowRoot {
    pub(crate) fn new(app: Entity<NosTubeApp>, layer: Entity<VideoLayer>) -> Self {
        Self { app, layer }
    }
}

impl Render for AppWindowRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Keyboard actions are handled on the app view; with nothing focused they would
        // start (and end) at this root, so hand focus back to the app.
        if window.focused(cx).is_none() {
            let handle = self.app.read(cx).focus_handle.clone();
            handle.focus(window, cx);
        }
        let app = self.app.read(cx);
        let mini = app.mini_player(window, cx);
        let viewport = app.video_viewport.clone();
        let layer = self.layer.clone();
        let paints_backdrop = layer.read(cx).paints_backdrop();
        let mini = mini.map(|mini| {
            let layer = (!paints_backdrop).then(|| layer.clone());
            mini.render(&self.app, layer, viewport, cx)
        });
        div()
            .relative()
            .size_full()
            .when(!paints_backdrop, |el| el.bg(rgb(BG_CANVAS)))
            .when(paints_backdrop || mini.is_none(), |el| {
                el.child(div().absolute().inset_0().child(layer))
            })
            .child(
                self.app
                    .clone()
                    .cached(StyleRefinement::default().size_full()),
            )
            .children(mini)
    }
}

/// Largest rectangle with the image's aspect ratio centred inside `container`
/// (CSS `object-fit: contain`).
pub(crate) fn contain_fit(container: Bounds<Pixels>, img_w: f32, img_h: f32) -> Bounds<Pixels> {
    let cw = container.size.width.as_f32();
    let ch = container.size.height.as_f32();
    if img_w <= 0.0 || img_h <= 0.0 || cw <= 0.0 || ch <= 0.0 {
        return container;
    }
    let scale = (cw / img_w).min(ch / img_h);
    let w = img_w * scale;
    let h = img_h * scale;
    Bounds {
        origin: point(
            container.origin.x + px((cw - w) / 2.0),
            container.origin.y + px((ch - h) / 2.0),
        ),
        size: size(px(w), px(h)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(h)),
        }
    }

    #[test]
    fn strips_cover_everything_but_the_hole() {
        let outer = rect(0.0, 0.0, 100.0, 80.0);
        assert_eq!(
            strips_around(outer, rect(10.0, 20.0, 50.0, 30.0)),
            [
                rect(0.0, 0.0, 100.0, 20.0),
                rect(0.0, 50.0, 100.0, 30.0),
                rect(0.0, 20.0, 10.0, 30.0),
                rect(60.0, 20.0, 40.0, 30.0),
            ]
        );
        // A hole that fills the window leaves nothing to paint.
        assert!(strips_around(outer, outer).iter().all(Bounds::is_empty));
    }

    #[test]
    fn corner_masks_stay_inside_small_bounds() {
        let masks = corner_masks(rect(0.0, 0.0, 10.0, 40.0), px(8.0));
        assert_eq!(
            masks[0],
            [
                point(px(0.0), px(0.0)),
                point(px(5.0), px(0.0)),
                point(px(0.0), px(5.0))
            ]
        );
        assert_eq!(masks[2][1], point(px(5.0), px(40.0)));
    }

    #[test]
    fn wide_image_is_letterboxed_vertically() {
        let fitted = contain_fit(rect(10.0, 20.0, 400.0, 400.0), 1600.0, 900.0);
        assert_eq!(fitted, rect(10.0, 107.5, 400.0, 225.0));
    }

    #[test]
    fn tall_image_is_pillarboxed() {
        let fitted = contain_fit(rect(0.0, 0.0, 1000.0, 500.0), 720.0, 1280.0);
        assert_eq!(fitted.size.height, px(500.0));
        assert!((fitted.origin.x.as_f32() - 359.375).abs() < 0.01);
    }

    #[test]
    fn degenerate_sizes_fall_back_to_container() {
        let container = rect(0.0, 0.0, 100.0, 50.0);
        assert_eq!(contain_fit(container, 0.0, 10.0), container);
    }
}
