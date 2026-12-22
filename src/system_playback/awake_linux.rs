use std::sync::mpsc;
use std::time::Duration;

use gpui::Window;
use zbus::blocking::{Connection, connection};

use super::wayland_idle::IdleInhibitor;

const SERVICE: &str = "org.freedesktop.ScreenSaver";
const PATH: &str = "/org/freedesktop/ScreenSaver";

/// Keeps the screen on in both ways Linux desktops know, since none knows only the same one:
/// - `zwp_idle_inhibit_manager_v1` reaches the compositor itself and with it every idle
///   daemon built on `ext-idle-notify` (hypridle, swayidle).
/// - `org.freedesktop.ScreenSaver` is what GNOME, KDE and most X11 desktops answer to;
///   hypridle offers it too.
pub(crate) struct ScreenAwake {
    held: bool,
    wayland: Option<IdleInhibitor>,
    /// To the D-Bus thread, started with the first video.
    bus: Option<mpsc::Sender<bool>>,
}

impl ScreenAwake {
    pub(crate) fn new(window: &Window) -> Self {
        Self {
            held: false,
            wayland: IdleInhibitor::new(window),
            bus: None,
        }
    }

    pub(crate) fn set(&mut self, hold: bool) {
        if self.held == hold {
            return;
        }
        self.held = hold;
        if let Some(wayland) = &mut self.wayland {
            wayland.set(hold);
        }
        let bus = self.bus.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let thread = std::thread::Builder::new().name("screen-awake".into());
            if let Err(err) = thread.spawn(move || serve(rx)) {
                eprintln!("[awake] no D-Bus thread: {err}");
            }
            tx
        });
        let _ = bus.send(hold);
    }
}

impl Drop for ScreenAwake {
    fn drop(&mut self) {
        self.set(false);
    }
}

/// Follows the requests until the sender is gone. Without the service nothing happens,
/// apart from one line on stderr.
fn serve(requests: mpsc::Receiver<bool>) {
    let mut inhibitor = Inhibitor::default();
    let mut logged = false;
    while let Ok(mut hold) = requests.recv() {
        // Only the newest request counts if the bus was slow.
        while let Ok(newer) = requests.try_recv() {
            hold = newer;
        }
        if let Err(err) = inhibitor.set(hold)
            && !std::mem::replace(&mut logged, true)
        {
            eprintln!("[awake] {SERVICE} is not available: {err}");
        }
    }
}

#[derive(Default)]
struct Inhibitor {
    /// The service forgets the inhibitor when this connection closes.
    connection: Option<Connection>,
    cookie: Option<u32>,
}

impl Inhibitor {
    fn set(&mut self, hold: bool) -> zbus::Result<()> {
        if !hold {
            let (Some(connection), Some(cookie)) = (&self.connection, self.cookie.take()) else {
                return Ok(());
            };
            let released =
                connection.call_method(Some(SERVICE), PATH, Some(SERVICE), "UnInhibit", &cookie);
            if released.is_err() {
                self.connection = None;
            }
            released?;
        } else if self.cookie.is_none() {
            let connection = match self.connection.take() {
                Some(connection) => connection,
                None => connection::Builder::session()?
                    .method_timeout(Duration::from_secs(5))
                    .build()?,
            };
            let connection = self.connection.insert(connection);
            let body = (crate::APP_NAME, super::AWAKE_REASON);
            let reply =
                connection.call_method(Some(SERVICE), PATH, Some(SERVICE), "Inhibit", &body)?;
            self.cookie = Some(reply.body().deserialize()?);
        }
        Ok(())
    }
}
