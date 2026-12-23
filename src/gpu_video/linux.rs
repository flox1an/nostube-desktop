//! GPU video output for Wayland.
//!
//! libmpv renders with OpenGL straight into a subsurface that sits below the app's surface,
//! or above it for the mini player.
//! The compositor puts both together, so frames decoded by VA-API never pass through main
//! memory and a new frame needs neither the UI thread nor a GPUI redraw.
//!
//! The subsurface lives on GPUI's own Wayland connection: a surface can only be attached to
//! one of the same connection. It therefore has to be gone before that connection closes,
//! see [`GpuVideo::shutdown`]. X11 uses the software renderer.
//!
//! `NOSTUBE_VIDEO_RENDERER=gpu` accepts software OpenGL (llvmpipe) too, for testing.

use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use gpui::{Bounds, Pixels, Rgba, Window};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_compositor::WlCompositor, wl_region::WlRegion, wl_registry::WlRegistry,
    wl_subcompositor::WlSubcompositor, wl_subsurface::WlSubsurface, wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};

use self::egl_surface::{GlSurface, egl, gl_proc_address, is_software_gl};
use super::{FrameGate, target_size};
use crate::app::video_layer::{VideoViewport, contain_fit};

mod egl_surface;

/// Whether [`GpuVideo::new`] is worth trying, asked before the window exists: GPUI uses
/// Wayland and no software rendering was requested.
pub(crate) fn is_expected(compositor: &str) -> bool {
    compositor == "Wayland" && !requested_renderer("software")
}

fn requested_renderer(name: &str) -> bool {
    std::env::var_os("NOSTUBE_VIDEO_RENDERER").is_some_and(|v| v == name)
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

/// Where the subsurface goes and how many pixels it holds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    /// Whole surface coordinates that cover the viewport.
    position: (i32, i32),
    size: (i32, i32),
    pixels: (u32, u32),
    letterbox: Rgba,
    in_front: bool,
}

impl Placement {
    fn new(viewport: &VideoViewport, scale: f32) -> Option<Self> {
        let Bounds { origin, size } = viewport.bounds;
        // Subsurfaces are positioned in whole units. The backdrop covers the excess.
        let start = |v: Pixels| v.as_f32().floor() as i32;
        let end = |v: Pixels| v.as_f32().ceil() as i32;
        let position = (start(origin.x), start(origin.y));
        let size = (
            end(origin.x + size.width) - position.0,
            end(origin.y + size.height) - position.1,
        );
        let pixels = |side: i32| ((side as f32 * scale).round() as u32).max(1);
        (size.0 > 0 && size.1 > 0).then(|| Self {
            position,
            size,
            pixels: (pixels(size.0), pixels(size.1)),
            letterbox: viewport.letterbox,
            in_front: viewport.in_front,
        })
    }
}

/// What the UI wants to see; applied by whichever thread holds the surface.
#[derive(Default)]
struct Layout {
    placement: Option<Placement>,
    /// The current repaint covers the picture; it may shrink with the next one.
    closing: bool,
    /// The surface still has to be told its new size.
    unapplied: bool,
}

impl Layout {
    fn in_front(&self) -> bool {
        self.placement.is_some_and(|p| p.in_front)
    }

    /// Returns whether the placement changed.
    fn update(&mut self, wanted: Option<Placement>) -> bool {
        if wanted.is_none() && self.placement.is_some() && !self.in_front() && !self.closing {
            // The window on screen still has the hole. Shrinking the picture right away
            // would let the desktop shine through until the repaint arrives. A picture in
            // front has no hole.
            self.closing = true;
            return false;
        }
        self.closing = false;
        let changed = self.placement != wanted;
        self.placement = wanted;
        self.unapplied |= changed;
        changed
    }

    /// Size on screen. A hidden picture is a speck covered by the backdrop, so that it
    /// cannot stick out of a window that shrinks.
    fn surface_size(&self) -> (i32, i32) {
        self.placement.map_or((1, 1), |p| p.size)
    }
}

/// Bars around a video contain-fitted into `target`, as (x, y, width, height).
fn letterbox_bars(target: (u32, u32), video: (u32, u32)) -> [[i32; 4]; 2] {
    let (w, h) = (target.0 as i32, target.1 as i32);
    let container = Bounds::new(
        gpui::Point::default(),
        gpui::size(gpui::px(w as f32), gpui::px(h as f32)),
    );
    let picture = contain_fit(container, video.0 as f32, video.1 as f32);
    let x = picture.origin.x.as_f32().round() as i32;
    let y = picture.origin.y.as_f32().round() as i32;
    if x > 0 {
        [[0, 0, x, h], [w - x, 0, x, h]]
    } else {
        [[0, 0, w, y], [0, h - y, w, y]]
    }
}

// ---------------------------------------------------------------------------
// Wayland
// ---------------------------------------------------------------------------

/// Receives events of our own queue; none of them matters.
struct Events;

impl Dispatch<WlRegistry, GlobalListContents> for Events {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(Events: WlCompositor);
delegate_noop!(Events: WlSubcompositor);
delegate_noop!(Events: WlSubsurface);
delegate_noop!(Events: WlRegion);
delegate_noop!(Events: WpViewporter);
delegate_noop!(Events: WpViewport);
delegate_noop!(Events: ignore WlSurface);

/// The handles below only refer weakly to the connection: once it is dropped, requests on
/// them do nothing.
struct Subsurface {
    surface: WlSurface,
    role: WlSubsurface,
    parent: WlSurface,
    viewport: WpViewport,
}

impl Subsurface {
    /// Creates a surface below `parent` that ignores all input. Also returns whether the
    /// compositor offers `wl_drm`.
    fn new(
        display: *mut c_void,
        parent: *mut c_void,
    ) -> anyhow::Result<(Self, EventQueue<Events>, bool)> {
        // SAFETY: Both pointers come from GPUI's live window. Everything that refers to the
        // display is dropped in `GpuVideo::shutdown`, before GPUI closes it.
        let (backend, parent) = unsafe {
            (
                Backend::from_foreign_display(display.cast()),
                ObjectId::from_ptr(WlSurface::interface(), parent.cast())?,
            )
        };
        let connection = Connection::from_backend(backend);
        let parent = WlSurface::from_id(&connection, parent)?;
        let (globals, queue) = registry_queue_init::<Events>(&connection)?;
        let handle = queue.handle();
        let compositor: WlCompositor = globals.bind(&handle, 1..=4, ())?;
        let subcompositor: WlSubcompositor = globals.bind(&handle, 1..=1, ())?;
        let viewporter: WpViewporter = globals.bind(&handle, 1..=1, ())?;

        let has_wl_drm = globals
            .contents()
            .with_list(|list| list.iter().any(|global| global.interface == "wl_drm"));

        let surface = compositor.create_surface(&handle, ());
        let role = subcompositor.get_subsurface(&surface, &parent, &handle, ());
        role.place_below(&parent);
        // New frames show up without waiting for GPUI's next commit.
        role.set_desync();
        let input = compositor.create_region(&handle, ());
        surface.set_input_region(Some(&input));
        input.destroy();
        let opaque = compositor.create_region(&handle, ());
        opaque.add(0, 0, i32::MAX, i32::MAX);
        surface.set_opaque_region(Some(&opaque));
        opaque.destroy();
        let viewport = viewporter.get_viewport(&surface, &handle, ());
        viewport.set_destination(1, 1);
        viewporter.destroy();
        subcompositor.destroy();
        Ok((
            Self {
                surface,
                role,
                parent,
                viewport,
            },
            queue,
            has_wl_drm,
        ))
    }

    fn destroy(&self) {
        self.viewport.destroy();
        self.role.destroy();
        self.surface.destroy();
    }
}

// ---------------------------------------------------------------------------
// GpuVideo: shared between the UI thread and the mpv render thread
// ---------------------------------------------------------------------------

/// Woken when the picture has to be drawn again; same type as the render loop's signal.
type RedrawSignal = (Mutex<bool>, Condvar);

pub(crate) struct GpuVideo {
    subsurface: Subsurface,
    gl: GlSurface,
    va_display: Option<*mut c_void>,
    gate: Mutex<FrameGate>,
    layout: Mutex<Layout>,
    /// Held while the surface is committed. Owns the connection; `None` after shutdown.
    queue: Mutex<Option<EventQueue<Events>>>,
    redraw: AtomicBool,
    signal: OnceLock<Arc<RedrawSignal>>,
}

// SAFETY: The GL context is only used by the thread that made it current; its users hand
// it over explicitly (setup -> render thread -> teardown). `window` is only used by the
// renderer and in `shutdown`, and a `wl_display` is thread-safe.
unsafe impl Send for GpuVideo {}
unsafe impl Sync for GpuVideo {}

impl GpuVideo {
    /// Creates the output underneath `window`, or `None` if it has to do without.
    pub(crate) fn new(window: &Window) -> Option<Self> {
        let handle = HasWindowHandle::window_handle(window).map(|handle| handle.as_raw());
        if !matches!(handle, Ok(RawWindowHandle::Wayland(_))) || requested_renderer("software") {
            return None;
        }
        Self::create(window)
            .inspect_err(|err| eprintln!("gpu_video: no Wayland output: {err}"))
            .ok()
    }

    fn create(window: &Window) -> anyhow::Result<Self> {
        let window_handle = HasWindowHandle::window_handle(window)?.as_raw();
        let display_handle = HasDisplayHandle::display_handle(window)?.as_raw();
        let (RawWindowHandle::Wayland(parent), RawDisplayHandle::Wayland(display)) =
            (window_handle, display_handle)
        else {
            anyhow::bail!("not a Wayland window");
        };
        // wgpu only reports opaque surfaces for its OpenGL backend, whose driver info is the
        // OpenGL version. The video would be hidden behind the window.
        anyhow::ensure!(
            !window
                .gpu_specs()
                .is_some_and(|gpu| gpu.driver_info.contains("OpenGL")),
            "the window is not transparent"
        );
        let egl = egl().ok_or_else(|| anyhow::anyhow!("no EGL"))?;
        let wl_display = display.display.as_ptr();
        let (subsurface, queue, has_wl_drm) = Subsurface::new(wl_display, parent.surface.as_ptr())?;
        let gl = GlSurface::new(egl, wl_display, &subsurface.surface)
            .inspect_err(|_| subsurface.destroy())?;
        let video = Self {
            subsurface,
            gl,
            va_display: has_wl_drm.then_some(wl_display),
            gate: Mutex::default(),
            layout: Mutex::default(),
            queue: Mutex::new(Some(queue)),
            redraw: AtomicBool::new(false),
            signal: OnceLock::new(),
        };
        // From here on dropping `video` cleans up.
        video.gl.make_current()?;
        let renderer = video.gl.gl.renderer();
        if is_software_gl(&renderer) && !requested_renderer("gpu") {
            anyhow::bail!("{renderer} renders on the CPU");
        }
        // Show a first black frame now, while falling back to software is still possible.
        video.gl.disable_vsync()?;
        video.gl.gl.fill(&[[0, 0, 1, 1]], gpui::rgb(0));
        video.gl.swap()?;
        video.gl.release_current();
        eprintln!("gpu_video: drawing below the Wayland window with {renderer}");
        Ok(video)
    }

    pub(crate) fn proc_address_fn(
        &self,
    ) -> unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void {
        gl_proc_address
    }

    /// The `wl_display`, which mpv needs to import frames decoded by VA-API without a copy.
    /// `None` if the compositor lacks `wl_drm`: libva up to at least 2.20 crashes then. mpv
    /// still decodes on the GPU, but copies the frames.
    pub(crate) fn va_display(&self) -> Option<*mut c_void> {
        self.va_display
    }

    /// Makes the GL context current on this thread. Every `mpv_render_*` call needs that,
    /// and only one thread may hold the context at a time. Returns whether it worked.
    pub(crate) fn make_current(&self) -> bool {
        self.gl
            .make_current()
            .inspect_err(|err| eprintln!("gpu_video: eglMakeCurrent failed: {err}"))
            .is_ok()
    }

    pub(crate) fn release_current(&self) {
        self.gl.release_current();
    }

    /// Whether a frame of the current source is being shown.
    pub(crate) fn has_frame(&self) -> bool {
        lock(&self.gate).has_frame
    }

    /// Forgets the current picture. It stays on the surface, but the backdrop covers it
    /// until there is a new one.
    pub(crate) fn clear(&self) {
        lock(&self.gate).has_frame = false;
    }

    /// Forgets the current picture and ignores frames until [`Self::load_started`] is
    /// called with the returned number.
    pub(crate) fn begin_load(&self) -> u64 {
        lock(&self.gate).begin_load()
    }

    /// mpv shows a frame of this load, so all that follow belong to it.
    pub(crate) fn load_started(&self, load: u64) {
        lock(&self.gate).load_started(load);
    }

    /// Ignores frames until the next [`Self::load_started`], without dropping the picture.
    pub(crate) fn load_ended(&self) {
        lock(&self.gate).close();
    }

    /// Sets the signal that makes the render loop ask [`GpuRenderer::needs_redraw`].
    pub(crate) fn redraw_through(&self, signal: Arc<RedrawSignal>) {
        let _ = self.signal.set(signal);
    }

    /// The output is attached from the start.
    pub(crate) fn attach(&self, _: &Window) -> bool {
        true
    }

    /// Moves the picture to `viewport` (window coordinates from the top left), or hides it.
    /// Called on every repaint of the video layer.
    pub(crate) fn place(self: &Arc<Self>, viewport: Option<VideoViewport>, window: &Window) {
        let wanted = viewport.and_then(|v| Placement::new(&v, window.scale_factor()));
        let mut layout = lock(&self.layout);
        let old = layout.placement;
        if !layout.update(wanted) {
            return;
        }
        // Takes effect with the commit of the repaint that also moves the hole.
        let (x, y) = wanted.map_or((0, 0), |p| p.position);
        self.subsurface.role.set_position(x, y);
        let was_in_front = old.is_some_and(|p| p.in_front);
        if was_in_front != layout.in_front() {
            if old.is_some() && wanted.is_some() {
                // Between player and mini player the size changes a lot. Hold it back until
                // the window's commit, which also applies the position, order and hole.
                self.subsurface.role.set_sync();
                let video = self.clone();
                window.on_next_frame(move |_, _| video.subsurface.role.set_desync());
            }
            if was_in_front {
                self.subsurface.role.place_below(&self.subsurface.parent);
            } else {
                self.subsurface.role.place_above(&self.subsurface.parent);
            }
        }
        // Stretch the picture right away; it is drawn again at the new size below. If the
        // render thread is busy for too long, it applies the size itself.
        if let Some(queue) = lock_briefly(&self.queue)
            && queue.is_some()
        {
            self.apply_size(&mut layout);
            self.subsurface.surface.commit();
        }
        drop(layout);

        let looks = |p: Placement| (p.pixels, p.letterbox);
        if wanted.is_some() && wanted.map(looks) != old.map(looks) {
            self.redraw.store(true, Ordering::Release);
            if let Some(signal) = self.signal.get() {
                *lock(&signal.0) = true;
                signal.1.notify_one();
            }
        }
    }

    /// Needs a commit afterwards.
    fn apply_size(&self, layout: &mut Layout) {
        if std::mem::take(&mut layout.unapplied) {
            let (width, height) = layout.surface_size();
            self.subsurface.viewport.set_destination(width, height);
        }
    }

    /// Presents the finished frame unless it belongs to a source that is being replaced.
    fn show(&self) {
        let load = {
            let gate = lock(&self.gate);
            if !gate.accepts_frames() {
                return;
            }
            gate.requested_load
        };
        // Keeps the locked part short: the UI cannot resize the picture meanwhile.
        self.gl.gl.finish();
        {
            let mut queue = lock(&self.queue);
            let Some(queue) = queue.as_mut() else {
                return;
            };
            self.apply_size(&mut lock(&self.layout));
            if let Err(err) = self.gl.swap() {
                eprintln!("gpu_video: eglSwapBuffers failed: {err}");
                return;
            }
            let _ = queue.dispatch_pending(&mut Events);
        }
        let mut gate = lock(&self.gate);
        if gate.requested_load == load {
            gate.has_frame = true;
        }
    }

    /// Removes the output from the window and lets go of the Wayland connection. Must happen
    /// before GPUI closes it, after the last use of the GL context.
    pub(crate) fn shutdown(&self) {
        let Some(queue) = lock(&self.queue).take() else {
            return;
        };
        self.gl.destroy();
        self.subsurface.destroy();
        let _ = queue.flush();
    }
}

impl Drop for GpuVideo {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// For the UI thread, which may skip a refresh but must not hang with the compositor.
fn lock_briefly<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    const STEP: Duration = Duration::from_micros(200);
    for _ in 0..25 {
        if let Ok(guard) = mutex.try_lock() {
            return Some(guard);
        }
        std::thread::sleep(STEP);
    }
    None
}

// ---------------------------------------------------------------------------
// GpuRenderer: owned by the mpv render thread
// ---------------------------------------------------------------------------

pub(crate) struct GpuRenderer {
    video: Arc<GpuVideo>,
    size: (u32, u32),
}

impl GpuRenderer {
    /// Takes over the GL context on the calling thread until dropped.
    pub(crate) fn new(video: Arc<GpuVideo>) -> Self {
        video.make_current();
        Self {
            video,
            size: (0, 0),
        }
    }

    /// Whether the current frame has to be drawn again although mpv has no new one, because
    /// the viewport changed.
    pub(crate) fn needs_redraw(&self) -> bool {
        self.video.redraw.load(Ordering::Acquire) && self.video.has_frame()
    }

    /// Lets `draw(framebuffer, width, height)` render one frame and shows it.
    /// Returns whether a frame was drawn.
    pub(crate) fn render(
        &mut self,
        video_size: (u32, u32),
        draw: impl FnOnce(u32, u32, u32) -> bool,
    ) -> bool {
        self.video.redraw.store(false, Ordering::Release);
        let placement = lock(&self.video.layout).placement;
        let size = match placement {
            Some(placement) => placement.pixels,
            // Not on screen yet: keep the size it had there last.
            None if self.size != (0, 0) => self.size,
            None => target_size(video_size.0, video_size.1),
        };
        if self.size != size {
            self.video.gl.resize(size);
            self.size = size;
        }
        if !draw(0, size.0, size.1) {
            return false;
        }
        if let Some(placement) = placement {
            let bars = letterbox_bars(size, video_size);
            self.video.gl.gl.fill(&bars, placement.letterbox);
        }
        self.video.show();
        true
    }
}

impl Drop for GpuRenderer {
    fn drop(&mut self) {
        self.video.release_current();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    fn viewport(x: f32, y: f32, w: f32, h: f32) -> VideoViewport {
        VideoViewport {
            bounds: Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
            letterbox: gpui::rgb(0),
            corner_radius: px(0.0),
            in_front: false,
        }
    }

    #[test]
    fn placement_covers_fractional_viewports() {
        let placement = Placement::new(&viewport(10.5, 20.0, 100.0, 50.25), 1.5).unwrap();
        assert_eq!(placement.position, (10, 20));
        assert_eq!(placement.size, (101, 51));
        assert_eq!(placement.pixels, (152, 77));
    }

    #[test]
    fn empty_viewports_have_no_placement() {
        assert_eq!(Placement::new(&viewport(5.0, 5.0, 0.0, 10.0), 1.0), None);
    }

    #[test]
    fn hidden_picture_shrinks_only_after_the_hole_is_closed() {
        let shown = Placement::new(&viewport(0.0, 0.0, 100.0, 50.0), 1.0);
        let mut layout = Layout::default();
        assert!(layout.update(shown));
        assert!(!layout.update(shown));
        assert!(!layout.update(None));
        assert_eq!(layout.surface_size(), (100, 50));
        assert!(layout.update(None));
        assert_eq!(layout.surface_size(), (1, 1));
        assert!(!layout.update(None));
    }

    #[test]
    fn picture_in_front_shrinks_right_away() {
        let mut mini = viewport(0.0, 0.0, 100.0, 50.0);
        mini.in_front = true;
        let mut layout = Layout::default();
        assert!(layout.update(Placement::new(&mini, 1.0)));
        assert!(layout.in_front());
        assert!(layout.update(None));
        assert_eq!(layout.surface_size(), (1, 1));
        assert!(!layout.in_front());
    }

    #[test]
    fn reopening_at_the_same_place_changes_nothing() {
        let shown = Placement::new(&viewport(0.0, 0.0, 100.0, 50.0), 1.0);
        let mut layout = Layout::default();
        layout.update(shown);
        layout.update(None);
        assert!(!layout.update(shown));
        assert!(!layout.update(None));
        assert_eq!(layout.surface_size(), (100, 50));
    }

    #[test]
    fn bars_surround_the_fitted_picture() {
        assert_eq!(
            letterbox_bars((400, 400), (1600, 900)),
            [[0, 0, 400, 88], [0, 312, 400, 88]]
        );
        assert_eq!(
            letterbox_bars((1000, 500), (500, 500)),
            [[0, 0, 250, 500], [750, 0, 250, 500]]
        );
        let empty = letterbox_bars((1920, 1080), (1920, 1080));
        assert!(empty.iter().all(|[_, _, w, h]| *w == 0 || *h == 0));
    }
}
