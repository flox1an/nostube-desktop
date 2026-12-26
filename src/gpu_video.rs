//! GPU video output for macOS, Linux and Windows.
//!
//! On macOS libmpv renders with OpenGL into IOSurface-backed framebuffers, so frames decoded by
//! VideoToolbox never pass through main memory. The finished surface becomes the contents
//! of a `CALayer` directly on the render thread. That layer sits in a GPUI [`NativeView`]
//! beneath the app, so a new video frame needs neither the main thread nor a GPUI redraw.
//!
//! On Linux and Windows the output sits underneath the whole window instead (an
//! "underlay"): GPUI has no native views there, so the window is transparent and
//! `video_layer` leaves a hole in the backdrop where the picture shows through.
//!
//! On Windows mpv draws into a child window by itself (see `windows`), without a libmpv
//! render context for the GPU.
//!
//! `NOSTUBE_VIDEO_RENDERER=software` selects the software renderer instead.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::{GpuRenderer, GpuVideo, set_background};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::{GpuRenderer, GpuVideo, is_expected};

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub(crate) use windows::{GpuRenderer, GpuVideo, Output};

/// Whether mpv opens its own GPU output instead of drawing through a render context.
pub(crate) const MPV_OWNS_OUTPUT: bool = cfg!(target_os = "windows");

/// Whether the output can only be created for an existing window. The player, which needs
/// the output, is then created along with the window instead of before it.
pub(crate) const NEEDS_WINDOW: bool = cfg!(target_os = "linux");

#[cfg(not(target_os = "linux"))]
pub(crate) fn is_expected(_compositor: &str) -> bool {
    false
}

/// Creates the output, or `None` if frames have to be rendered in software.
pub(crate) fn create(_window: Option<&gpui::Window>) -> Option<GpuVideo> {
    #[cfg(target_os = "linux")]
    return GpuVideo::new(_window?);
    #[cfg(not(target_os = "linux"))]
    GpuVideo::new()
}

/// Longest side of the render target. Larger videos are scaled down by mpv.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
const MAX_SIDE: u32 = 3840;

/// Render target for a video of the given (already oriented) size: the native size,
/// scaled down to fit [`MAX_SIDE`], or 1280x720 while the size is still unknown.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn target_size(width: u32, height: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (1280, 720);
    }
    let longest = width.max(height);
    if longest <= MAX_SIDE {
        return (width, height);
    }
    let scale =
        |side: u32| ((u64::from(side) * u64::from(MAX_SIDE) / u64::from(longest)) as u32).max(1);
    (scale(width), scale(height))
}

/// Decides whether a finished frame may be shown. Loading is asynchronous: the previous
/// source keeps rendering until mpv shows the new one, and its frames must not appear as the
/// first picture of the new one or behind an error.
#[derive(Default)]
pub(crate) struct FrameGate {
    requested_load: u64,
    started_load: Option<u64>,
    has_frame: bool,
}

impl FrameGate {
    /// Rejects frames until this load has started; returns its number.
    pub(crate) fn begin_load(&mut self) -> u64 {
        self.requested_load += 1;
        self.has_frame = false;
        self.requested_load
    }

    pub(crate) fn load_started(&mut self, load: u64) {
        self.started_load = Some(load);
    }

    /// Rejects frames until a load starts, after an error or while trying another source.
    pub(crate) fn close(&mut self) {
        self.started_load = None;
    }

    pub(crate) fn accepts_frames(&self) -> bool {
        self.started_load == Some(self.requested_load)
    }
}

/// Physical pixels (left, top, width, height) that cover logical `bounds` completely.
/// Rounding outwards avoids transparent seams; the backdrop hides the excess.
#[cfg(any(target_os = "windows", test))]
fn covering_pixels(bounds: gpui::Bounds<gpui::Pixels>, scale: f32) -> (i32, i32, i32, i32) {
    // Tolerates float noise, so that whole pixels stay whole.
    let down = |v: gpui::Pixels| (v.as_f32() * scale + 0.01).floor() as i32;
    let up = |v: gpui::Pixels| (v.as_f32() * scale - 0.01).ceil() as i32;
    let (left, top) = (down(bounds.left()), down(bounds.top()));
    let (right, bottom) = (up(bounds.right()), up(bounds.bottom()));
    (left, top, (right - left).max(0), (bottom - top).max(0))
}

/// `color` in the notation of mpv's colour options.
#[cfg(any(target_os = "windows", test))]
fn mpv_color(color: gpui::Rgba) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02X}{:02X}{:02X}",
        byte(color.r),
        byte(color.g),
        byte(color.b)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_rejects_frames_until_the_newest_load_has_started() {
        let mut gate = FrameGate::default();
        assert!(!gate.accepts_frames());
        let first = gate.begin_load();
        assert!(!gate.accepts_frames());
        let second = gate.begin_load();
        gate.load_started(first);
        assert!(!gate.accepts_frames());
        gate.load_started(second);
        assert!(gate.accepts_frames());
    }

    #[test]
    fn closed_gate_reopens_for_another_source_of_the_same_load() {
        let mut gate = FrameGate::default();
        let load = gate.begin_load();
        gate.load_started(load);
        gate.close();
        assert!(!gate.accepts_frames());
        gate.load_started(load);
        assert!(gate.accepts_frames());
    }

    #[test]
    fn gate_forgets_the_previous_frame_when_loading() {
        let mut gate = FrameGate {
            has_frame: true,
            ..Default::default()
        };
        gate.begin_load();
        assert!(!gate.has_frame);
    }

    #[test]
    fn target_keeps_native_size_and_falls_back_when_unknown() {
        assert_eq!(target_size(1920, 1080), (1920, 1080));
        assert_eq!(target_size(1080, 1920), (1080, 1920));
        assert_eq!(target_size(0, 1080), (1280, 720));
    }

    #[test]
    fn oversized_target_is_scaled_down_with_its_aspect_ratio() {
        assert_eq!(target_size(7680, 4320), (3840, 2160));
        assert_eq!(target_size(100_000, 2), (3840, 1));
    }

    #[test]
    fn window_covers_fractional_bounds() {
        let bounds = |x, y, w, h| {
            gpui::Bounds::new(
                gpui::point(gpui::px(x), gpui::px(y)),
                gpui::size(gpui::px(w), gpui::px(h)),
            )
        };
        assert_eq!(
            covering_pixels(bounds(10.0, 20.0, 300.0, 200.0), 1.0),
            (10, 20, 300, 200)
        );
        assert_eq!(
            covering_pixels(bounds(10.0, 20.0, 300.0, 200.0), 1.25),
            (12, 25, 376, 250)
        );
        assert_eq!(
            covering_pixels(bounds(0.5, 0.5, 1.0, 0.0), 1.0),
            (0, 0, 2, 1)
        );
    }

    #[test]
    fn colors_are_written_in_hex() {
        assert_eq!(mpv_color(gpui::rgb(0x07070b)), "#07070B");
        assert_eq!(mpv_color(gpui::rgb(0xffffff)), "#FFFFFF");
    }
}
