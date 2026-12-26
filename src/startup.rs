//! Problems that keep the window from opening.
//!
//! Started from a menu the app has no terminal, so an error on stderr alone would look as if
//! nothing had happened. These errors are shown on the desktop as well.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::i18n::{Language, tf, tr};

static LANGUAGE: OnceLock<Language> = OnceLock::new();
static WINDOW_OPEN: AtomicBool = AtomicBool::new(false);

/// Dependencies bring two TLS implementations along, and without a choice every connection
/// panics. Has to run before the first one.
pub(crate) fn choose_tls() {
    // An error means that the choice was already made.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// Messages are in English until the settings are loaded.
pub(crate) fn set_language(language: Language) {
    let _ = LANGUAGE.set(language);
}

/// From now on the window itself can show problems.
pub(crate) fn window_opened() {
    WINDOW_OPEN.store(true, Ordering::Relaxed);
}

/// Shows the text for `key`, followed by the technical `detail`, and ends the app.
pub(crate) fn fail(key: &str, detail: &str) -> ! {
    let language = LANGUAGE.get().copied().unwrap_or(Language::En);
    let text = with_detail(tr(language, key), detail);
    eprintln!("{text}");
    show(&text);
    std::process::exit(1);
}

/// Shows a panic that ends the app before there is a window. Other threads may panic without
/// taking the app down.
pub(crate) fn report_panic(message: &str) {
    if WINDOW_OPEN.load(Ordering::Relaxed) || std::thread::current().name() != Some("main") {
        return;
    }
    let language = LANGUAGE.get().copied().unwrap_or(Language::En);
    show(&tf(language, "startup.crashed", &[message]));
}

fn with_detail(text: &str, detail: &str) -> String {
    if detail.is_empty() {
        text.to_string()
    } else {
        format!("{text}\n\n{detail}")
    }
}

#[cfg(target_os = "linux")]
fn show(text: &str) {
    use std::time::Duration;

    // On a thread of its own, as a broken session bus must not keep the app from ending.
    let (done, finished) = std::sync::mpsc::channel();
    let body = escape_markup(text);
    let thread = std::thread::Builder::new().name("startup-error".into());
    let started = thread.spawn(move || {
        if let Err(err) = notify(crate::APP_NAME, &body, true) {
            eprintln!("[startup] cannot show a notification: {err}");
        }
        let _ = done.send(());
    });
    if started.is_ok() {
        let _ = finished.recv_timeout(Duration::from_secs(3));
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn notify(title: &str, body: &str, critical: bool) -> zbus::Result<()> {
    use std::collections::HashMap;
    use zbus::zvariant::Value;

    const SERVICE: &str = "org.freedesktop.Notifications";
    let connection = zbus::blocking::connection::Builder::session()?
        .method_timeout(std::time::Duration::from_secs(2))
        .build()?;
    let urgency = if critical { 2u8 } else { 1 };
    let hints = HashMap::from([("urgency", Value::from(urgency))]);
    let no_actions: [&str; 0] = [];
    connection.call_method(
        Some(SERVICE),
        "/org/freedesktop/Notifications",
        Some(SERVICE),
        "Notify",
        // The last value leaves it to the desktop how long this stays.
        &(
            crate::APP_NAME,
            0u32,
            crate::APP_NAME,
            title,
            body,
            no_actions,
            hints,
            -1i32,
        ),
    )?;
    Ok(())
}

/// Notification servers may read the text as markup.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(target_os = "windows")]
fn show(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide(crate::APP_NAME));
    // SAFETY: Both strings end with a NUL and outlive the call; no owner window is needed.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        )
    };
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn show(_: &str) {}

/// X11 instead of a Wayland compositor that does not answer; `None` to leave the choice to
/// GPUI. GPUI only looks at the variables and panics if it cannot connect, for example when
/// `WAYLAND_DISPLAY` is left over from another session.
#[cfg(target_os = "linux")]
pub(crate) fn x11_fallback() -> Option<gpui::WindowingRequest> {
    // An inherited connection takes precedence over the variable, and can only be used once.
    if std::env::var_os("WAYLAND_SOCKET").is_some() {
        return None;
    }
    let environment = without_dead_wayland(gpui::GraphicalEnvironment::detect(), |socket| {
        std::os::unix::net::UnixStream::connect(socket).is_ok()
    })?;
    eprintln!("[startup] the Wayland compositor does not answer, using X11");
    Some(gpui::WindowingRequest::Windowed(environment))
}

#[cfg(target_os = "linux")]
fn without_dead_wayland(
    mut environment: gpui::GraphicalEnvironment,
    answers: impl FnOnce(&std::path::Path) -> bool,
) -> Option<gpui::GraphicalEnvironment> {
    let set = |value: &Option<std::ffi::OsString>| value.clone().filter(|v| !v.is_empty());
    set(&environment.x11_display)?;
    let display = std::path::PathBuf::from(set(&environment.wayland_display)?);
    let socket = if display.is_absolute() {
        Some(display)
    } else {
        set(&environment.xdg_runtime_dir).map(|dir| std::path::PathBuf::from(dir).join(display))
    };
    if socket.is_some_and(|socket| answers(&socket)) {
        return None;
    }
    environment.wayland_display = None;
    Some(environment)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls_connections_can_be_set_up() {
        super::choose_tls();

        assert!(rustls::crypto::CryptoProvider::get_default().is_some());
    }

    #[test]
    fn details_follow_the_message() {
        assert_eq!(with_detail("Text", ""), "Text");
        assert_eq!(with_detail("Text", "why"), "Text\n\nwhy");
    }

    #[test]
    fn markup_is_shown_literally() {
        assert_eq!(escape_markup("a <b> & c"), "a &lt;b&gt; &amp; c");
    }

    #[cfg(target_os = "linux")]
    mod display {
        use super::*;
        use std::path::Path;

        fn environment(wayland: &str, x11: &str, runtime_dir: &str) -> gpui::GraphicalEnvironment {
            gpui::GraphicalEnvironment {
                wayland_display: Some(wayland.into()),
                x11_display: Some(x11.into()),
                xdg_runtime_dir: Some(runtime_dir.into()),
                ..Default::default()
            }
        }

        #[test]
        fn a_running_compositor_is_used() {
            let answers = |socket: &Path| {
                assert_eq!(socket, Path::new("/run/user/1/wayland-1"));
                true
            };
            let env = environment("wayland-1", ":0", "/run/user/1");
            assert!(without_dead_wayland(env, answers).is_none());
        }

        #[test]
        fn x11_replaces_a_dead_compositor() {
            for env in [
                environment("wayland-1", ":0", "/run/user/1"),
                environment("/tmp/wayland", ":0", ""),
                environment("wayland-1", ":0", ""),
            ] {
                let env = without_dead_wayland(env, |_| false).unwrap();
                assert_eq!(env.wayland_display, None);
                assert_eq!(env.x11_display, Some(":0".into()));
            }
        }

        #[test]
        fn nothing_changes_without_an_alternative() {
            let ignored = |_: &Path| -> bool { panic!("nothing to ask") };
            assert!(without_dead_wayland(environment("wayland-1", "", "/run"), ignored).is_none());
            assert!(without_dead_wayland(environment("", ":0", "/run"), ignored).is_none());
        }
    }
}
