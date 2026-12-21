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

use gpui::{Corners, Entity, Rgba, StyleRefinement, fill};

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
}

impl VideoLayer {
    pub(crate) fn new(viewport: SharedViewport) -> Self {
        Self {
            viewport,
            frame: None,
            stale: Vec::new(),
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
    }
}

impl Render for VideoLayer {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        super::render_stats::tick("VideoLayer");
        // Release replaced frames from the GPU atlas.
        for old in self.stale.drain(..) {
            let _ = window.drop_image(old);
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
    }
}

/// Window root: the video layer behind the (cached) app view.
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
        div()
            .relative()
            .size_full()
            .bg(rgb(BG_CANVAS))
            .child(div().absolute().inset_0().child(self.layer.clone()))
            .child(
                self.app
                    .clone()
                    .cached(StyleRefinement::default().size_full()),
            )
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
