//! "Lock player size to video": sizes the main window to the playing video's aspect ratio
//! and keeps that ratio while the user resizes it. GPUI has no aspect-ratio API, so this
//! talks to the native window. Implemented for macOS; a no-op elsewhere.

use gpui::Window;

/// Width/height range a window may be locked to; extreme videos fall back to these.
const MIN_ASPECT: f32 = 0.4;
const MAX_ASPECT: f32 = 2.5;

/// Clamps a video's width/height ratio to a window shape that stays usable.
pub(crate) fn clamp_aspect(aspect: f32) -> f32 {
    aspect.clamp(MIN_ASPECT, MAX_ASPECT)
}

/// The app's native window, fetched inside a GPUI update and used after it.
///
/// Resizing must happen outside any GPUI update: AppKit reports the new size to GPUI
/// synchronously while resizing, and GPUI drops that report while the app is borrowed,
/// so the layout would keep the old size. Hence: fetch the handle with [`native`] inside
/// `cx.update`, then call the methods after the update has returned.
pub(crate) struct NativeWindow {
    #[cfg(target_os = "macos")]
    inner: objc2::rc::Retained<objc2_app_kit::NSWindow>,
}

/// The native window behind `window`, if this platform supports it.
pub(crate) fn native(window: &Window) -> Option<NativeWindow> {
    #[cfg(target_os = "macos")]
    return macos::ns_window(window).map(|inner| NativeWindow { inner });
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        None
    }
}

impl NativeWindow {
    /// Locks the window to `aspect` (width / height): resizes it around its current
    /// center, keeping the height where the screen allows, and makes drag-resizing keep
    /// the ratio. `None` releases the lock without resizing.
    pub(crate) fn lock_aspect(&self, aspect: Option<f32>) {
        #[cfg(target_os = "macos")]
        macos::lock_aspect(&self.inner, aspect);
        #[cfg(not(target_os = "macos"))]
        let _ = aspect;
    }

    /// Fades the title bar buttons (close, minimize, zoom) with the player controls, so an
    /// idle video shows nothing but the picture. 1.0 = fully visible.
    pub(crate) fn set_buttons_opacity(&self, opacity: f32) {
        #[cfg(target_os = "macos")]
        macos::set_buttons_opacity(&self.inner, opacity);
        #[cfg(not(target_os = "macos"))]
        let _ = opacity;
    }
}

/// Whether this platform supports the lock (the setting is hidden elsewhere).
pub(crate) const SUPPORTED: bool = cfg!(target_os = "macos");

#[cfg(target_os = "macos")]
mod macos {
    use gpui::Window;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSView, NSWindow, NSWindowButton};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    pub(super) fn ns_window(window: &Window) -> Option<Retained<NSWindow>> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        // SAFETY: GPUI's AppKit handle points at the window's live content NSView, and
        // this runs on the main thread (called from the app's foreground tasks).
        let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
        view.window()
    }

    pub(super) fn set_buttons_opacity(ns_window: &NSWindow, opacity: f32) {
        let opacity = f64::from(opacity.clamp(0.0, 1.0));
        for kind in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(button) = ns_window.standardWindowButton(kind) {
                button.setAlphaValue(opacity);
                // Invisible buttons must not catch clicks meant for the video.
                button.setHidden(opacity <= 0.01);
            }
        }
    }

    pub(super) fn lock_aspect(ns_window: &NSWindow, aspect: Option<f32>) {
        let Some(aspect) = aspect.filter(|a| a.is_finite() && *a > 0.0) else {
            // Setting resize increments replaces any content aspect ratio.
            ns_window.setContentResizeIncrements(NSSize::new(1.0, 1.0));
            return;
        };
        let aspect = f64::from(super::clamp_aspect(aspect));

        let content = ns_window.contentRectForFrameRect(ns_window.frame());
        let center = NSPoint::new(
            content.origin.x + content.size.width / 2.0,
            content.origin.y + content.size.height / 2.0,
        );
        // Keep the height (screens are wide, height is the binding side) and derive the
        // width; shrink both if that does not fit the usable screen area.
        let mut size = NSSize::new(content.size.height * aspect, content.size.height);
        if let Some(screen) = ns_window.screen() {
            let visible = screen.visibleFrame();
            let scale = (visible.size.width / size.width)
                .min(visible.size.height / size.height)
                .min(1.0);
            size = NSSize::new(size.width * scale, size.height * scale);
        }
        let mut target = NSRect::new(
            NSPoint::new(center.x - size.width / 2.0, center.y - size.height / 2.0),
            size,
        );
        if let Some(screen) = ns_window.screen() {
            let visible = screen.visibleFrame();
            let max_x = visible.origin.x + visible.size.width - target.size.width;
            let max_y = visible.origin.y + visible.size.height - target.size.height;
            target.origin.x = target
                .origin
                .x
                .clamp(visible.origin.x, max_x.max(visible.origin.x));
            target.origin.y = target
                .origin
                .y
                .clamp(visible.origin.y, max_y.max(visible.origin.y));
        }

        ns_window.setContentAspectRatio(NSSize::new(aspect, 1.0));
        let frame = ns_window.frameRectForContentRect(target);
        ns_window.setFrame_display_animate(frame, true, true);
    }
}
