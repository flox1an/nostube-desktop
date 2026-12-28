/// Like the standard macro, which panics when stderr cannot be written to, for example because
/// the terminal is gone. Declared before the modules, so that all of them use it.
#[cfg(not(test))]
macro_rules! eprintln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

mod accent;
mod airplay;
mod animated_image;
mod app;
mod app_menu;
mod audio;
mod audio_latency;
mod blossom;
mod blossom_discovery;
mod cast;
mod chat_images;
mod community;
#[cfg(test)]
mod community_acceptance_tests;
mod community_ui;
mod community_views;
mod components;
mod crash_report;
mod file_associations;
mod gpu_video;
mod i18n;
mod icons;
mod image_cache;
mod keychain;
mod live;
mod local_file;
mod local_relay;
mod markdown;
mod media_cache;
mod media_url;
mod moderation;
mod mpv_player;
mod nip05;
mod nip46;
mod nostr_feed;
mod paths;
mod persist;
mod profiles;
mod saved_videos;
mod settings;
mod settings_ui;
mod startup;
mod stderr_log;
mod system_playback;
mod text_edit;
mod ui_controls;
mod update_check;
mod video_proxy;
mod video_ref;
mod watch_history;
mod window_fit;
mod window_top;
mod zaps;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, FocusHandle, FontWeight, KeyBinding,
    KeyDownEvent, Menu, MenuItem, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, Pixels, QuitMode, RenderImage, ScrollEvent, ScrollHandle, SharedString,
    SystemMenuType, Task, TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds,
    WindowControlArea, WindowHandle, WindowOptions, actions, canvas, div, img, point, prelude::*,
    px, relative, rgb, rgba, size,
};
use gpui_platform::application;
use smallvec::smallvec;
use tokio::sync::{Semaphore, mpsc, oneshot};

use app::image_loader::{ImageSlot, Images};
use i18n::{Language, tf, tr};
use mpv_player::{MpvPlayer, PlaybackState};
use nip46::{Nip46Session, PairingAttempt};
use nostr::prelude::{PublicKey as Nip46PublicKey, ToBech32};
use nostr_feed::{
    AuthorCatalog, AuthorPlaylist, AuthorProfile, ImageKind, SearchDate, SearchDuration,
    SearchFeature, SearchOptions, SearchSafety, SearchSort, SearchType, VideoItem, VideoVariant,
};
use settings::{AppSettings, NsfwFilter};
use settings_ui::SettingsWindow;
use watch_history::WatchHistory;

pub(crate) use app::models::*;
pub(crate) use app::video_helpers::*;

actions!(
    nostube,
    [
        OpenSettings,
        CloseWindow,
        QuitApp,
        PastePlayAction,
        RefreshFeedAction,
        TogglePlayPauseAction,
        ToggleMuteAction,
        ToggleInfoSidebarAction,
        ToggleBrowseGridAction,
        ToggleFullscreenAction,
        ToggleKeepOnTopAction,
        ToggleMiniPlayerAction,
        CastAction,
        FocusSearchAction,
        OpenAccountAction,
        ShowShortcutsAction,
        ShowSystemEmojiAction,
    ]
);

const APP_NAME: &str = "nostube";
/// Mostly a matter of graphics drivers, which look different on Linux.
const WINDOW_ERROR: &str = if cfg!(target_os = "linux") {
    "startup.no_window_linux"
} else {
    "startup.no_window"
};
const FETCH_VIDEO_LIMIT: usize = 30;
const SEARCH_RESULT_LIMIT: usize = 50;
const SEARCH_INPUT_MAX_CHARS: usize = 256;
const SEARCH_INPUT_OPTIONS: text_edit::TextInputOptions = text_edit::TextInputOptions {
    multiline: false,
    max_chars: Some(SEARCH_INPUT_MAX_CHARS),
};
const RELATED_VIDEO_LIMIT: usize = 12;
const MAX_CONCURRENT_IMAGES: usize = 6;
const FRAME_POLL_INTERVAL: Duration = Duration::from_millis(16);
const FULLSCREEN_HIDE_DELAY: Duration = Duration::from_millis(1300);
const CHROME_FADE_DURATION: Duration = Duration::from_millis(280);
const NOTICE_DURATION: Duration = Duration::from_secs(4);
const SPEED_STEPS: &[f64] = &[1.0, 1.25, 1.5, 2.0, 0.5];

// Re-exported from `ui_controls` so the app shares a single palette source of truth.
const BG_CANVAS: u32 = 0x000000;
/// Frame colour around the Shorts player.
const SHORTS_FRAME_BG: u32 = 0x07070b;
const BG_CHROME: u32 = 0x121218;
const BG_SIDEBAR: u32 = 0x13131a;
const BG_ELEVATED: u32 = 0x16161e;
pub(crate) const BG_CARD: u32 = ui_controls::CARD_BG;
pub(crate) const BG_CARD_HOVER: u32 = 0x20202d;
const BG_ACTIVE_ROW: u32 = 0x1e1e2b;
const BG_BUTTON: u32 = 0x1d1d27;
const BG_BUTTON_HOVER: u32 = 0x282836;
const BORDER_SUBTLE: u32 = 0x23232f;
const TEXT_PRIMARY: u32 = ui_controls::TEXT_PRIMARY;
const TEXT_SECONDARY: u32 = ui_controls::TEXT_SECONDARY;
const TEXT_MUTED: u32 = ui_controls::TEXT_MUTED;
const TEXT_ERROR: u32 = 0xf87171;

pub(crate) struct NosTubeApp {
    runtime: Arc<tokio::runtime::Runtime>,
    video_proxy: Option<video_proxy::VideoProxy>,
    player: MpvPlayer,
    focus_handle: FocusHandle,
    grid_scroll_handle: ScrollHandle,
    author_full_scroll_handle: ScrollHandle,
    info_scroll_handle: ScrollHandle,
    live_chat_scroll_handle: ScrollHandle,
    /// Category of the open emoji panel below the chat input.
    chat_emoji_category: Option<usize>,
    /// Category of the open emoji panel below the comment input.
    comment_emoji_category: Option<usize>,
    live_chat_jump: Option<community_views::ChatJump>,
    /// Receives new chat messages; dropping it ends the subscription.
    _live_chat_task: Option<Task<()>>,
    // Feed & shared image cache
    videos: Vec<VideoItem>,
    shorts_videos: Vec<VideoItem>,
    shorts_loading: bool,
    shorts_error: Option<String>,
    /// `until` cursor for the next Shorts page (from what is shown), None = not pageable yet.
    shorts_cursor_until: Option<u64>,
    shorts_loading_more: bool,
    shorts_exhausted: bool,
    /// Bumped whenever the Shorts list is replaced, so stale next-page results are dropped.
    shorts_generation: u64,
    shorts_grid_scroll_handle: ScrollHandle,
    page_scroll_handles: app::keyboard_scroll::PageScrollHandles,
    card_nav: app::card_nav::CardNav,
    shortcuts_open: bool,
    updates: app::update_notice::UpdateNotice,
    _shorts_more_task: Option<Task<()>>,
    /// Next result offset for paging service search/tag lists; None = not pageable.
    search_offset: Option<usize>,
    /// Local-relay filter of the current offline search/tag list, paged via `feed_cursor_until`.
    offline_search_filter: Option<nostr_sdk::prelude::Filter>,
    images: Images,
    image_result_tx: mpsc::UnboundedSender<app::image_loader::ImageResult>,
    image_semaphore: Arc<Semaphore>,
    feed_loading: bool,
    feed_error: Option<String>,
    feed_cursor_until: Option<u64>,
    feed_loading_more: bool,
    feed_exhausted: bool,
    browse_mode: BrowseMode,
    search_input: text_edit::TextEditBuffer,
    search_focused: bool,
    /// Caret blink phase last rendered; the poll loop re-renders when it flips.
    caret_phase: bool,
    /// Aspect ratio the window is currently locked to ("Lock player size to video").
    locked_window_aspect: Option<f32>,
    /// Opacity last applied to the native title bar buttons.
    window_buttons_opacity: f32,
    search_options: SearchOptions,
    /// Set while the Shorts page put its filter on the search: the type it replaced.
    shorts_filter_replaced: Option<SearchType>,
    search_filters_open: bool,
    list_generation: u64,
    // Related videos & local watch history
    related_videos: Arc<Vec<VideoItem>>,
    related_loading: bool,
    related_error: Option<String>,
    related_for_video_id: Option<String>,
    related_generation: u64,
    history: WatchHistory,
    last_history_save: Instant,
    last_history_tick: Instant,
    last_shorts_wheel: Instant,
    /// 1 or -1: which way the user went through the Shorts last.
    shorts_direction: isize,
    /// The window stays in front of other apps. Off again after a restart.
    keep_on_top: bool,
    mini_window_active: bool,
    normal_window_frame: Option<window_fit::WindowRect>,
    mini_window_frame: Option<window_fit::WindowRect>,
    normal_window_size: Option<gpui::Size<Pixels>>,
    mini_return_mode: Option<MainViewMode>,
    last_window_bounds: Option<Bounds<Pixels>>,
    last_session_json: Option<Vec<u8>>,
    last_session_save: Instant,
    shorts_preload: app::shorts_preload::ShortsPreload,
    // NIP-46 remote signer account
    account_session: Option<Nip46Session>,
    /// Private mute-list ciphertext last sent to the signer for decryption.
    pub(crate) private_mutes_decrypted_for: Option<String>,
    session_state: community::session::SessionState,
    community: community_ui::CommunityUiState,
    profiles: profiles::Profiles,
    personal_scores: moderation::trust_cache::PersonalScores,
    local: local_relay::LocalState,
    account_signer_online: Option<bool>,
    /// Open introduction for new installations.
    onboarding: Option<app::onboarding::OnboardingStep>,
    login_panel_open: bool,
    profile_panel_open: bool,
    delivery_panel_open: bool,
    unfinished_deliveries: community::delivery::Unfinished<community_views::FinishDelivery>,
    login_reason: Option<LoginReason>,
    login_details_open: bool,
    login_phase: LoginPhase,
    login_uri: Option<String>,
    login_qr: Option<Arc<RenderImage>>,
    login_generation: u64,
    login_cancel: Option<Arc<AtomicBool>>,
    // Playback state
    selected_video: Option<VideoItem>,
    /// Video frames are painted by this sibling layer behind the app (see `video_layer`).
    video_layer: gpui::Entity<app::video_layer::VideoLayer>,
    /// Bounds of the on-screen video canvas, published during prepaint for the layer.
    video_viewport: app::video_layer::SharedViewport,
    /// Whether the layer holds a frame for the current video (poster/buffering UI).
    has_video_frame: bool,
    /// Evicted thumbnails to release from the GPU atlas on the next render.
    stale_frames: Vec<Arc<RenderImage>>,
    playback: PlaybackState,
    system: app::system_playback::SystemPlayback,
    eof_advanced: bool,
    last_video_load: Instant,
    // Hybrid Player-First navigation & author/playlist state
    main_view_mode: MainViewMode,
    /// Last (video on stage, window inactive) pair sent to the sync plan.
    sync_view: (bool, bool),
    /// No window of the app is active (settings window counts as active).
    window_inactive: bool,
    active_queue: ActiveQueue,
    author_catalog: Option<AuthorCatalog>,
    active_author_pubkey: Option<String>,
    author_loading: bool,
    author_error: Option<String>,
    // Layout / fullscreen state
    show_info_sidebar: bool,
    right_sidebar_tab: RightSidebarTab,
    playback_details_open: bool,
    description_expanded: bool,
    info_more_menu_open: bool,
    subtitle_menu_open: bool,
    quality_menu_open: bool,
    audio_menu_open: bool,
    selected_variant_url: Option<String>,
    /// Files currently dragged over the window from another application.
    dragged_files: Option<gpui::ExternalPaths>,
    live_status_filter: LiveStatusFilter,
    live_filter_open: bool,
    error_details_open: bool,
    saved_fullscreen_sidebars: Option<(bool, RightSidebarTab)>,
    settled_grid_width: Option<f32>,
    pending_grid_width: Option<f32>,
    _grid_resize_task: Option<Task<()>>,
    /// The mini player's picture was closed; it returns after the next visit to the player.
    mini_player_hidden: bool,
    nav_back_stack: Vec<NavSnapshot>,
    is_fullscreen: bool,
    chrome_visible: bool,
    chrome_opacity: f32,
    last_window_title: String,
    last_mouse_move: Instant,
    notice: Option<(String, Instant)>,
    // Bounds trackers & drag state for exact seeking & volume scrubbing
    progress_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    volume_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    dragging_seek: bool,
    seek_preview_secs: Option<f64>,
    last_sent_seek_secs: Option<f64>,
    hover_seek_frac: Option<f32>,
    last_drag_seek: Instant,
    dragging_volume: bool,
    /// While the right panel is resized: its width minus the cursor's distance to the
    /// right window edge.
    right_panel_drag: Option<f32>,
    // Settings state (opened in its own native macOS window)
    pub(crate) settings: AppSettings,
    settings_window: Option<WindowHandle<SettingsWindow>>,
    zaps: app::zaps::ZapState,
    library: app::library_lists::LibraryState,
    alerts: app::channel_alerts::AlertState,
    cast: app::cast_dialog::CastState,
    audio: app::audio_view::AudioUiState,
    share_dialog: Option<app::share_dialog::ShareDialogState>,
    nip05_cache: nip05::Nip05Cache,
    blossom_failover: blossom_discovery::BlossomFailoverState,
    /// Picture links the user asked to see although their author is not trusted.
    revealed_images: std::collections::HashSet<String>,
    _open_settings_task: Option<Task<()>>,
    // Files queued via CLI args or OS open-file events (Finder double-click / "Open With")
    pending_open_files: Arc<std::sync::Mutex<Vec<std::path::PathBuf>>>,
    _local_audio_task: Option<Task<()>>,
    // Background task handles
    _feed_task: Option<Task<()>>,
    _load_more_task: Option<Task<()>>,
    _image_task: Option<Task<()>>,
    _author_task: Option<Task<()>>,
    _playlist_task: Option<Task<()>>,
    /// Loads the videos of the user's playlists and likes.
    _library_task: Option<Task<()>>,
    _nip19_task: Option<Task<()>>,
    _related_task: Option<Task<()>>,
    _login_task: Option<Task<()>>,
    _profile_task: Option<Task<()>>,
    _ping_task: Option<Task<()>>,
    _poll_task: Option<Task<()>>,
}

impl NosTubeApp {
    fn new(
        runtime: Arc<tokio::runtime::Runtime>,
        player: MpvPlayer,
        settings: AppSettings,
        pending_open_files: Arc<std::sync::Mutex<Vec<std::path::PathBuf>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        media_cache::MediaCache::global().set_max_size_bytes(settings.max_cache_size_bytes());
        let video_proxy = match video_proxy::VideoProxy::start(
            &runtime,
            media_cache::MediaCache::global().clone(),
        ) {
            Ok(proxy) => {
                eprintln!("[video_proxy] listening on 127.0.0.1:{}", proxy.port());
                Some(proxy)
            }
            Err(err) => {
                eprintln!("[video_proxy] failed to start loopback proxy: {err}");
                None
            }
        };
        // mpv needs its output window before the first file loads (see `gpu_video::windows`).
        #[cfg(target_os = "windows")]
        if let Some(gpu) = player.gpu_video() {
            gpu.attach(window);
        }
        let initial_state = player.state();
        let video_viewport: app::video_layer::SharedViewport = Rc::new(Cell::new(None));
        let video_layer = {
            let viewport = video_viewport.clone();
            let gpu = player.gpu_video();
            cx.new(|_| app::video_layer::VideoLayer::new(viewport, gpu))
        };
        let (image_result_tx, image_result_rx) = mpsc::unbounded_channel();

        let mut app = Self {
            runtime,
            video_proxy,
            player,
            focus_handle,
            grid_scroll_handle: ScrollHandle::new(),
            author_full_scroll_handle: ScrollHandle::new(),
            info_scroll_handle: ScrollHandle::new(),
            live_chat_scroll_handle: ScrollHandle::new(),
            chat_emoji_category: None,
            comment_emoji_category: None,
            live_chat_jump: None,
            _live_chat_task: None,
            videos: Vec::new(),
            shorts_videos: Vec::new(),
            shorts_loading: false,
            shorts_error: None,
            shorts_cursor_until: None,
            shorts_loading_more: false,
            shorts_exhausted: false,
            shorts_generation: 0,
            shorts_grid_scroll_handle: ScrollHandle::new(),
            page_scroll_handles: Default::default(),
            card_nav: Default::default(),
            shortcuts_open: false,
            updates: app::update_notice::UpdateNotice::load(),
            _shorts_more_task: None,
            search_offset: None,
            offline_search_filter: None,
            images: Images::default(),
            image_result_tx,
            image_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_IMAGES)),
            feed_loading: false,
            feed_error: None,
            feed_cursor_until: None,
            feed_loading_more: false,
            feed_exhausted: false,
            browse_mode: BrowseMode::Feed,
            search_input: text_edit::TextEditBuffer::new(),
            search_focused: false,
            caret_phase: false,
            locked_window_aspect: None,
            window_buttons_opacity: 1.0,
            search_options: SearchOptions::default(),
            shorts_filter_replaced: None,
            search_filters_open: false,
            list_generation: 0,
            related_videos: Arc::default(),
            related_loading: false,
            related_error: None,
            related_for_video_id: None,
            related_generation: 0,
            history: WatchHistory::load(),
            last_history_save: Instant::now(),
            last_history_tick: past_instant(Duration::from_secs(2)),
            last_shorts_wheel: past_instant(Duration::from_secs(1)),
            shorts_direction: 1,
            keep_on_top: false,
            mini_window_active: false,
            normal_window_frame: None,
            mini_window_frame: None,
            normal_window_size: None,
            mini_return_mode: None,
            last_window_bounds: None,
            last_session_json: None,
            last_session_save: Instant::now(),
            shorts_preload: Default::default(),
            account_session: None,
            private_mutes_decrypted_for: None,
            session_state: community::session::SessionState::guest(),
            community: community_ui::CommunityUiState::load(),
            profiles: Default::default(),
            personal_scores: moderation::trust_cache::PersonalScores::load(),
            revealed_images: Default::default(),
            local: Default::default(),
            account_signer_online: None,
            onboarding: None,
            login_panel_open: false,
            profile_panel_open: false,
            delivery_panel_open: false,
            unfinished_deliveries: Default::default(),
            login_reason: None,
            login_details_open: false,
            login_phase: LoginPhase::Idle,
            login_uri: None,
            login_qr: None,
            login_generation: 0,
            login_cancel: None,
            selected_video: None,
            video_layer,
            video_viewport,
            has_video_frame: false,
            stale_frames: Vec::new(),
            playback: initial_state,
            system: app::system_playback::SystemPlayback::new(window, cx),
            eof_advanced: false,
            last_video_load: Instant::now(),
            main_view_mode: MainViewMode::BrowseGrid,
            sync_view: (false, false),
            window_inactive: false,
            active_queue: ActiveQueue::GlobalFeed,
            author_catalog: None,
            active_author_pubkey: None,
            author_loading: false,
            author_error: None,
            show_info_sidebar: false,
            right_sidebar_tab: RightSidebarTab::Info,
            playback_details_open: false,
            description_expanded: false,
            info_more_menu_open: false,
            subtitle_menu_open: false,
            quality_menu_open: false,
            audio_menu_open: false,
            selected_variant_url: None,
            dragged_files: None,
            live_status_filter: LiveStatusFilter::default(),
            live_filter_open: false,
            error_details_open: false,
            saved_fullscreen_sidebars: None,
            settled_grid_width: None,
            pending_grid_width: None,
            _grid_resize_task: None,
            mini_player_hidden: false,
            nav_back_stack: Vec::new(),
            is_fullscreen: window.is_fullscreen(),
            chrome_visible: true,
            chrome_opacity: 1.0,
            last_window_title: APP_NAME.to_string(),
            last_mouse_move: Instant::now(),
            notice: None,
            progress_bounds: Rc::new(Cell::new(None)),
            volume_bounds: Rc::new(Cell::new(None)),
            dragging_seek: false,
            seek_preview_secs: None,
            last_sent_seek_secs: None,
            hover_seek_frac: None,
            last_drag_seek: Instant::now(),
            dragging_volume: false,
            right_panel_drag: None,
            settings,
            settings_window: None,
            zaps: Default::default(),
            library: Default::default(),
            alerts: app::channel_alerts::AlertState::load(),
            cast: Default::default(),
            audio: Default::default(),
            share_dialog: None,
            nip05_cache: nip05::Nip05Cache::load(),
            blossom_failover: blossom_discovery::BlossomFailoverState::default(),
            _open_settings_task: None,
            pending_open_files,
            _local_audio_task: None,
            _feed_task: None,
            _load_more_task: None,
            _image_task: None,
            _author_task: None,
            _playlist_task: None,
            _library_task: None,
            _nip19_task: None,
            _related_task: None,
            _login_task: None,
            _profile_task: None,
            _ping_task: None,
            _poll_task: None,
        };
        app.community.moderation_policy.nsfw_filter = app.settings.nsfw_filter;
        app.start_image_receiver(image_result_rx, cx);
        app.start_local(cx);
        app.load_moderation_presets(cx);
        app.refresh_feed(cx);
        app.restore_account_session(cx);
        let initial_files: Vec<std::path::PathBuf> = app
            .pending_open_files
            .lock()
            .ok()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default();
        let has_initial_files = !initial_files.is_empty();
        app.start_onboarding(has_initial_files, cx);
        app.open_local_files(initial_files, cx);
        app.restore_saved_session(has_initial_files, window, cx);
        app.start_poll_loop(cx);
        app.announce_crash_report(cx);
        app.start_update_checks(cx);
        app.start_channel_alerts(cx);
        app
    }

    pub(crate) fn set_notice(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.notice = Some((message.into(), Instant::now() + NOTICE_DURATION));
        cx.notify();
    }

    /// Runs an async job on the Tokio runtime and applies its result on the GPUI foreground thread.
    #[allow(dead_code)]
    pub(crate) fn spawn_tokio_update<T, Fut, F>(&self, fut: Fut, on_done: F, cx: &mut Context<Self>)
    where
        T: Send + 'static,
        Fut: std::future::Future<Output = T> + Send + 'static,
        F: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let _ = tx.send(fut.await);
        });
        cx.spawn(async move |this, cx| {
            let Ok(value) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                on_done(this, value, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn note_user_activity(&mut self) {
        self.last_mouse_move = Instant::now();
        self.chrome_visible = true;
        self.chrome_opacity = 1.0;
    }
}

impl Render for NosTubeApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        app::render_stats::tick("NosTubeApp");
        self.render_app_shell(window, cx)
    }
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;

/// Key combination with Cmd on macOS and Ctrl elsewhere, where Super belongs to the desktop.
#[cfg(target_os = "macos")]
macro_rules! shortcut {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! shortcut {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}

fn main() {
    stderr_log::init();
    crash_report::install();
    startup::choose_tls();
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap_or_else(|err| startup::fail("startup.no_runtime", &err.to_string())),
    );

    let new_installation = app::onboarding::is_new_installation();
    local_relay::init();
    let mut settings = AppSettings::load();
    if new_installation {
        app::onboarding::prepare(&mut settings);
    }
    nostr_feed::set_search_service_url(&settings.search_service_url);
    nostr_feed::set_image_proxy_url(&settings.image_proxy_url);
    media_url::set_own_servers(&settings.active_blossom_servers());
    accent::set(settings.accent());
    let lang = settings.language;
    startup::set_language(lang);

    let player = (!gpu_video::NEEDS_WINDOW).then(|| create_player(&settings, None));

    let pending_open_files: Arc<std::sync::Mutex<Vec<std::path::PathBuf>>> =
        Arc::new(std::sync::Mutex::new(collect_cli_video_paths()));
    let pending_for_urls = pending_open_files.clone();
    let pending_for_app = pending_open_files.clone();

    // Before GPUI starts, which takes an inherited connection out of the environment.
    #[cfg(target_os = "linux")]
    let x11_fallback = startup::x11_fallback();
    let app = application()
        .with_assets(icons::EmbeddedAssets)
        .with_quit_mode(QuitMode::LastWindowClosed);
    #[cfg(target_os = "linux")]
    let app = match x11_fallback {
        Some(request) => app.with_windowing(request),
        None => app,
    };
    app.on_open_urls(move |urls| {
        let paths: Vec<std::path::PathBuf> = urls
            .into_iter()
            .filter_map(|raw| {
                if let Ok(parsed) = url::Url::parse(&raw)
                    && parsed.scheme() == "file"
                {
                    parsed.to_file_path().ok()
                } else {
                    let path = std::path::PathBuf::from(raw);
                    path.is_file().then_some(path)
                }
            })
            .filter(|path| path.is_file() && file_associations::is_playable_path(path))
            .collect();
        if !paths.is_empty()
            && let Ok(mut queue) = pending_for_urls.lock()
        {
            queue.extend(paths);
        }
    });
    app.run(move |cx: &mut App| {
        #[cfg(target_os = "linux")]
        if cx.compositor_name() == "headless" {
            // GPUI would go on with an invisible window.
            startup::fail("startup.no_display", "");
        }

        cx.on_action(|_: &QuitApp, cx| cx.quit());
        let app_for_quit: Arc<std::sync::Mutex<Option<gpui::WeakEntity<NosTubeApp>>>> =
            Arc::new(std::sync::Mutex::new(None));
        let quit_slot = app_for_quit.clone();
        // State files are written on a background thread; flush latest session before exiting.
        cx.on_app_quit(move |cx| {
            let weak = quit_slot.lock().ok().and_then(|g| g.clone());
            if let Some(weak) = weak {
                let _ = weak.update(cx, |app, _| app.save_session_now(None));
            }
            async { persist::flush() }
        })
        .detach();
        cx.bind_keys([
            KeyBinding::new(shortcut!(","), OpenSettings, None),
            KeyBinding::new(shortcut!("."), OpenSettings, None),
            KeyBinding::new(shortcut!("w"), CloseWindow, None),
            KeyBinding::new(shortcut!("q"), QuitApp, None),
            KeyBinding::new(shortcut!("r"), RefreshFeedAction, None),
            KeyBinding::new(shortcut!("f"), FocusSearchAction, None),
            KeyBinding::new(shortcut!("i"), ToggleInfoSidebarAction, None),
            KeyBinding::new(shortcut!("g"), ToggleBrowseGridAction, None),
            KeyBinding::new(shortcut!("shift-m"), ToggleMiniPlayerAction, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-ctrl-f", ToggleFullscreenAction, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-ctrl-space", ShowSystemEmojiAction, None),
            KeyBinding::new("f11", ToggleFullscreenAction, None),
        ]);
        cx.set_menus(app_menu::menus(lang, false, false));

        #[cfg(target_os = "macos")]
        set_macos_dock_icon();

        let bounds = Bounds::centered(None, size(px(1320.0), px(840.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(APP_NAME.into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.0), px(12.0))),
            }),
            focus: true,
            // Room for the mini audio player.
            window_min_size: Some(size(px(240.0), px(app::audio_layout::MIN_WINDOW_HEIGHT))),
            // The GPU video output sits underneath the window; see `video_layer`.
            window_background: if cfg!(not(target_os = "macos"))
                && player.as_ref().map_or_else(
                    || gpu_video::is_expected(cx.compositor_name()),
                    |p| p.gpu_video().is_some(),
                ) {
                gpui::WindowBackgroundAppearance::Transparent
            } else {
                gpui::WindowBackgroundAppearance::Opaque
            },
            // Same name as the desktop entry; Linux window rules match on it.
            app_id: Some("be.nostu.native".into()),
            ..Default::default()
        };

        let runtime = runtime.clone();
        let pending_for_window = pending_for_app.clone();
        let window = cx.open_window(options, move |window, cx| {
            let player = player.unwrap_or_else(|| create_player(&settings, Some(window)));
            let app = cx.new(|cx| {
                NosTubeApp::new(runtime, player, settings, pending_for_window, window, cx)
            });
            if let Ok(mut slot) = app_for_quit.lock() {
                *slot = Some(app.downgrade());
            }
            // Otherwise an open settings window would keep the video playing out of sight.
            let main_window = window.window_handle().window_id();
            let app_on_close = app.clone();
            cx.on_window_closed(move |cx, closed| {
                if closed == main_window {
                    app_on_close.update(cx, |app, _| app.save_session_now(None));
                    cx.quit();
                }
            })
            .detach();
            let layer = app.read(cx).video_layer.clone();
            cx.new(|_| app::video_layer::AppWindowRoot::new(app, layer))
        });
        cx.spawn(async move |_| {
            // Without Vulkan on Linux, for example. Don't linger without a window.
            match window.await {
                Ok(_) => startup::window_opened(),
                Err(err) => startup::fail(WINDOW_ERROR, &format!("{err:#}")),
            }
        })
        .detach();

        cx.activate(true);
    });
}

/// `ago` before now, or now if the system has not been running for that long.
fn past_instant(ago: Duration) -> Instant {
    let now = Instant::now();
    now.checked_sub(ago).unwrap_or(now)
}

fn create_player(settings: &AppSettings, window: Option<&Window>) -> MpvPlayer {
    match MpvPlayer::new(gpu_video::create(window)) {
        Ok(player) => {
            player.set_volume(settings.default_volume);
            player.set_audio_offset(settings.audio_offset_secs());
            player.set_loudness_normalization(settings.loudness_normalization);
            player
        }
        Err(err) => {
            startup::fail("startup.no_player", &err.to_string());
        }
    }
}

fn collect_cli_video_paths() -> Vec<std::path::PathBuf> {
    std::env::args_os()
        .skip(1)
        .filter_map(|arg| {
            // macOS LaunchServices passes `-psn_...` when launching GUI apps from Finder.
            if let Some(s) = arg.to_str()
                && s.starts_with("-psn_")
            {
                return None;
            }
            let path = std::path::PathBuf::from(arg);
            (path.is_file() && file_associations::is_playable_path(&path)).then_some(path)
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn set_macos_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(APP_ICON_PNG);
    if let Some(icon) = NSImage::initWithData(NSImage::alloc(), &data) {
        let app = NSApplication::sharedApplication(mtm);
        unsafe {
            app.setApplicationIconImage(Some(&icon));
        }
    }
}
