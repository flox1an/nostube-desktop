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

use gpui::{Corners, Entity, NativeView, Rgba, StyleRefinement, fill};

use crate::gpu_video::GpuVideo;
use crate::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VideoViewport {
    pub bounds: Bounds<Pixels>,
    /// Colour of the bars around a letterboxed frame.
    pub letterbox: Rgba,
    /// Rounding of the viewport (Shorts sit in a rounded frame).
    pub corner_radius: Pixels,
}

/// Written by the app while its video canvas is laid out; `None` when no canvas is shown.
pub(crate) type SharedViewport = Rc<Cell<Option<VideoViewport>>>;

pub(crate) struct VideoLayer {
    viewport: SharedViewport,
    frame: Option<Arc<RenderImage>>,
    stale: Vec<Arc<RenderImage>>,
    gpu: Option<GpuLayer>,
}

/// GPU output (see `gpu_video`): the frames live in a native view that fills the window.
struct GpuLayer {
    video: Arc<GpuVideo>,
    view: Option<NativeView>,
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
                view: None,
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

    /// The native view, and a canvas that keeps the picture on the viewport. Placing it
    /// during paint uses the bounds the app published in this frame's prepaint.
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
        if let Some(element) = self.render_gpu(window, cx) {
            return element;
        }
        let viewport = self.viewport.clone();
        let frame = self.frame.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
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

/// Window root: the video layer behind the (cached) app view, or in front of it as the
/// mini player while the user browses.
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
        let mini = mini.map(|mini| mini.render(&self.app, layer.clone(), viewport, cx));
        div()
            .relative()
            .size_full()
            .bg(rgb(BG_CANVAS))
            .when(mini.is_none(), |el| {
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
