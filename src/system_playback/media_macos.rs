//! The Now Playing panel in Control Center, media keys and headphone buttons.

use std::path::{Path, PathBuf};
use std::ptr::NonNull;

use block2::RcBlock;
use gpui::Window;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSImage;
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSMutableDictionary, NSNumber, NSString};
use objc2_media_player::*;

use super::{Change, CommandSender, MediaCommand, NowPlaying};

pub(crate) struct MediaSession {
    commands: CommandSender,
    controls: Option<Controls>,
    art: Option<(PathBuf, Retained<MPMediaItemArtwork>)>,
}

impl MediaSession {
    pub(crate) fn new(_: &Window, commands: CommandSender) -> Self {
        Self {
            commands,
            controls: None,
            art: None,
        }
    }

    /// Reports everything on every change: the panel only knows complete dictionaries.
    pub(crate) fn update(&mut self, now: Option<&NowPlaying>, _: Change) {
        // SAFETY: Called on the main thread with values of the documented types.
        unsafe {
            let center = MPNowPlayingInfoCenter::defaultCenter();
            let Some(now) = now else {
                self.controls = None;
                self.art = None;
                center.setNowPlayingInfo(None);
                center.setPlaybackState(MPNowPlayingPlaybackState::Stopped);
                return;
            };
            self.controls
                .get_or_insert_with(|| Controls::new(&self.commands))
                .enable_for(now);
            self.load_art(now.art.as_deref());

            let info = NSMutableDictionary::<NSString, AnyObject>::new();
            info.insert(MPMediaItemPropertyTitle, &NSString::from_str(&now.title));
            info.insert(MPMediaItemPropertyArtist, &NSString::from_str(&now.channel));
            let numbers = [
                (MPNowPlayingInfoPropertyElapsedPlaybackTime, now.position),
                (MPNowPlayingInfoPropertyPlaybackRate, now.rate()),
            ];
            for (key, value) in numbers {
                info.insert(key, &NSNumber::new_f64(value));
            }
            if let Some(duration) = now.duration {
                let duration = NSNumber::new_f64(duration);
                info.insert(MPMediaItemPropertyPlaybackDuration, &duration);
            } else {
                let live = NSNumber::new_bool(true);
                info.insert(MPNowPlayingInfoPropertyIsLiveStream, &live);
            }
            if let Some((_, art)) = &self.art {
                info.insert(MPMediaItemPropertyArtwork, art);
            }
            center.setNowPlayingInfo(Some(&info));
            center.setPlaybackState(if now.playing {
                MPNowPlayingPlaybackState::Playing
            } else {
                MPNowPlayingPlaybackState::Paused
            });
        }
    }

    fn load_art(&mut self, path: Option<&Path>) {
        if self.art.as_ref().map(|(path, _)| path.as_path()) != path {
            self.art = path.and_then(|path| Some((path.to_owned(), artwork(path)?)));
        }
    }
}

impl Drop for MediaSession {
    fn drop(&mut self) {
        if self.controls.is_some() {
            self.update(None, Change::Details);
        }
    }
}

fn artwork(path: &Path) -> Option<Retained<MPMediaItemArtwork>> {
    let file = NSString::from_str(path.to_str()?);
    let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &file)?;
    let size = image.size();
    // The block keeps the image alive for as long as the system asks for it.
    let request = RcBlock::new(move |_: CGSize| NonNull::from(&*image));
    // SAFETY: The block returns a valid image.
    Some(unsafe {
        MPMediaItemArtwork::initWithBoundsSize_requestHandler(
            MPMediaItemArtwork::alloc(),
            size,
            &request,
        )
    })
}

/// The registered commands; they are taken back when this is dropped.
struct Controls {
    handlers: Vec<(Retained<MPRemoteCommand>, Retained<AnyObject>)>,
    skipping: [Retained<MPRemoteCommand>; 2],
    seeking: Retained<MPRemoteCommand>,
}

impl Controls {
    /// # Safety
    ///
    /// Has to run on the main thread.
    unsafe fn new(commands: &CommandSender) -> Self {
        // SAFETY: The handlers match the documented signature, and only the command for the
        // position reads its event, which has that command's type.
        unsafe {
            let center = MPRemoteCommandCenter::sharedCommandCenter();
            let next = center.nextTrackCommand();
            let previous = center.previousTrackCommand();
            let seeking = Retained::into_super(center.changePlaybackPositionCommand());
            let simple = [
                (center.playCommand(), MediaCommand::Play),
                (center.pauseCommand(), MediaCommand::Pause),
                (center.stopCommand(), MediaCommand::Pause),
                (center.togglePlayPauseCommand(), MediaCommand::Toggle),
                (next.clone(), MediaCommand::Next),
                (previous.clone(), MediaCommand::Previous),
            ];
            let mut handlers = Vec::new();
            for (remote, command) in simple {
                handlers.push(handle(remote, commands, move |_| command));
            }
            handlers.push(handle(seeking.clone(), commands, |event| {
                let event = event.cast::<MPChangePlaybackPositionCommandEvent>();
                MediaCommand::SeekTo(event.as_ref().positionTime())
            }));
            Self {
                handlers,
                skipping: [next, previous],
                seeking,
            }
        }
    }

    fn enable_for(&self, now: &NowPlaying) {
        // SAFETY: Plain setters, called on the main thread.
        unsafe {
            for command in &self.skipping {
                command.setEnabled(now.can_skip);
            }
            self.seeking.setEnabled(now.duration.is_some());
        }
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        for (command, target) in &self.handlers {
            // SAFETY: `target` was returned when the handler was added to this command.
            unsafe { command.removeTarget(Some(target)) };
        }
    }
}

/// Makes `remote` send what `translate` returns for its events.
///
/// # Safety
///
/// `translate` has to treat its argument as an event of `remote`.
unsafe fn handle(
    remote: Retained<MPRemoteCommand>,
    commands: &CommandSender,
    translate: impl Fn(NonNull<MPRemoteCommandEvent>) -> MediaCommand + 'static,
) -> (Retained<MPRemoteCommand>, Retained<AnyObject>) {
    let commands = commands.clone();
    let handler = RcBlock::new(move |event| {
        if commands.send(translate(event)).is_ok() {
            MPRemoteCommandHandlerStatus::Success
        } else {
            MPRemoteCommandHandlerStatus::CommandFailed
        }
    });
    // SAFETY: Guaranteed by the caller.
    let target = unsafe { remote.addTargetWithHandler(&handler) };
    (remote, target)
}
