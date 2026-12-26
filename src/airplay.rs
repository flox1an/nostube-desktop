//! Plays a video on an AirPlay device. The system does all of it: it lists the devices, and
//! its player sends the video there. Other systems than macOS have nothing like it.

/// The first address that the player of the system can open, as a URL. Unlike a Chromecast,
/// it can send files of this computer as well.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn playable(urls: &[String]) -> Option<String> {
    urls.iter().find_map(|raw| {
        let url = if std::path::Path::new(raw).is_absolute() {
            url::Url::from_file_path(raw).ok()?
        } else {
            url::Url::parse(raw).ok()?
        };
        // The system refuses connections without encryption.
        if !matches!(url.scheme(), "https" | "file") {
            return None;
        }
        let path = url.path().to_ascii_lowercase();
        let name = path.rsplit('/').next().unwrap_or_default();
        match name.rsplit_once('.').map(|(_, ext)| ext) {
            Some("mp4" | "m4v" | "mov" | "m3u8") => Some(url.to_string()),
            None if url.scheme() == "https" => Some(url.to_string()),
            _ => None,
        }
    })
}

#[cfg(not(any(target_os = "macos", test)))]
pub(crate) fn playable(_urls: &[String]) -> Option<String> {
    None
}

/// What changed since the last look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) enum Change {
    None,
    /// The device has taken over.
    Connected,
    /// The device is gone. The video has stopped.
    Lost,
}

#[cfg(target_os = "macos")]
pub(crate) use macos::AirPlay;
#[cfg(not(target_os = "macos"))]
pub(crate) use other::AirPlay;

#[cfg(target_os = "macos")]
mod macos {
    use super::Change;
    use crate::cast::{CastMedia, Command, Phase, Status};
    use crate::gpu_video::set_background;
    use gpui::{App, NativeView, Window};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, ProtocolObject};
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_app_kit::NSColor;
    use objc2_av_foundation::{
        AVPlayer, AVPlayerItem, AVPlayerItemStatus, AVPlayerTimeControlStatus,
    };
    use objc2_av_kit::{
        AVRoutePickerView, AVRoutePickerViewButtonState, AVRoutePickerViewDelegate,
    };
    use objc2_core_media::CMTime;
    use objc2_foundation::{NSObject, NSObjectProtocol, NSString, NSURL};
    use std::cell::Cell;
    use std::ptr::NonNull;
    use std::time::{Duration, Instant};

    /// Turning a TV on takes a while.
    const CONNECT_TIME: Duration = Duration::from_secs(20);
    /// Between two parts of a video the connection may seem to be gone.
    const GONE_AFTER: Duration = Duration::from_secs(4);
    const TIMESCALE: i32 = 600;

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this has no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = Cell<bool>]
        struct Chosen;

        unsafe impl NSObjectProtocol for Chosen {}

        unsafe impl AVRoutePickerViewDelegate for Chosen {
            #[unsafe(method(routePickerViewDidEndPresentingRoutes:))]
            fn did_end(&self, _picker: &AVRoutePickerView) {
                self.ivars().set(true);
            }
        }
    );

    pub(crate) struct AirPlay {
        player: Retained<AVPlayer>,
        item: Retained<AVPlayerItem>,
        picker: Retained<AVRoutePickerView>,
        /// The list of devices was closed. The picker does not keep it alive.
        chosen: Retained<Chosen>,
        view: NativeView,
        pub(crate) media: CastMedia,
        connecting: Option<Instant>,
        connected: bool,
        gone: Option<Instant>,
        lost: bool,
    }

    impl AirPlay {
        /// Loads the video, but plays nothing yet.
        pub(crate) fn new(media: CastMedia, window: &mut Window, cx: &mut App) -> Option<Self> {
            let mtm = MainThreadMarker::new()?;
            let url = NSURL::URLWithString(&NSString::from_str(&media.url))?;
            let chosen = Chosen::alloc(mtm).set_ivars(Cell::new(false));
            // SAFETY: These are ordinary calls on live objects, on the main thread. The view
            // is new and in no hierarchy; GPUI retains it.
            unsafe {
                let chosen: Retained<Chosen> = msg_send![super(chosen), init];
                let item = AVPlayerItem::playerItemWithURL(&url, mtm);
                let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
                player.setAllowsExternalPlayback(true);
                let picker = AVRoutePickerView::new(mtm);
                picker.setRoutePickerButtonBordered(false);
                let white = NSColor::whiteColor();
                picker.setRoutePickerButtonColor_forState(
                    Some(&white),
                    AVRoutePickerViewButtonState::Normal,
                );
                // It lies beneath the window, where the video would show through.
                let _: () = msg_send![&*picker, setWantsLayer: true];
                let layer: Option<Retained<AnyObject>> = msg_send![&*picker, layer];
                if let Some(layer) = layer {
                    set_background(&layer, gpui::rgb(crate::BG_BUTTON));
                }
                picker.setPlayer(Some(&player));
                picker.setDelegate(Some(ProtocolObject::from_ref(&*chosen)));
                let view = NativeView::new(NonNull::from(&*picker).cast(), window, cx)
                    .inspect_err(|err| eprintln!("[airplay] cannot show the devices: {err}"))
                    .ok()?;
                Some(Self {
                    player,
                    item,
                    picker,
                    chosen,
                    view,
                    media,
                    connecting: None,
                    connected: false,
                    gone: None,
                    lost: false,
                })
            }
        }

        /// The button of the system that lists the devices.
        pub(crate) fn picker(&self) -> NativeView {
            self.view.clone()
        }

        pub(crate) fn is_connecting(&self) -> bool {
            self.connecting.is_some()
        }

        pub(crate) fn is_connected(&self) -> bool {
            self.connected
        }

        /// Call this regularly: without a device, the player would go on with its sound here.
        pub(crate) fn look(&mut self, position: f64) -> Change {
            // SAFETY: Ordinary calls on live objects.
            unsafe {
                let external = self.player.isExternalPlaybackActive();
                if self.connected {
                    // Never the sound of a video here that belongs on the TV.
                    self.player.setMuted(!external);
                    let playing =
                        self.player.timeControlStatus() == AVPlayerTimeControlStatus::Playing;
                    // While paused, the system may say that the device is not in use.
                    if external || !playing {
                        self.gone = None;
                    } else if self.gone.get_or_insert_with(Instant::now).elapsed() > GONE_AFTER {
                        self.player.pause();
                        self.connected = false;
                        self.lost = true;
                        return Change::Lost;
                    }
                    return Change::None;
                }
                if external {
                    self.connecting = None;
                    self.connected = true;
                    self.lost = false;
                    if !self.media.live {
                        self.seek(position);
                    }
                    self.player.setMuted(false);
                    self.player.play();
                    return Change::Connected;
                }
                if self.chosen.ivars().replace(false) {
                    // Only a playing video goes to the device. Until then nobody hears it.
                    self.connecting = Some(Instant::now());
                    self.lost = false;
                    self.player.setMuted(true);
                    self.player.play();
                } else if self
                    .connecting
                    .is_some_and(|since| since.elapsed() > CONNECT_TIME)
                {
                    self.connecting = None;
                    self.player.pause();
                }
                Change::None
            }
        }

        fn seek(&self, secs: f64) {
            // SAFETY: A valid time and a live player.
            unsafe {
                self.player
                    .seekToTime(CMTime::with_seconds(secs, TIMESCALE));
            }
        }

        pub(crate) fn send(&self, command: Command) {
            // SAFETY: Ordinary calls on a live player.
            unsafe {
                match command {
                    Command::Play => self.player.play(),
                    Command::Pause | Command::Stop => self.player.pause(),
                    Command::Seek(secs) => self.seek(secs),
                    // The device has its own.
                    Command::Volume(_) => {}
                }
            }
        }

        /// Why the system cannot play the video, if so.
        pub(crate) fn error(&self) -> Option<String> {
            // SAFETY: Ordinary calls on live objects.
            unsafe {
                if self.item.status() != AVPlayerItemStatus::Failed {
                    return None;
                }
                let error = self.item.error();
                Some(error.map_or_else(String::new, |e| e.localizedDescription().to_string()))
            }
        }

        pub(crate) fn status(&self) -> Status {
            let known = |secs: f64| Some(secs).filter(|secs| secs.is_finite() && *secs >= 0.0);
            // SAFETY: Ordinary calls on live objects.
            let (position, duration, state) = unsafe {
                (
                    known(self.player.currentTime().seconds()).unwrap_or(0.0),
                    known(self.item.duration().seconds()).filter(|secs| *secs > 0.0),
                    self.player.timeControlStatus(),
                )
            };
            let phase = if let Some(error) = self.error() {
                Phase::Failed(error)
            } else if state == AVPlayerTimeControlStatus::Playing {
                Phase::Playing
            } else if state == AVPlayerTimeControlStatus::Paused {
                Phase::Paused
            } else {
                Phase::Loading
            };
            Status::now(phase, position, duration)
        }

        pub(crate) fn was_lost(&self) -> bool {
            self.lost
        }
    }

    impl Drop for AirPlay {
        fn drop(&mut self) {
            // SAFETY: Ordinary calls on live objects. Without an item the device is let go.
            unsafe {
                self.player.pause();
                self.picker.setDelegate(None);
                self.player.replaceCurrentItemWithPlayerItem(None);
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod other {
    use super::Change;
    use crate::cast::{CastMedia, Command, Status};
    use gpui::{App, Div, Window};

    /// Never exists.
    pub(crate) struct AirPlay {
        pub(crate) media: CastMedia,
        never: std::convert::Infallible,
    }

    impl AirPlay {
        pub(crate) fn new(_media: CastMedia, _window: &mut Window, _cx: &mut App) -> Option<Self> {
            None
        }
        pub(crate) fn picker(&self) -> Div {
            match self.never {}
        }
        pub(crate) fn is_connecting(&self) -> bool {
            match self.never {}
        }
        pub(crate) fn is_connected(&self) -> bool {
            match self.never {}
        }
        pub(crate) fn look(&mut self, _position: f64) -> Change {
            match self.never {}
        }
        pub(crate) fn send(&self, _command: Command) {
            match self.never {}
        }
        pub(crate) fn error(&self) -> Option<String> {
            match self.never {}
        }
        pub(crate) fn status(&self) -> Status {
            match self.never {}
        }
        pub(crate) fn was_lost(&self) -> bool {
            match self.never {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::playable;

    #[test]
    fn takes_files_and_encrypted_addresses_of_known_formats() {
        let one = |url: &str| playable(&[url.to_owned()]);
        assert_eq!(
            one("https://e.com/a.mp4?x=1").as_deref(),
            Some("https://e.com/a.mp4?x=1")
        );
        assert!(one("https://e.com/live.m3u8").is_some());
        assert!(one("https://e.com/abcdef").is_some());
        for no in [
            "http://e.com/a.mp4",
            "https://e.com/a.webm",
            "https://e.com/a.mkv",
            "a.mp4",
        ] {
            assert_eq!(one(no), None, "{no}");
        }
        #[cfg(unix)]
        {
            assert_eq!(
                one("/tmp/Mein Film.MOV").as_deref(),
                Some("file:///tmp/Mein%20Film.MOV")
            );
            assert_eq!(one("/tmp/a.mkv"), None);
            assert_eq!(one("/tmp/ohne-endung"), None);
        }
        let urls = ["https://e.com/a.webm", "https://e.com/b.mp4"].map(String::from);
        assert_eq!(playable(&urls).as_deref(), Some("https://e.com/b.mp4"));
    }
}
