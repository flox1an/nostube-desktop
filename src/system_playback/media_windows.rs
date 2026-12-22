//! The media overlay and media keys (`SystemMediaTransportControls`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
    SystemMediaTransportControls, SystemMediaTransportControlsButton,
    SystemMediaTransportControlsButtonPressedEventArgs,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::StorageFile;
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::core::{HSTRING, Ref, Result, factory};

use super::{Change, CommandSender, MediaCommand, NowPlaying};

pub(crate) struct MediaSession {
    controls: Option<Controls>,
}

impl MediaSession {
    pub(crate) fn new(window: &Window, commands: CommandSender) -> Self {
        let handle = HasWindowHandle::window_handle(window).map(|handle| handle.as_raw());
        let Ok(RawWindowHandle::Win32(handle)) = handle else {
            return Self { controls: None };
        };
        let controls = Controls::new(HWND(handle.hwnd.get() as _), commands)
            .inspect_err(|err| eprintln!("[smtc] media keys are not available: {err}"))
            .ok();
        Self { controls }
    }

    pub(crate) fn update(&mut self, now: Option<&NowPlaying>, change: Change) {
        if let Some(controls) = &mut self.controls
            && let Err(err) = controls.update(now, change)
        {
            static LOGGED: std::sync::Once = std::sync::Once::new();
            LOGGED.call_once(|| eprintln!("[smtc] update failed: {err}"));
        }
    }
}

struct Controls {
    smtc: SystemMediaTransportControls,
    tokens: (i64, i64),
    /// The thumbnail that is shown or being loaded, shared with the loading thread.
    art: Arc<Mutex<Option<PathBuf>>>,
}

impl Controls {
    fn new(window: HWND, commands: CommandSender) -> Result<Self> {
        let interop =
            factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        // SAFETY: `window` is GPUI's live window.
        let smtc: SystemMediaTransportControls = unsafe { interop.GetForWindow(window) }?;
        // Shown with the first video.
        smtc.SetIsEnabled(false)?;
        smtc.SetIsPlayEnabled(true)?;
        smtc.SetIsPauseEnabled(true)?;
        smtc.SetIsStopEnabled(true)?;

        let sender = commands.clone();
        let pressed = TypedEventHandler::new(
            move |_, args: Ref<'_, SystemMediaTransportControlsButtonPressedEventArgs>| {
                if let Some(command) = button_command(args.ok()?.Button()?) {
                    let _ = sender.send(command);
                }
                Ok(())
            },
        );
        let moved = TypedEventHandler::new(
            move |_, args: Ref<'_, PlaybackPositionChangeRequestedEventArgs>| {
                let position = Duration::from(args.ok()?.RequestedPlaybackPosition()?);
                let _ = commands.send(MediaCommand::SeekTo(position.as_secs_f64()));
                Ok(())
            },
        );
        let tokens = (
            smtc.ButtonPressed(&pressed)?,
            smtc.PlaybackPositionChangeRequested(&moved)?,
        );
        Ok(Self {
            smtc,
            tokens,
            art: Arc::default(),
        })
    }

    fn update(&mut self, now: Option<&NowPlaying>, change: Change) -> Result<()> {
        let Some(now) = now else {
            self.set_art(None);
            self.smtc.DisplayUpdater()?.ClearAll()?;
            self.smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed)?;
            return self.smtc.SetIsEnabled(false);
        };
        if change == Change::Details {
            self.smtc.SetIsEnabled(true)?;
            self.smtc.SetIsNextEnabled(now.can_skip)?;
            self.smtc.SetIsPreviousEnabled(now.can_skip)?;
            self.smtc.SetPlaybackRate(now.speed)?;
            self.smtc
                .SetPlaybackStatus(match (now.playing, now.stalled) {
                    (true, false) => MediaPlaybackStatus::Playing,
                    (true, true) => MediaPlaybackStatus::Changing,
                    (false, _) => MediaPlaybackStatus::Paused,
                })?;
            let display = self.smtc.DisplayUpdater()?;
            display.SetType(MediaPlaybackType::Video)?;
            let video = display.VideoProperties()?;
            video.SetTitle(&HSTRING::from(&now.title))?;
            video.SetSubtitle(&HSTRING::from(&now.channel))?;
            if self.set_art(now.art.as_deref()) {
                display.SetThumbnail(None::<&RandomAccessStreamReference>)?;
            }
            display.Update()?;
        }
        let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
        // Without a length there is nothing to seek in.
        if let Some(duration) = now.duration {
            let end = time_span(duration);
            timeline.SetEndTime(end)?;
            timeline.SetMaxSeekTime(end)?;
            timeline.SetPosition(time_span(now.position.min(duration)))?;
        }
        self.smtc.UpdateTimelineProperties(&timeline)
    }

    /// Remembers the thumbnail and starts loading it if it is a new one, which it returns.
    fn set_art(&self, path: Option<&Path>) -> bool {
        {
            let mut art = lock(&self.art);
            if art.as_deref() == path {
                return false;
            }
            *art = path.map(Path::to_owned);
        }
        if let Some(path) = path {
            let (path, wanted, smtc) = (path.to_owned(), self.art.clone(), self.smtc.clone());
            // Waiting for the file on the UI thread could block its message loop.
            std::thread::spawn(move || {
                let _ = show_art(&smtc, &path, &wanted);
            });
        }
        true
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        let _ = self.smtc.RemoveButtonPressed(self.tokens.0);
        let _ = self
            .smtc
            .RemovePlaybackPositionChangeRequested(self.tokens.1);
        let _ = self.update(None, Change::Details);
    }
}

fn show_art(
    smtc: &SystemMediaTransportControls,
    path: &Path,
    wanted: &Mutex<Option<PathBuf>>,
) -> Result<()> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
    let image = RandomAccessStreamReference::CreateFromFile(&file)?;
    // Held until the end: another video may have started meanwhile.
    let wanted = lock(wanted);
    if wanted.as_deref() != Some(path) {
        return Ok(());
    }
    let display = smtc.DisplayUpdater()?;
    display.SetThumbnail(&image)?;
    display.Update()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn time_span(secs: f64) -> TimeSpan {
    TimeSpan::from(Duration::try_from_secs_f64(secs).unwrap_or_default())
}

fn button_command(button: SystemMediaTransportControlsButton) -> Option<MediaCommand> {
    match button {
        SystemMediaTransportControlsButton::Play => Some(MediaCommand::Play),
        SystemMediaTransportControlsButton::Pause => Some(MediaCommand::Pause),
        SystemMediaTransportControlsButton::Stop => Some(MediaCommand::Pause),
        SystemMediaTransportControlsButton::Next => Some(MediaCommand::Next),
        SystemMediaTransportControlsButton::Previous => Some(MediaCommand::Previous),
        _ => None,
    }
}
