//! MPRIS, which media keys, `playerctl` and desktop panels talk to.

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui::Window;
use zbus::blocking::{Connection, connection};
use zbus::fdo::RequestNameFlags;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, Value};

use super::{Change, CommandSender, MediaCommand, NowPlaying};

const PATH: &str = "/org/mpris/MediaPlayer2";
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

type Report = (Option<NowPlaying>, Change);

/// Hands every report to a thread that owns the D-Bus connection.
pub(crate) struct MediaSession {
    commands: CommandSender,
    service: Option<mpsc::Sender<Report>>,
}

impl MediaSession {
    pub(crate) fn new(_: &Window, commands: CommandSender) -> Self {
        Self {
            commands,
            service: None,
        }
    }

    pub(crate) fn update(&mut self, now: Option<&NowPlaying>, change: Change) {
        let service = self.service.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let commands = self.commands.clone();
            let thread = std::thread::Builder::new().name("mpris".into());
            let started = thread.spawn(move || {
                if let Err(err) = serve(rx, commands) {
                    eprintln!("[mpris] media keys are not available: {err}");
                }
            });
            if let Err(err) = started {
                eprintln!("[mpris] no D-Bus thread: {err}");
            }
            tx
        });
        // Fails once the thread has given up, which it has already said.
        let _ = service.send((now.cloned(), change));
    }
}

/// Runs until the sender is gone. Requests from the bus are answered on zbus' own thread.
fn serve(reports: mpsc::Receiver<Report>, commands: CommandSender) -> zbus::Result<()> {
    let connection = connection::Builder::session()?
        .method_timeout(Duration::from_secs(5))
        .serve_at(PATH, App)?
        .serve_at(PATH, Player::new(commands))?
        .build()?;
    request_name(&connection)?;
    let player = connection.object_server().interface::<_, Player>(PATH)?;
    let emitter = player.signal_emitter();

    while let Ok((now, change)) = reports.recv() {
        let mut player = player.get_mut();
        player.set(now);
        zbus::block_on(async {
            if change == Change::Details {
                player.playback_status_changed(emitter).await?;
                player.metadata_changed(emitter).await?;
                player.rate_changed(emitter).await?;
                player.can_go_next_changed(emitter).await?;
                player.can_go_previous_changed(emitter).await?;
                player.can_play_changed(emitter).await?;
                player.can_pause_changed(emitter).await?;
                player.can_seek_changed(emitter).await?;
            }
            // Clients count the seconds themselves until told otherwise.
            Player::seeked(emitter, player.position()).await
        })?;
    }
    Ok(())
}

fn request_name(connection: &Connection) -> zbus::Result<()> {
    let name = format!("org.mpris.MediaPlayer2.{}", crate::APP_NAME);
    let flags = RequestNameFlags::DoNotQueue.into();
    match connection.request_name_with_flags(name.as_str(), flags) {
        // The specification's name for a second instance.
        Err(zbus::Error::NameTaken) => {
            let name = format!("{name}.instance{}", std::process::id());
            connection.request_name(name)
        }
        other => other.map(drop),
    }
}

struct App;

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl App {
    /// Announced as unsupported by `CanRaise` and `CanQuit`.
    fn raise(&self) {}

    fn quit(&self) {}

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &str {
        crate::APP_NAME
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        "be.nostu.native"
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Player {
    commands: CommandSender,
    now: Option<NowPlaying>,
    reported: Instant,
    /// Counts the items, as every one needs an object path of its own.
    track: u64,
}

impl Player {
    fn new(commands: CommandSender) -> Self {
        Self {
            commands,
            now: None,
            reported: Instant::now(),
            track: 0,
        }
    }

    fn set(&mut self, now: Option<NowPlaying>) {
        let id = |now: &Option<NowPlaying>| now.as_ref().map(|now| now.id.clone());
        if id(&self.now) != id(&now) {
            self.track += 1;
        }
        self.now = now;
        self.reported = Instant::now();
    }

    fn send(&self, command: MediaCommand) {
        let _ = self.commands.send(command);
    }

    fn track_path(&self) -> String {
        match self.now {
            Some(_) => format!("/be/nostu/native/track/{}", self.track),
            None => NO_TRACK.to_string(),
        }
    }
}

fn micros(secs: f64) -> i64 {
    (secs * 1e6) as i64
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play(&self) {
        self.send(MediaCommand::Play);
    }

    fn pause(&self) {
        self.send(MediaCommand::Pause);
    }

    fn play_pause(&self) {
        self.send(MediaCommand::Toggle);
    }

    fn stop(&self) {
        self.send(MediaCommand::Pause);
    }

    fn next(&self) {
        self.send(MediaCommand::Next);
    }

    fn previous(&self) {
        self.send(MediaCommand::Previous);
    }

    fn seek(&self, offset: i64) {
        self.send(MediaCommand::SeekBy(offset as f64 / 1e6));
    }

    /// The specification wants outdated tracks and positions outside of the track ignored.
    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        let duration = self.now.as_ref().and_then(|now| now.duration);
        let within = duration.is_some_and(|secs| (0..=micros(secs)).contains(&position));
        if within && track_id.as_str() == self.track_path() {
            self.send(MediaCommand::SeekTo(position as f64 / 1e6));
        }
    }

    /// `SupportedUriSchemes` is empty.
    fn open_uri(&self, _uri: &str) {}

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &str {
        match &self.now {
            Some(now) if now.playing => "Playing",
            Some(_) => "Paused",
            None => "Stopped",
        }
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, Value<'static>> {
        let mut fields = HashMap::new();
        if let Ok(path) = ObjectPath::try_from(self.track_path()) {
            fields.insert("mpris:trackid".to_string(), Value::from(path));
        }
        let Some(now) = &self.now else {
            return fields;
        };
        let mut add = |key: &str, value: Value<'static>| {
            fields.insert(key.to_string(), value);
        };
        add("xesam:title", Value::from(now.title.clone()));
        add("xesam:artist", Value::from(vec![now.channel.clone()]));
        if let Some(secs) = now.duration {
            add("mpris:length", Value::from(micros(secs)));
        }
        let art = now.art.as_ref();
        if let Some(url) = art.and_then(|path| url::Url::from_file_path(path).ok()) {
            add("mpris:artUrl", Value::from(String::from(url)));
        }
        fields
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        let elapsed = self.reported.elapsed();
        let position = self.now.as_ref().map(|now| now.position_after(elapsed));
        micros(position.unwrap_or(0.0))
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.now.as_ref().map_or(1.0, |now| now.speed)
    }

    /// `MinimumRate` equal to `MaximumRate` says that clients cannot change the rate.
    #[zbus(property)]
    fn set_rate(&self, _rate: f64) {}

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.now.as_ref().is_some_and(|now| now.can_skip)
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.can_go_next()
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.now.is_some()
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.now.is_some()
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.now.as_ref().is_some_and(|now| now.duration.is_some())
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }
}
