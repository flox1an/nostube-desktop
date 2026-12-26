//! Plays a video on a Chromecast. The device loads the video from its server by itself:
//! nothing on this computer is opened to the network, so local files cannot be sent.

use anyhow::{Context, Result, anyhow};
use rust_cast::channels::heartbeat::HeartbeatResponse;
use rust_cast::channels::media::{
    GenericMediaMetadata, IdleReason, LoadOptions, Media, Metadata, PlayerState, StatusEntry,
    StreamType,
};
use rust_cast::channels::receiver::CastDeviceApp;
use rust_cast::errors::Error;
use rust_cast::{CastDevice, ChannelMessage};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const SERVICE: &str = "_googlecast._tcp.local.";
const PLATFORM: &str = "receiver-0";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Devices close a connection that is silent for about ten seconds.
const ASK_EVERY: Duration = Duration::from_secs(1);
const SILENCE: Duration = Duration::from_secs(12);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub address: SocketAddr,
}

/// What the device is to play.
#[derive(Clone, Debug, PartialEq)]
pub struct CastMedia {
    pub title: String,
    pub url: String,
    pub content_type: &'static str,
    pub live: bool,
    pub start_secs: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Connecting,
    Loading,
    Playing,
    Paused,
    Ended,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Status {
    pub phase: Phase,
    pub position: f64,
    /// Unknown for live streams.
    pub duration: Option<f64>,
    pub volume: f32,
    heard: Instant,
}

impl Status {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn now(phase: Phase, position: f64, duration: Option<f64>) -> Self {
        Self {
            phase,
            position,
            duration,
            volume: 0.0,
            heard: Instant::now(),
        }
    }

    /// Whether the device has not answered for a while.
    pub fn is_silent(&self) -> bool {
        self.heard.elapsed() > SILENCE && !self.is_over()
    }

    pub fn is_over(&self) -> bool {
        matches!(self.phase, Phase::Ended | Phase::Failed(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Play,
    Pause,
    Seek(f64),
    Volume(f32),
    Stop,
}

pub struct Session {
    pub device: String,
    pub media: CastMedia,
    commands: Sender<Command>,
    status: Arc<Mutex<Status>>,
}

impl Session {
    pub fn status(&self) -> Status {
        let status = self.status.lock();
        status.unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

/// The first address that a Chromecast can play, and its type. Devices do not know
/// Matroska, AVI or QuickTime files.
pub fn playable(urls: &[String]) -> Option<(String, &'static str)> {
    urls.iter().find_map(|raw| {
        let url = url::Url::parse(raw).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let path = url.path().to_ascii_lowercase();
        let name = path.rsplit('/').next().unwrap_or_default();
        let content_type = match name.rsplit_once('.').map(|(_, ext)| ext) {
            Some("mp4" | "m4v") | None => "video/mp4",
            Some("webm") => "video/webm",
            Some("m3u8") => "application/x-mpegURL",
            Some(_) => return None,
        };
        Some((raw.clone(), content_type))
    })
}

/// Looks for devices in the local network. Blocks for this long.
pub fn discover(time: Duration) -> Result<Vec<Device>> {
    let daemon = mdns_sd::ServiceDaemon::new()?;
    let events = daemon.browse(SERVICE)?;
    let end = Instant::now() + time;
    let mut devices: Vec<Device> = Vec::new();
    while let Ok(event) = events.recv_deadline(end) {
        let mdns_sd::ServiceEvent::ServiceResolved(service) = event else {
            continue;
        };
        let Some(ip) = service.get_addresses_v4().into_iter().min() else {
            continue;
        };
        let device = Device {
            name: service
                .get_property_val_str("fn")
                .filter(|name| !name.trim().is_empty())
                .unwrap_or("Chromecast")
                .to_owned(),
            address: SocketAddr::new(IpAddr::V4(ip), service.get_port()),
        };
        if !devices.iter().any(|known| known.address == device.address) {
            devices.push(device);
        }
    }
    let _ = daemon.shutdown();
    devices.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(devices)
}

pub fn start(device: Device, media: CastMedia) -> Result<Session> {
    let (commands, received) = channel();
    let status = Arc::new(Mutex::new(Status {
        phase: Phase::Connecting,
        position: media.start_secs,
        duration: None,
        volume: 0.5,
        heard: Instant::now(),
    }));
    let session = Session {
        device: device.name,
        media: media.clone(),
        commands,
        status: status.clone(),
    };
    let address = device.address;
    // The connection blocks, so it gets a thread of its own.
    std::thread::Builder::new()
        .name("cast".into())
        .spawn(move || {
            let result = run(address, &media, &received, &status);
            update(&status, |status| match result {
                Ok(()) => status.phase = Phase::Ended,
                Err(err) => {
                    eprintln!("[cast] {err:#}");
                    status.phase = Phase::Failed(err.to_string());
                }
            });
        })?;
    Ok(session)
}

fn update(status: &Mutex<Status>, change: impl FnOnce(&mut Status)) {
    change(&mut status.lock().unwrap_or_else(PoisonError::into_inner));
}

/// Until the video ends, the user stops it, or the connection breaks.
fn run(
    address: SocketAddr,
    media: &CastMedia,
    commands: &Receiver<Command>,
    status: &Mutex<Status>,
) -> Result<()> {
    // The library itself would wait for minutes.
    TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).context("no answer")?;
    let device =
        CastDevice::connect_without_host_verification(address.ip().to_string(), address.port())?;
    device.connection.connect(PLATFORM)?;
    let app = device
        .receiver
        .launch_app(&CastDeviceApp::DefaultMediaReceiver)?;
    device.connection.connect(app.transport_id.as_str())?;
    if let Some(volume) = device.receiver.get_status()?.volume.level {
        update(status, |status| status.volume = volume);
    }
    update(status, |status| {
        status.phase = Phase::Loading;
        status.heard = Instant::now();
    });
    let loaded = device.media.load_with_opts(
        app.transport_id.as_str(),
        app.session_id.as_str(),
        &Media {
            content_id: media.url.clone(),
            stream_type: if media.live {
                StreamType::Live
            } else {
                StreamType::Buffered
            },
            content_type: media.content_type.to_owned(),
            metadata: Some(Metadata::Generic(GenericMediaMetadata {
                title: Some(media.title.clone()),
                ..Default::default()
            })),
            duration: None,
        },
        LoadOptions {
            current_time: media.start_secs,
            autoplay: true,
        },
    )?;
    let id = loaded
        .entries
        .first()
        .ok_or_else(|| anyhow!("the device did not load the video"))?
        .media_session_id;
    let transport = app.transport_id.as_str();
    loop {
        match commands.recv_timeout(ASK_EVERY) {
            Ok(Command::Play) => drop(device.media.play(transport, id)?),
            Ok(Command::Pause) => drop(device.media.pause(transport, id)?),
            Ok(Command::Seek(secs)) => {
                drop(device.media.seek(transport, id, Some(secs as f32), None)?);
            }
            Ok(Command::Volume(level)) => {
                device.receiver.set_volume(level.clamp(0.0, 1.0))?;
                update(status, |status| status.volume = level.clamp(0.0, 1.0));
            }
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => {
                device.receiver.stop_app(app.session_id.as_str())?;
                return Ok(());
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        answer_pings(&device)?;
        let now = device.media.get_status(transport, None)?;
        let entry = now
            .entries
            .iter()
            .find(|entry| entry.media_session_id == id);
        let Some(phase) = phase_of(entry)? else {
            return Ok(());
        };
        update(status, |status| {
            status.phase = phase;
            status.heard = Instant::now();
            if let Some(entry) = entry {
                status.position = entry.current_time.map_or(status.position, f64::from);
                let duration = entry.media.as_ref().and_then(|media| media.duration);
                status.duration = duration
                    .map(f64::from)
                    .filter(|secs| *secs > 0.0 && !media.live)
                    .or(status.duration);
            }
        });
    }
}

/// None once the video is over, or somebody else plays something on the device.
fn phase_of(entry: Option<&StatusEntry>) -> Result<Option<Phase>> {
    let Some(entry) = entry else {
        return Ok(None);
    };
    Ok(Some(match (entry.player_state, entry.idle_reason) {
        (PlayerState::Playing, _) => Phase::Playing,
        (PlayerState::Paused, _) => Phase::Paused,
        (PlayerState::Buffering, _) | (PlayerState::Idle, None) => Phase::Loading,
        (PlayerState::Idle, Some(IdleReason::Error)) => {
            return Err(anyhow!("the device cannot play this video"));
        }
        (PlayerState::Idle, Some(_)) => return Ok(None),
    }))
}

/// The library keeps what it did not expect, pings among it. The answer to a ping of our own
/// comes after all of them, so this never waits for more than that.
fn answer_pings(device: &CastDevice) -> Result<()> {
    device.heartbeat.ping()?;
    loop {
        match device.receive() {
            Ok(ChannelMessage::Heartbeat(HeartbeatResponse::Pong)) => return Ok(()),
            Ok(ChannelMessage::Heartbeat(HeartbeatResponse::Ping)) => device.heartbeat.pong()?,
            Ok(_) => {}
            // A message this library cannot read is no reason to stop.
            Err(Error::Serialization(_) | Error::Internal(_) | Error::Parsing(_)) => {}
            Err(err) => return Err(err.into()),
        }
    }
}

#[cfg(test)]
#[path = "cast_tests.rs"]
mod tests;
