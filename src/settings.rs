use crate::i18n::Language;
use nostr_sdk::prelude::PublicKey;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

const DEFAULT_VOLUME: f64 = 80.0;
pub const DEFAULT_RIGHT_PANEL_WIDTH: f32 = 310.0;
const DEFAULT_MAX_CACHE_SIZE_MB: u64 = 2048;
pub const MIN_CACHE_SIZE_MB: u64 = 128;
pub const MAX_CACHE_SIZE_MB: u64 = 102_400;
pub const MAX_AUDIO_OFFSET_MS: i32 = 3000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NsfwFilter {
    Hide,
    Warning,
    Show,
}

impl NsfwFilter {
    pub fn search_param(self) -> &'static str {
        match self {
            NsfwFilter::Hide => "hide",
            NsfwFilter::Warning => "warning",
            NsfwFilter::Show => "show",
        }
    }

    pub fn hides(self) -> bool {
        matches!(self, NsfwFilter::Hide)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayEntry {
    pub url: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlossomEntry {
    pub url: String,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchMode {
    Online,
    #[default]
    Offline,
}

/// Whose linked pictures are loaded without a click.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatImages {
    #[default]
    Trusted,
    All,
    Off,
}

/// How the live chat looks. Defaults match the web app, plus avatars.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatAppearance {
    pub font_size: u8,
    pub avatars: bool,
    pub colored_names: bool,
    pub timestamps: bool,
    pub trust_badges: bool,
    /// Hides senders whose known trust score is below this percentage; 0 = off.
    pub min_trust_percent: u8,
    /// Also applies to comments.
    pub images: ChatImages,
}

impl ChatAppearance {
    pub const FONT_SIZES: [u8; 4] = [12, 14, 16, 18];
    pub const MIN_TRUST_PERCENTS: [u8; 4] = [0, 20, 40, 70];

    /// Replaces values the settings window does not offer by their defaults.
    fn sanitize(&mut self) {
        let default = Self::default();
        if !Self::FONT_SIZES.contains(&self.font_size) {
            self.font_size = default.font_size;
        }
        if !Self::MIN_TRUST_PERCENTS.contains(&self.min_trust_percent) {
            self.min_trust_percent = default.min_trust_percent;
        }
    }
}

impl Default for ChatAppearance {
    fn default() -> Self {
        Self {
            font_size: 14,
            avatars: true,
            colored_names: true,
            timestamps: false,
            trust_badges: true,
            min_trust_percent: 0,
            images: ChatImages::Trusted,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// Local Video Feed Relays used to load Home, Shorts, and Live discovery feeds.
    /// Separate from the user's NIP-65 `kind 10002` list.
    pub relays: Vec<RelayEntry>,
    /// Strictly local Private Relays (`wss://` or loopback `ws://127.0.0.1` / `ws://localhost`).
    /// Never published in `kind 10002`; used for encrypted private lists and personal backups.
    pub private_relays: Vec<RelayEntry>,
    pub blossom_servers: Vec<BlossomEntry>,
    pub language: Language,
    pub nsfw_filter: NsfwFilter,
    pub search_mode: SearchMode,
    /// Optional custom base URL for the online search & recommendation service.
    /// Empty or invalid falls back to `nostr_feed::SEARCH_SERVICE_URL`.
    pub search_service_url: String,
    /// Route thumbnails through the Nostube image proxy (smaller WebP previews, author
    /// Blossom lookup, still frames for videos without a thumbnail). Off = only relays
    /// and Blossom servers are contacted for images.
    pub use_image_proxy: bool,
    /// Optional custom base URL for the image proxy service.
    /// Empty or invalid falls back to `nostr_feed::IMGPROXY_BASE_URL`.
    pub image_proxy_url: String,
    /// macOS: size the main window to the playing video's aspect ratio and keep that
    /// ratio while resizing ("Lock player size to video").
    pub lock_player_size_to_video: bool,
    /// Wanted width of the right panel in px; drawn narrower if the window is too small.
    pub right_panel_width: f32,
    /// Chosen accent colour as `#RRGGBB`, `None` for the original one.
    pub accent_color: Option<String>,
    pub chat: ChatAppearance,
    pub preset_pubkey: Option<String>,
    pub daily_grouping: bool,
    pub auto_advance_playlists: bool,
    pub auto_advance_related: bool,
    pub default_volume: f64,
    /// What a click on the zap button sends.
    pub default_zap_sats: u64,
    /// Plays the sound later (positive) or earlier (negative) than the picture.
    pub audio_offset_ms: i32,
    /// Evens out quiet and loud passages via mpv's dynamic audio normalizer.
    pub loudness_normalization: bool,
    pub cache_thumbnails: bool,
    pub cache_videos: bool,
    pub max_cache_size_mb: u64,
    /// Previous default handler bundle IDs per file extension (e.g. "mp4" -> "com.apple.QuickTimePlayerX"),
    /// so disabling NosTube as default restores the user's prior choice.
    pub previous_file_handlers: std::collections::BTreeMap<String, String>,
    /// Local folders scanned incrementally into the SQLite audio catalog.
    pub music_folders: Vec<String>,
    /// Restore the last active view, media item, and playback position when launching.
    pub resume_last_session: bool,
    /// Ask GitHub once a day for a newer release.
    pub check_updates: bool,
    /// Tell the user when a subscribed channel goes live, or publishes a video.
    pub alert_live: bool,
    pub alert_videos: bool,
    /// The introduction for new installations was neither finished nor skipped yet. Files
    /// from before it existed lack this, so their users never see it.
    pub onboarding_pending: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            relays: Self::default_relays(),
            private_relays: Vec::new(),
            blossom_servers: Self::default_blossom_servers(),
            language: Language::En,
            nsfw_filter: NsfwFilter::Hide,
            search_mode: SearchMode::Offline,
            search_service_url: crate::nostr_feed::SEARCH_SERVICE_URL.to_string(),
            use_image_proxy: false,
            image_proxy_url: crate::nostr_feed::IMGPROXY_BASE_URL.to_string(),
            lock_player_size_to_video: false,
            right_panel_width: DEFAULT_RIGHT_PANEL_WIDTH,
            accent_color: None,
            chat: ChatAppearance::default(),
            preset_pubkey: None,
            daily_grouping: true,
            auto_advance_playlists: true,
            auto_advance_related: true,
            default_volume: DEFAULT_VOLUME,
            default_zap_sats: crate::zaps::DEFAULT_ZAP_SATS,
            audio_offset_ms: 0,
            loudness_normalization: false,
            cache_thumbnails: true,
            cache_videos: true,
            max_cache_size_mb: DEFAULT_MAX_CACHE_SIZE_MB,
            previous_file_handlers: std::collections::BTreeMap::new(),
            music_folders: Vec::new(),
            resume_last_session: true,
            check_updates: true,
            alert_live: true,
            alert_videos: false,
            onboarding_pending: false,
        }
    }
}

impl AppSettings {
    pub fn default_relays() -> Vec<RelayEntry> {
        [
            "wss://relay.nostu.be",
            "wss://relay.divine.video",
            "wss://relay.primal.net",
            "wss://nos.lol",
            "wss://offchain.pub",
            "wss://nostr.wine",
        ]
        .into_iter()
        .map(|url| RelayEntry {
            url: url.to_string(),
            enabled: true,
        })
        .collect()
    }

    pub fn default_blossom_servers() -> Vec<BlossomEntry> {
        [
            "https://blossom.primal.net",
            "https://cdn.satellite.earth",
            "https://blossom.band",
            "https://nostr.download",
        ]
        .into_iter()
        .map(|url| BlossomEntry {
            url: url.to_string(),
            enabled: true,
        })
        .collect()
    }

    /// The accent colour to use; an unreadable one counts as the original.
    pub fn accent(&self) -> u32 {
        self.accent_color
            .as_deref()
            .and_then(crate::accent::parse_hex)
            .unwrap_or(crate::accent::DEFAULT)
    }

    pub fn set_accent(&mut self, color: u32) {
        self.accent_color = (color != crate::accent::DEFAULT).then(|| crate::accent::to_hex(color));
    }

    pub fn config_path() -> PathBuf {
        crate::paths::data_dir()
            .map(|dir| dir.join("settings.json"))
            .unwrap_or_else(|| PathBuf::from(".nostube-native-settings.json"))
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let mut settings = fs::read_to_string(&path)
            .ok()
            .and_then(|contents| serde_json::from_str::<Self>(&contents).ok())
            .unwrap_or_default();
        if settings.default_volume.is_finite() {
            settings.default_volume = settings.default_volume.clamp(0.0, 100.0);
        } else {
            settings.default_volume = DEFAULT_VOLUME;
        }
        settings.max_cache_size_mb = settings
            .max_cache_size_mb
            .clamp(MIN_CACHE_SIZE_MB, MAX_CACHE_SIZE_MB);
        settings.audio_offset_ms = settings
            .audio_offset_ms
            .clamp(-MAX_AUDIO_OFFSET_MS, MAX_AUDIO_OFFSET_MS);
        settings.default_zap_sats = settings
            .default_zap_sats
            .clamp(1, crate::zaps::MAX_ZAP_SATS);
        settings.chat.sanitize();
        settings
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        fs::write(&path, json)?;
        Ok(())
    }

    pub fn active_relays(&self) -> Vec<String> {
        self.relays
            .iter()
            .filter(|entry| entry.enabled)
            .map(|entry| entry.url.trim())
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Enabled Private Relays normalized with loopback `ws://` allowed.
    pub fn active_private_relays(&self) -> Vec<String> {
        self.private_relays
            .iter()
            .filter(|entry| entry.enabled)
            .filter_map(|entry| crate::community::outbox::normalize_relay_url(&entry.url, true))
            .collect()
    }

    pub fn max_cache_size_bytes(&self) -> u64 {
        self.max_cache_size_mb
            .clamp(MIN_CACHE_SIZE_MB, MAX_CACHE_SIZE_MB)
            .saturating_mul(1024 * 1024)
    }

    pub fn audio_offset_secs(&self) -> f64 {
        f64::from(self.audio_offset_ms) / 1000.0
    }

    pub fn active_blossom_servers(&self) -> Vec<String> {
        self.blossom_servers
            .iter()
            .filter(|entry| entry.enabled)
            .map(|entry| entry.url.trim().trim_end_matches('/'))
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
            .collect()
    }

    pub fn active_preset_pubkey(&self) -> Option<String> {
        Some(crate::moderation::preset::effective_preset_pubkey(
            self.preset_pubkey.as_deref(),
        ))
    }

    pub fn parse_preset_pubkey(raw: &str, lang: Language) -> Result<Option<String>, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        PublicKey::parse(trimmed)
            .map(|pk| Some(pk.to_hex()))
            .map_err(|_| crate::i18n::tr(lang, "settings.filter.invalid_preset").to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_values() {
        let s = AppSettings::default();
        assert_eq!(s.relays, AppSettings::default_relays());
        assert_eq!(s.blossom_servers, AppSettings::default_blossom_servers());
        assert_eq!(s.language, Language::En);
        assert_eq!(s.nsfw_filter, NsfwFilter::Hide);
        assert_eq!(s.preset_pubkey, None);
        assert!(s.daily_grouping);
        assert!(s.auto_advance_playlists);
        assert!(s.auto_advance_related);
        assert_eq!(s.default_volume, DEFAULT_VOLUME);
        assert!(s.cache_thumbnails);
        assert!(s.cache_videos);
        assert_eq!(s.max_cache_size_mb, 2048);
    }

    #[test]
    fn accent_color_falls_back_to_the_original() {
        let mut settings = AppSettings::default();
        assert_eq!(settings.accent(), crate::accent::DEFAULT);
        settings.set_accent(0x00ff0a);
        assert_eq!(settings.accent_color.as_deref(), Some("#00FF0A"));
        assert_eq!(settings.accent(), 0x00ff0a);
        settings.set_accent(crate::accent::DEFAULT);
        assert_eq!(settings.accent_color, None);
        settings.accent_color = Some("purple".into());
        assert_eq!(settings.accent(), crate::accent::DEFAULT);
    }

    #[test]
    fn chat_appearance_survives_missing_and_odd_values() {
        // Settings saved before the chat options existed.
        let old: AppSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.chat, ChatAppearance::default());

        let mut chat: ChatAppearance =
            serde_json::from_str(r#"{"font_size": 99, "min_trust_percent": 40}"#).unwrap();
        chat.sanitize();
        assert_eq!(
            chat,
            ChatAppearance {
                min_trust_percent: 40,
                ..Default::default()
            }
        );
    }

    #[test]
    fn default_relays_and_blossom_servers() {
        let relays = AppSettings::default_relays();
        assert_eq!(relays.len(), 6);
        assert!(
            relays
                .iter()
                .all(|r| r.enabled && r.url.starts_with("wss://"))
        );
        assert!(relays.iter().any(|r| r.url == "wss://relay.nostu.be"));

        let servers = AppSettings::default_blossom_servers();
        assert_eq!(servers.len(), 4);
        assert!(
            servers
                .iter()
                .all(|b| b.enabled && b.url.starts_with("https://"))
        );
        assert!(
            servers
                .iter()
                .any(|b| b.url == "https://blossom.primal.net")
        );
    }

    #[test]
    fn active_relays_filters_and_trims() {
        let s = AppSettings {
            relays: vec![
                RelayEntry {
                    url: "  wss://relay.one  ".to_string(),
                    enabled: true,
                },
                RelayEntry {
                    url: "wss://relay.disabled".to_string(),
                    enabled: false,
                },
                RelayEntry {
                    url: "   \t  ".to_string(),
                    enabled: true,
                },
                RelayEntry {
                    url: "".to_string(),
                    enabled: true,
                },
                RelayEntry {
                    url: "wss://relay.two".to_string(),
                    enabled: true,
                },
            ],
            ..Default::default()
        };
        assert_eq!(
            s.active_relays(),
            vec!["wss://relay.one".to_string(), "wss://relay.two".to_string(),]
        );
    }

    #[test]
    fn active_private_relays_allows_wss_and_loopback_ws_only() {
        let s = AppSettings {
            private_relays: vec![
                RelayEntry {
                    url: "ws://127.0.0.1:4869/".to_string(),
                    enabled: true,
                },
                RelayEntry {
                    url: "ws://localhost:7777".to_string(),
                    enabled: true,
                },
                RelayEntry {
                    url: "wss://private.example.com/".to_string(),
                    enabled: true,
                },
                RelayEntry {
                    url: "ws://public.example.com".to_string(),
                    enabled: true,
                },
                RelayEntry {
                    url: "wss://disabled.example.com".to_string(),
                    enabled: false,
                },
            ],
            ..Default::default()
        };
        assert_eq!(
            s.active_private_relays(),
            vec![
                "ws://127.0.0.1:4869".to_string(),
                "ws://localhost:7777".to_string(),
                "wss://private.example.com".to_string(),
            ]
        );
    }

    #[test]
    fn active_blossom_servers_filters_trims_and_strips_trailing_slashes() {
        let s = AppSettings {
            blossom_servers: vec![
                BlossomEntry {
                    url: "  https://blossom.one///  ".to_string(),
                    enabled: true,
                },
                BlossomEntry {
                    url: "https://blossom.disabled/".to_string(),
                    enabled: false,
                },
                BlossomEntry {
                    url: "   ".to_string(),
                    enabled: true,
                },
                BlossomEntry {
                    url: "///".to_string(),
                    enabled: true,
                },
                BlossomEntry {
                    url: "https://blossom.two".to_string(),
                    enabled: true,
                },
            ],
            ..Default::default()
        };
        assert_eq!(
            s.active_blossom_servers(),
            vec![
                "https://blossom.one".to_string(),
                "https://blossom.two".to_string(),
            ]
        );
    }

    #[test]
    fn max_cache_size_bytes_clamps_bounds() {
        let mib = 1024 * 1024;

        let normal = AppSettings {
            max_cache_size_mb: 2048,
            ..Default::default()
        };
        assert_eq!(normal.max_cache_size_bytes(), 2048 * mib);

        let below_min = AppSettings {
            max_cache_size_mb: 0,
            ..Default::default()
        };
        assert_eq!(below_min.max_cache_size_bytes(), MIN_CACHE_SIZE_MB * mib);

        let just_below_min = AppSettings {
            max_cache_size_mb: MIN_CACHE_SIZE_MB - 1,
            ..Default::default()
        };
        assert_eq!(
            just_below_min.max_cache_size_bytes(),
            MIN_CACHE_SIZE_MB * mib
        );

        let above_max = AppSettings {
            max_cache_size_mb: MAX_CACHE_SIZE_MB + 500,
            ..Default::default()
        };
        assert_eq!(above_max.max_cache_size_bytes(), MAX_CACHE_SIZE_MB * mib);

        let overflow = AppSettings {
            max_cache_size_mb: u64::MAX,
            ..Default::default()
        };
        assert_eq!(overflow.max_cache_size_bytes(), MAX_CACHE_SIZE_MB * mib);
    }

    #[test]
    fn config_path_ends_with_settings_json() {
        let path = AppSettings::config_path();
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("settings.json")
        );
    }

    #[test]
    fn json_round_trip_preserves_all_fields() {
        let original = AppSettings {
            search_mode: SearchMode::Online,
            search_service_url: "https://search.example.test".to_string(),
            use_image_proxy: true,
            image_proxy_url: "https://img.example.test".to_string(),
            lock_player_size_to_video: true,
            right_panel_width: 412.5,
            accent_color: Some("#00FF0A".into()),
            chat: ChatAppearance {
                font_size: 18,
                avatars: false,
                colored_names: false,
                timestamps: true,
                trust_badges: false,
                min_trust_percent: 70,
                images: ChatImages::All,
            },
            relays: vec![
                RelayEntry {
                    url: "wss://custom.relay".to_string(),
                    enabled: false,
                },
                RelayEntry {
                    url: "wss://active.relay".to_string(),
                    enabled: true,
                },
            ],
            private_relays: vec![RelayEntry {
                url: "ws://127.0.0.1:4869".to_string(),
                enabled: true,
            }],
            blossom_servers: vec![BlossomEntry {
                url: "https://custom.blossom".to_string(),
                enabled: true,
            }],
            language: Language::De,
            nsfw_filter: NsfwFilter::Show,
            preset_pubkey: Some("abcdef".to_string()),
            daily_grouping: false,
            auto_advance_playlists: false,
            auto_advance_related: false,
            default_volume: 42.5,
            default_zap_sats: 210,
            audio_offset_ms: -150,
            loudness_normalization: true,
            cache_thumbnails: false,
            cache_videos: false,
            max_cache_size_mb: 4096,
            previous_file_handlers: std::collections::BTreeMap::from([(
                "mp4".to_string(),
                "com.apple.QuickTimePlayerX".to_string(),
            )]),
            music_folders: vec!["/Users/test/Music".to_string()],
            resume_last_session: false,
            check_updates: false,
            alert_live: false,
            alert_videos: true,
            onboarding_pending: true,
        };

        let json = serde_json::to_string_pretty(&original).expect("serialize");
        let decoded: AppSettings = serde_json::from_str(&json).expect("deserialize");

        assert_eq!(decoded.relays, original.relays);
        assert_eq!(decoded.private_relays, original.private_relays);
        assert_eq!(decoded.blossom_servers, original.blossom_servers);
        assert_eq!(decoded.default_zap_sats, original.default_zap_sats);
        assert_eq!(decoded.language, original.language);
        assert_eq!(decoded.nsfw_filter, original.nsfw_filter);
        assert_eq!(decoded.search_mode, original.search_mode);
        assert_eq!(decoded.use_image_proxy, original.use_image_proxy);
        assert_eq!(decoded.check_updates, original.check_updates);
        assert_eq!(decoded.alert_live, original.alert_live);
        assert_eq!(decoded.alert_videos, original.alert_videos);
        assert_eq!(decoded.music_folders, original.music_folders);
        assert_eq!(decoded.resume_last_session, original.resume_last_session);
        assert_eq!(decoded.accent_color, original.accent_color);
        assert_eq!(
            decoded.lock_player_size_to_video,
            original.lock_player_size_to_video
        );
        assert_eq!(decoded.chat, original.chat);
        assert_eq!(decoded.right_panel_width, original.right_panel_width);
        assert_eq!(decoded.preset_pubkey, original.preset_pubkey);
        assert_eq!(decoded.daily_grouping, original.daily_grouping);
        assert_eq!(
            decoded.auto_advance_playlists,
            original.auto_advance_playlists
        );
        assert_eq!(decoded.auto_advance_related, original.auto_advance_related);
        assert_eq!(decoded.default_volume, original.default_volume);
        assert_eq!(decoded.audio_offset_ms, original.audio_offset_ms);
        assert_eq!(decoded.audio_offset_secs(), -0.15);
        assert!(decoded.loudness_normalization);
        assert_eq!(decoded.cache_thumbnails, original.cache_thumbnails);
        assert_eq!(decoded.cache_videos, original.cache_videos);
        assert_eq!(decoded.max_cache_size_mb, original.max_cache_size_mb);
        assert!(decoded.onboarding_pending);
    }

    #[test]
    fn settings_from_before_the_introduction_do_not_ask_for_it() {
        let old: AppSettings = serde_json::from_str(r#"{"language": "De"}"#).unwrap();
        assert!(!old.onboarding_pending);
        assert!(!AppSettings::default().onboarding_pending);
    }

    #[test]
    fn partial_json_uses_serde_defaults() {
        let empty: AppSettings = serde_json::from_str("{}").expect("empty object");
        assert_eq!(empty.default_zap_sats, 21);
        assert_eq!(empty.relays, AppSettings::default_relays());
        assert_eq!(
            empty.blossom_servers,
            AppSettings::default_blossom_servers()
        );
        assert_eq!(empty.language, Language::En);
        assert_eq!(empty.nsfw_filter, NsfwFilter::Hide);
        assert_eq!(empty.preset_pubkey, None);
        assert!(empty.daily_grouping);
        assert!(empty.auto_advance_playlists);
        assert!(empty.auto_advance_related);
        assert_eq!(empty.default_volume, DEFAULT_VOLUME);
        assert!(empty.cache_thumbnails);
        assert!(!empty.use_image_proxy);
        assert!(!empty.lock_player_size_to_video);
        assert!(empty.cache_videos);
        assert_eq!(empty.max_cache_size_mb, 2048);

        let legacy_json = r#"{
            "nsfw_filter": "Show",
            "daily_grouping": false,
            "default_volume": 55.0
        }"#;
        let legacy: AppSettings = serde_json::from_str(legacy_json).expect("legacy json");
        assert_eq!(legacy.language, Language::En);
        assert_eq!(legacy.nsfw_filter, NsfwFilter::Show);
        assert!(!legacy.daily_grouping);
        assert!(legacy.auto_advance_playlists);
        assert!(legacy.auto_advance_related);
        assert_eq!(legacy.default_volume, 55.0);
        assert_eq!(legacy.audio_offset_ms, 0);
        assert!(!legacy.loudness_normalization);
        assert!(legacy.cache_thumbnails);
        assert!(!legacy.use_image_proxy);
        assert!(legacy.check_updates);
        assert!(legacy.alert_live && !legacy.alert_videos);
        assert!(legacy.cache_videos);
        assert_eq!(legacy.max_cache_size_mb, 2048);
    }

    #[test]
    fn nsfw_filter_maps_to_search_params() {
        assert_eq!(NsfwFilter::Hide.search_param(), "hide");
        assert_eq!(NsfwFilter::Warning.search_param(), "warning");
        assert_eq!(NsfwFilter::Show.search_param(), "show");
        assert!(NsfwFilter::Hide.hides());
        assert!(!NsfwFilter::Warning.hides());
        assert!(!NsfwFilter::Show.hides());
    }

    #[test]
    fn preset_pubkey_parses_hex_npub_and_rejects_garbage() {
        use nostr_sdk::prelude::ToBech32;
        let keys = nostr_sdk::prelude::Keys::generate();
        let hex = keys.public_key().to_hex();
        let npub = keys.public_key().to_bech32().expect("npub");
        assert_eq!(
            AppSettings::parse_preset_pubkey("  ", Language::De),
            Ok(None)
        );
        assert_eq!(
            AppSettings::parse_preset_pubkey(&hex, Language::De),
            Ok(Some(hex.clone()))
        );
        assert_eq!(
            AppSettings::parse_preset_pubkey(&npub, Language::En),
            Ok(Some(hex))
        );
        assert_eq!(
            AppSettings::parse_preset_pubkey("not-a-key", Language::De),
            Err("Ungültiger npub oder Hex-Pubkey".to_string())
        );
        assert_eq!(
            AppSettings::parse_preset_pubkey("not-a-key", Language::En),
            Err("Invalid npub or hex pubkey".to_string())
        );
    }

    #[test]
    fn search_mode_default_and_serde_round_trip() {
        assert_eq!(SearchMode::default(), SearchMode::Offline);
        assert_eq!(AppSettings::default().search_mode, SearchMode::Offline);

        let online_json = serde_json::to_string(&SearchMode::Online).expect("serialize online");
        assert_eq!(online_json, "\"online\"");
        let online: SearchMode = serde_json::from_str(&online_json).expect("deserialize online");
        assert_eq!(online, SearchMode::Online);

        let offline_json = serde_json::to_string(&SearchMode::Offline).expect("serialize offline");
        assert_eq!(offline_json, "\"offline\"");
        let offline: SearchMode = serde_json::from_str(&offline_json).expect("deserialize offline");
        assert_eq!(offline, SearchMode::Offline);

        assert!(serde_json::from_str::<SearchMode>("\"Online\"").is_err());
    }

    #[test]
    fn effective_preset_pubkey_handles_default_legacy_custom_and_blank() {
        use crate::moderation::preset::{DEFAULT_PRESET_PUBKEY, effective_preset_pubkey};

        let legacy_hex = "b7c6f6915cfa9a62fff6a1f02604de88c23c6c6c6d1b8f62c7cc10749f307e81";

        // Unset / empty / whitespace fall back to official default
        assert_eq!(effective_preset_pubkey(None), DEFAULT_PRESET_PUBKEY);
        assert_eq!(effective_preset_pubkey(Some("")), DEFAULT_PRESET_PUBKEY);
        assert_eq!(
            effective_preset_pubkey(Some("   \t\n  ")),
            DEFAULT_PRESET_PUBKEY
        );

        // Legacy default migrates to official default (case-insensitive & trimmed)
        assert_eq!(
            effective_preset_pubkey(Some(legacy_hex)),
            DEFAULT_PRESET_PUBKEY
        );
        assert_eq!(
            effective_preset_pubkey(Some(&format!("  {}  ", legacy_hex.to_ascii_uppercase()))),
            DEFAULT_PRESET_PUBKEY
        );

        // Custom pubkey is trimmed and lowercased
        let custom = "0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF";
        assert_eq!(
            effective_preset_pubkey(Some(&format!("  {custom}  "))),
            custom.to_ascii_lowercase()
        );

        // AppSettings::active_preset_pubkey delegates to effective_preset_pubkey
        let default_settings = AppSettings::default();
        assert_eq!(
            default_settings.active_preset_pubkey(),
            Some(DEFAULT_PRESET_PUBKEY.to_string())
        );
        let legacy_settings = AppSettings {
            preset_pubkey: Some(legacy_hex.to_string()),
            ..Default::default()
        };
        assert_eq!(
            legacy_settings.active_preset_pubkey(),
            Some(DEFAULT_PRESET_PUBKEY.to_string())
        );
        let blank_settings = AppSettings {
            preset_pubkey: Some("   ".to_string()),
            ..Default::default()
        };
        assert_eq!(
            blank_settings.active_preset_pubkey(),
            Some(DEFAULT_PRESET_PUBKEY.to_string())
        );
        let custom_settings = AppSettings {
            preset_pubkey: Some(custom.to_string()),
            ..Default::default()
        };
        assert_eq!(
            custom_settings.active_preset_pubkey(),
            Some(custom.to_ascii_lowercase())
        );
    }

    #[test]
    fn deserialization_minimal_and_unknown_fields() {
        let minimal: AppSettings = serde_json::from_str("{}").expect("minimal json");
        assert_eq!(minimal.search_mode, SearchMode::Offline);
        assert_eq!(minimal.language, Language::En);
        assert_eq!(minimal.nsfw_filter, NsfwFilter::Hide);
        assert_eq!(minimal.preset_pubkey, None);
        assert_eq!(minimal.default_volume, DEFAULT_VOLUME);
        assert_eq!(minimal.max_cache_size_mb, DEFAULT_MAX_CACHE_SIZE_MB);

        let with_unknown = r#"{
            "search_mode": "offline",
            "unknown_future_field": "hello",
            "legacy_flag": true,
            "nested_extra": { "a": [1, 2, 3] }
        }"#;
        let parsed: AppSettings =
            serde_json::from_str(with_unknown).expect("json with unknown fields");
        assert_eq!(parsed.search_mode, SearchMode::Offline);
        assert_eq!(parsed.language, Language::En);
        assert_eq!(parsed.nsfw_filter, NsfwFilter::Hide);
        assert_eq!(parsed.relays, AppSettings::default_relays());
        assert_eq!(
            parsed.blossom_servers,
            AppSettings::default_blossom_servers()
        );
    }

    #[test]
    fn parse_preset_pubkey_trims_and_normalizes_case() {
        let keys = nostr_sdk::prelude::Keys::generate();
        let hex_lower = keys.public_key().to_hex();
        let hex_upper = hex_lower.to_ascii_uppercase();

        assert_eq!(AppSettings::parse_preset_pubkey("", Language::De), Ok(None));
        assert_eq!(
            AppSettings::parse_preset_pubkey(&format!("  {hex_upper}  "), Language::En),
            Ok(Some(hex_lower))
        );
    }

    #[test]
    fn max_cache_size_bytes_exact_boundaries() {
        let mib = 1024 * 1024;
        let at_min = AppSettings {
            max_cache_size_mb: MIN_CACHE_SIZE_MB,
            ..Default::default()
        };
        assert_eq!(at_min.max_cache_size_bytes(), MIN_CACHE_SIZE_MB * mib);

        let at_max = AppSettings {
            max_cache_size_mb: MAX_CACHE_SIZE_MB,
            ..Default::default()
        };
        assert_eq!(at_max.max_cache_size_bytes(), MAX_CACHE_SIZE_MB * mib);
    }
}
