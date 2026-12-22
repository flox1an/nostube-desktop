//! Prototype: GPU video output for macOS.
//!
//! libmpv renders with OpenGL into IOSurface-backed framebuffers, so frames decoded by
//! VideoToolbox never pass through main memory. The finished surface becomes the contents
//! of a `CALayer` directly on the render thread. That layer sits in a GPUI [`NativeView`]
//! beneath the app, so a new video frame needs neither the main thread nor a GPUI redraw.
//!
//! On Linux and Windows the output sits underneath the whole window instead (an
//! "underlay"): GPUI has no native views there, so the window is transparent and
//! `video_layer` leaves a hole in the backdrop where the picture shows through.
//!
//! `NOSTUBE_VIDEO_RENDERER=software` selects the software renderer instead. Platforms
//! without GPU output always use it: there `GpuVideo` is uninhabited.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::{GpuRenderer, GpuVideo};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::{GpuRenderer, GpuVideo, is_expected};

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[path = "gpu_video/unsupported.rs"]
mod windows;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) use windows::{GpuRenderer, GpuVideo};

/// Whether the output can only be created for an existing window. The player, which needs
/// the output, is then created along with the window instead of before it.
pub(crate) const NEEDS_WINDOW: bool = cfg!(target_os = "linux");

#[cfg(not(target_os = "linux"))]
pub(crate) fn is_expected() -> bool {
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
/// source keeps rendering until mpv has switched, and its frames must not appear as the
/// first picture of the new one.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
#[derive(Default)]
struct FrameGate {
    requested_load: u64,
    started_load: u64,
    has_frame: bool,
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
impl FrameGate {
    /// Rejects frames until this load has started; returns its number.
    fn begin_load(&mut self) -> u64 {
        self.requested_load += 1;
        self.has_frame = false;
        self.requested_load
    }

    fn load_started(&mut self, load: u64) {
        self.started_load = load;
    }

    fn accepts_frames(&self) -> bool {
        self.started_load == self.requested_load
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_rejects_frames_until_the_newest_load_has_started() {
        let mut gate = FrameGate::default();
        assert!(gate.accepts_frames());
        let first = gate.begin_load();
        assert!(!gate.accepts_frames());
        let second = gate.begin_load();
        gate.load_started(first);
        assert!(!gate.accepts_frames());
        gate.load_started(second);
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
}
