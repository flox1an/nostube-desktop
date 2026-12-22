//! Wayland's own way to keep the screen on: an inhibitor on the window's surface, which
//! counts while the compositor shows that surface.

use gpui::Window;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::idle_inhibit::zv1::client::{
    zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
};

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
delegate_noop!(Events: ZwpIdleInhibitManagerV1);
delegate_noop!(Events: ZwpIdleInhibitorV1);

/// Lives on GPUI's connection and has to be dropped before that closes.
pub(super) struct IdleInhibitor {
    manager: ZwpIdleInhibitManagerV1,
    surface: WlSurface,
    active: Option<ZwpIdleInhibitorV1>,
    queue: EventQueue<Events>,
}

impl IdleInhibitor {
    /// `None` on X11 and with compositors that lack the protocol, such as GNOME's.
    pub(super) fn new(window: &Window) -> Option<Self> {
        let surface = HasWindowHandle::window_handle(window).ok()?.as_raw();
        let display = HasDisplayHandle::display_handle(window).ok()?.as_raw();
        let (RawWindowHandle::Wayland(surface), RawDisplayHandle::Wayland(display)) =
            (surface, display)
        else {
            return None;
        };
        // SAFETY: Both pointers come from GPUI's live window. Everything that refers to the
        // display is dropped when the app quits, before GPUI closes it.
        let (backend, surface) = unsafe {
            (
                Backend::from_foreign_display(display.display.as_ptr().cast()),
                ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()).ok()?,
            )
        };
        let connection = Connection::from_backend(backend);
        let surface = WlSurface::from_id(&connection, surface).ok()?;
        let (globals, queue) = registry_queue_init::<Events>(&connection).ok()?;
        let manager = globals.bind(&queue.handle(), 1..=1, ()).ok()?;
        Some(Self {
            manager,
            surface,
            active: None,
            queue,
        })
    }

    pub(super) fn set(&mut self, hold: bool) {
        if let Some(inhibitor) = self.active.take_if(|_| !hold) {
            inhibitor.destroy();
        } else if hold && self.active.is_none() {
            let handle = self.queue.handle();
            self.active = Some(self.manager.create_inhibitor(&self.surface, &handle, ()));
        }
        let _ = self.queue.dispatch_pending(&mut Events);
        let _ = self.queue.flush();
    }
}

impl Drop for IdleInhibitor {
    fn drop(&mut self) {
        self.set(false);
        self.manager.destroy();
        let _ = self.queue.flush();
    }
}
