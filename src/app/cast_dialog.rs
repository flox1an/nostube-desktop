//! Sends a video to a TV and controls what it plays: over AirPlay, where the system lists the
//! devices, or to a Chromecast, which the app looks for itself.

use crate::airplay::{self, AirPlay, Change};
use crate::cast::{self, CastMedia, Command, Device, Phase, Session, Status};
use crate::ui_controls::{ButtonVariant, action_button};
use crate::*;

const SEARCH_TIME: Duration = Duration::from_secs(4);
const REDRAW: Duration = Duration::from_millis(500);
const SKIP_SECS: f64 = 10.0;
const VOLUME_STEP: f32 = 0.1;

#[derive(Default)]
pub(crate) struct CastState {
    open: bool,
    searching: bool,
    devices: Vec<Device>,
    /// The search itself failed, for example without a network.
    search_failed: bool,
    session: Option<Session>,
    /// Exists while the dialog is open or a device plays.
    airplay: Option<AirPlay>,
    /// Whether [`NosTubeApp::watch_cast`] runs.
    watched: bool,
}

fn message(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_xs()
        .text_color(rgb(TEXT_MUTED))
        .child(text.into())
}

impl NosTubeApp {
    pub(crate) fn cast_dialog_open(&self) -> bool {
        self.cast.open
    }

    fn is_casting(&self) -> bool {
        let session = self.cast.session.as_ref();
        session.is_some_and(|session| !session.status().is_over()) || self.on_airplay()
    }

    fn on_airplay(&self) -> bool {
        self.cast
            .airplay
            .as_ref()
            .is_some_and(AirPlay::is_connected)
    }

    pub(crate) fn close_cast_dialog(&mut self, cx: &mut Context<Self>) {
        self.cast.open = false;
        if !self.on_airplay() {
            self.cast.airplay = None;
        }
        cx.notify();
    }

    /// Looks for devices only now: until then the app does not ask around in the network.
    pub(crate) fn open_cast_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cast.open = true;
        if !self.is_casting() {
            self.cast.session = None;
            self.cast.airplay = self
                .airplay_media()
                .and_then(|media| AirPlay::new(media, window, cx));
            if self.cast_media().is_some() {
                self.search_cast_devices(cx);
            }
        }
        self.watch_cast(cx);
        cx.notify();
    }

    /// Follows the devices while the dialog is open, and AirPlay as long as it plays.
    fn watch_cast(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.cast.watched, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REDRAW).await;
                let go_on = this.update(cx, |this, cx| {
                    let position = this.playback.position.max(0.0);
                    let change = match &mut this.cast.airplay {
                        Some(airplay) => airplay.look(position),
                        None => Change::None,
                    };
                    if change == Change::Connected && !this.playback.paused {
                        this.toggle_playback(cx);
                    }
                    if change == Change::Lost && !this.cast.open {
                        this.cast.airplay = None;
                    }
                    if this.cast.open || change != Change::None {
                        cx.notify();
                    }
                    this.cast.watched = this.cast.open || this.on_airplay();
                    this.cast.watched
                });
                if !matches!(go_on, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Like [`Self::cast_media`], for a device that also takes files of this computer.
    fn airplay_media(&self) -> Option<CastMedia> {
        let live = self.is_live_mode();
        let (title, urls) = if live {
            let stream = self.community.active_live_stream.as_ref()?;
            let urls: Vec<String> = stream.streaming_url.iter().cloned().collect();
            (stream.title.clone(), urls)
        } else {
            let video = self.selected_video.as_ref()?;
            (video.title.clone(), video.video_urls.clone())
        };
        Some(CastMedia {
            title,
            url: airplay::playable(&urls)?,
            content_type: "",
            live,
            start_secs: 0.0,
        })
    }

    fn search_cast_devices(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.cast.searching, true) {
            return;
        }
        let task = self.runtime.spawn_blocking(|| cast::discover(SEARCH_TIME));
        cx.spawn(async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |this, cx| {
                this.cast.searching = false;
                this.cast.search_failed = !matches!(found, Ok(Ok(_)));
                match found {
                    Ok(Ok(devices)) => this.cast.devices = devices,
                    Ok(Err(err)) => eprintln!("[cast] search failed: {err:#}"),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// What is on, if a device can play it.
    fn cast_media(&self) -> Option<CastMedia> {
        if self.is_live_mode() {
            let stream = self.community.active_live_stream.as_ref()?;
            let urls: Vec<String> = stream.streaming_url.iter().cloned().collect();
            let (url, content_type) = cast::playable(&urls)?;
            return Some(CastMedia {
                title: stream.title.clone(),
                url,
                content_type,
                live: true,
                start_secs: 0.0,
            });
        }
        let video = self.selected_video.as_ref()?;
        let (url, content_type) = cast::playable(&video.video_urls)?;
        Some(CastMedia {
            title: video.title.clone(),
            url,
            content_type,
            live: false,
            start_secs: self.playback.position.max(0.0),
        })
    }

    fn start_casting(&mut self, device: Device, cx: &mut Context<Self>) {
        let Some(media) = self.cast_media() else {
            return;
        };
        match cast::start(device, media) {
            Ok(session) => {
                self.cast.session = Some(session);
                self.cast.airplay = None;
                if !self.playback.paused {
                    self.toggle_playback(cx);
                }
            }
            Err(err) => eprintln!("[cast] {err:#}"),
        }
        cx.notify();
    }

    fn cast_command(&mut self, command: Command, cx: &mut Context<Self>) {
        if let Some(session) = &self.cast.session {
            session.send(command);
        } else if let Some(airplay) = &self.cast.airplay {
            airplay.send(command);
        }
        cx.notify();
    }

    /// Ends the session and goes on here where the device was.
    fn stop_casting(&mut self, cx: &mut Context<Self>) {
        let (played, now, position) = if let Some(session) = self.cast.session.take() {
            session.send(Command::Stop);
            let position = session.status().position;
            (session.media, self.cast_media(), position)
        } else if let Some(airplay) = self.cast.airplay.take() {
            let position = airplay.status().position;
            (airplay.media.clone(), self.airplay_media(), position)
        } else {
            return;
        };
        if !played.live && now.is_some_and(|media| media.url == played.url) {
            self.player.seek_absolute(position);
        }
        self.close_cast_dialog(cx);
    }

    pub(crate) fn cast_button(&self, id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let casting = self.is_casting();
        crate::components::icon_toggle_button(
            id,
            icons::Icon::Cast,
            14.0,
            casting,
            Some(tr(self.settings.language, "cast.title").into()),
            cx.listener(|this, _, window, cx| this.open_cast_dialog(window, cx)),
        )
    }

    pub(crate) fn render_cast_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.cast.open {
            return None;
        }
        let lang = self.settings.language;
        let airplay = self.cast.airplay.as_ref();
        let content = if let Some(session) = &self.cast.session {
            let (media, status) = (&session.media, session.status());
            let volume = Some(status.volume);
            self.render_cast_controls(&session.device, media, status, volume, cx)
        } else if let Some(airplay) = airplay.filter(|airplay| airplay.is_connected()) {
            self.render_cast_controls("AirPlay", &airplay.media, airplay.status(), None, cx)
        } else {
            self.render_cast_devices(cx)
        };
        Some(
            div()
                .id("cast-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x000000aa))
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| this.close_cast_dialog(cx)))
                .child(
                    div()
                        .id("cast-card")
                        .w(px(380.0))
                        .max_w_full()
                        .p_5()
                        .rounded_2xl()
                        .bg(rgb(BG_ELEVATED))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .text_color(rgb(TEXT_PRIMARY))
                        .flex()
                        .flex_col()
                        .gap_4()
                        // Clicks inside must not reach the backdrop.
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .child(tr(lang, "cast.title")),
                                )
                                .child(
                                    div()
                                        .id("cast-close")
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                        .cursor_pointer()
                                        .text_color(rgb(TEXT_MUTED))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_cast_dialog(cx);
                                        }))
                                        .child(icons::icon(icons::Icon::X, 14.0)),
                                ),
                        )
                        .child(content),
                )
                .into_any_element(),
        )
    }

    fn render_cast_devices(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let airplay = self.cast.airplay.as_ref().map(|it| self.render_airplay(it));
        if self.cast_media().is_none() {
            // Only AirPlay sends files of this computer.
            return airplay
                .unwrap_or_else(|| message(tr(lang, "cast.not_possible")).into_any_element());
        }
        let both = airplay.is_some();
        let devices = self.cast.devices.iter().enumerate().map(|(index, device)| {
            let target = device.clone();
            div()
                .id(("cast-device", index))
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(BG_BUTTON))
                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                .cursor_pointer()
                .text_sm()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_casting(target.clone(), cx);
                }))
                .child(icons::icon(icons::Icon::Cast, 16.0))
                .child(div().min_w_0().truncate().child(single_line(&device.name)))
        });
        let list = div()
            .flex()
            .flex_col()
            .gap_2()
            .children(airplay)
            .when(both, |el| {
                el.child(
                    div()
                        .pt_3()
                        .border_t_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Chromecast"),
                )
            })
            .children(devices.collect::<Vec<_>>());
        let state = if self.cast.searching {
            Some("cast.searching")
        } else if self.cast.search_failed {
            Some("cast.search_failed")
        } else if self.cast.devices.is_empty() {
            Some("cast.none_found")
        } else {
            None
        };
        list.children(state.map(|key| message(tr(lang, key))))
            .child(message(tr(lang, "cast.note")))
            .when(!self.cast.searching, |el| {
                el.child(action_button(
                    "cast-again",
                    tr(lang, "cast.search_again"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, cx| this.search_cast_devices(cx)),
                ))
            })
            .into_any_element()
    }

    fn render_airplay(&self, airplay: &AirPlay) -> AnyElement {
        let lang = self.settings.language;
        let state = if let Some(error) = airplay.error() {
            tf(lang, "cast.failed", &[&error])
        } else if airplay.is_connecting() {
            tr(lang, "cast.connecting").to_string()
        } else if airplay.was_lost() {
            tr(lang, "cast.lost").to_string()
        } else {
            tr(lang, "cast.airplay_note").to_string()
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("AirPlay"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(32.0))
                            .child(div().size_full().child(airplay.picker())),
                    )
                    .child(message(state).flex_1().min_w_0()),
            )
            .into_any_element()
    }

    /// `volume` is None where the device has only its own control.
    fn render_cast_controls(
        &self,
        device: &str,
        media: &CastMedia,
        status: Status,
        volume: Option<f32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let state = if status.is_silent() {
            tr(lang, "cast.silent").to_string()
        } else {
            match &status.phase {
                Phase::Connecting => tr(lang, "cast.connecting").to_string(),
                Phase::Loading => tr(lang, "cast.loading").to_string(),
                Phase::Playing => tr(lang, "cast.playing").to_string(),
                Phase::Paused => tr(lang, "cast.paused").to_string(),
                Phase::Ended => tr(lang, "cast.ended").to_string(),
                Phase::Failed(reason) => tf(lang, "cast.failed", &[reason]),
            }
        };
        let time = match status.duration {
            Some(duration) => format!(
                "{} / {}",
                format_time(status.position),
                format_time(duration)
            ),
            None if media.live => tr(lang, "live.badge").to_string(),
            None => format_time(status.position),
        };
        let over = status.is_over();
        let ready = matches!(
            status.phase,
            Phase::Playing | Phase::Paused | Phase::Loading
        );
        let button = |id: &'static str, icon, command: Command| {
            div()
                .id(id)
                .p_2()
                .rounded_md()
                .bg(rgb(BG_BUTTON))
                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.cast_command(command, cx)))
                .child(icons::icon(icon, 16.0))
        };
        let (main_icon, main_command) = if status.phase == Phase::Paused {
            (icons::Icon::Play, Command::Play)
        } else {
            (icons::Icon::Pause, Command::Pause)
        };
        let back = Command::Seek((status.position - SKIP_SECS).max(0.0));
        let end = status.duration.unwrap_or(f64::MAX);
        let forward = Command::Seek((status.position + SKIP_SECS).min(end));
        let controls = div()
            .flex()
            .items_center()
            .gap_2()
            .when(!media.live, |el| {
                el.child(button("cast-back", icons::Icon::RotateCcw, back))
            })
            .child(button("cast-main", main_icon, main_command))
            .when(!media.live, |el| {
                el.child(button("cast-forward", icons::Icon::RotateCw, forward))
            })
            .when_some(volume, |el, volume| {
                let quieter = Command::Volume((volume - VOLUME_STEP).max(0.0));
                let louder = Command::Volume((volume + VOLUME_STEP).min(1.0));
                el.child(div().flex_1())
                    .child(button("cast-quieter", icons::Icon::ChevronDown, quieter))
                    .child(message(format!("{:.0} %", volume * 100.0)))
                    .child(button("cast-louder", icons::Icon::ChevronUp, louder))
            });
        let share = status
            .duration
            .map_or(0.0, |all| (status.position / all).clamp(0.0, 1.0) as f32);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_sm().line_clamp(2).child(media.title.clone()))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_3()
                    .child(message(format!("{}: {state}", single_line(device))))
                    .child(message(time).flex_shrink_0()),
            )
            .when(ready && status.duration.is_some(), |el| {
                el.child(
                    div().h(px(3.0)).rounded_full().bg(rgb(BG_BUTTON)).child(
                        div()
                            .h_full()
                            .rounded_full()
                            .w(gpui::relative(share))
                            .bg(rgb(accent::fill())),
                    ),
                )
            })
            .when(ready, |el| el.child(controls))
            .child(if over {
                action_button(
                    "cast-other",
                    tr(lang, "cast.search_again"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, window, cx| {
                        this.cast.session = None;
                        this.cast.airplay = None;
                        this.open_cast_dialog(window, cx);
                    }),
                )
            } else {
                action_button(
                    "cast-stop",
                    tr(lang, "cast.stop"),
                    ButtonVariant::Destructive,
                    cx.listener(|this, _, _, cx| this.stop_casting(cx)),
                )
            })
            .into_any_element()
    }
}
