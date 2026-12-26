//! UI translation catalogue.
//!
//! Keys are stable, dot-separated identifiers. `tr` resolves a key with a
//! single `match`, and `tf` fills `{}` placeholders in order. German and English
//! sit side by side in `catalogue!`; the other languages have a file each in
//! `i18n/` and fall back to English.

use serde::{Deserialize, Serialize};

/// Texts of one language, by section of the catalogue.
macro_rules! translations {
    ($($section:ident { $($key:literal => $text:literal),* $(,)? })*) => {
        $(
            pub(super) fn $section(key: &str) -> Option<&'static str> {
                Some(match key {
                    $($key => $text,)*
                    _ => return None,
                })
            }
        )*
    };
}

mod es;
mod fr;
mod it;
mod ja;
mod languages;
mod pt;
mod ru;
pub use languages::language_name;

/// Interface language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Language {
    #[default]
    De,
    En,
    Es,
    Pt,
    Ru,
    Ja,
    It,
    Fr,
}

impl Language {
    /// All languages, sorted by their own names: Latin script first.
    pub const ALL: [Self; 8] = [
        Self::De,
        Self::En,
        Self::Es,
        Self::Fr,
        Self::It,
        Self::Pt,
        Self::Ru,
        Self::Ja,
    ];

    /// The language's own name, for the language selector.
    pub fn label(self) -> &'static str {
        match self {
            Self::De => "Deutsch",
            Self::En => "English",
            Self::Es => "Español",
            Self::Pt => "Português",
            Self::Ru => "Русский",
            Self::Ja => "日本語",
            Self::It => "Italiano",
            Self::Fr => "Français",
        }
    }

    /// ISO 639-1 code.
    pub fn code(self) -> &'static str {
        match self {
            Self::De => "de",
            Self::En => "en",
            Self::Es => "es",
            Self::Pt => "pt",
            Self::Ru => "ru",
            Self::Ja => "ja",
            Self::It => "it",
            Self::Fr => "fr",
        }
    }

    /// Embedded image. Emoji flags are missing on Windows.
    pub fn flag(self) -> &'static str {
        match self {
            Self::De => "flags/de.svg",
            Self::En => "flags/en.svg",
            Self::Es => "flags/es.svg",
            Self::Pt => "flags/pt.svg",
            Self::Ru => "flags/ru.svg",
            Self::Ja => "flags/ja.svg",
            Self::It => "flags/it.svg",
            Self::Fr => "flags/fr.svg",
        }
    }

    /// The language of a system locale such as `pt_BR.UTF-8`, if there is one.
    pub fn from_locale(locale: &str) -> Option<Self> {
        let primary = locale.split(['-', '_', '.', '@']).next()?;
        Self::ALL
            .into_iter()
            .find(|language| language.code().eq_ignore_ascii_case(primary))
    }
}

macro_rules! catalogue {
    ($section:ident: $($key:literal => ($de:literal, $en:literal $(,)?)),* $(,)?) => {
        /// Look up a translation. `key` is a stable dot-separated key
        /// (e.g. `"feed.title"`). Falls back to the key itself if unknown.
        ///
        /// The returned lifetime follows `key` so unknown keys can be returned
        /// without leaking memory; known keys are `'static` literals.
        pub fn tr(lang: Language, key: &str) -> &str {
            use $crate::i18n::{es, fr, it, ja, pt, ru};
            let translated = match lang {
                Language::De | Language::En => None,
                Language::Es => es::$section(key),
                Language::Pt => pt::$section(key),
                Language::Ru => ru::$section(key),
                Language::Ja => ja::$section(key),
                Language::It => it::$section(key),
                Language::Fr => fr::$section(key),
            };
            if let Some(text) = translated {
                return text;
            }
            match key {
                $($key => if lang == Language::De { $de } else { $en },)*
                _ => key,
            }
        }

        /// All known keys (for tests).
        #[allow(dead_code)]
        pub fn keys() -> &'static [&'static str] {
            &[$($key),*]
        }
    };
}

pub mod shortcuts;

catalogue! { main:
    "library.save_title" => ("Video speichern", "Save video"),
    "library.later" => ("Später ansehen", "Watch later"),
    "library.on_device" => ("Auf diesem Gerät", "On this device"),
    "library.edit_title" => ("Playlist bearbeiten", "Edit playlist"),
    "library.later_added" => ("Zu „Später ansehen“ hinzugefügt", "Added to Watch later"),
    "library.later_removed" => ("Aus „Später ansehen“ entfernt", "Removed from Watch later"),
    "library.device_note" => ("Bleibt nur auf diesem Gerät und ist für niemanden sichtbar.", "Stays on this device and is visible to nobody else."),
    "library.public_note" => ("Playlists sind öffentlich.", "Playlists are public."),
    "library.download" => ("Herunterladen", "Download"),
    "library.downloading" => ("Wird heruntergeladen: {} %", "Downloading: {}%"),
    "library.download_started" => ("Wird heruntergeladen …", "Downloading…"),
    "library.saved" => ("„{}“ ist gespeichert", "“{}” is saved"),
    "library.save_failed" => ("„{}“ konnte nicht heruntergeladen werden", "Could not download “{}”"),
    "library.is_saved" => ("Heruntergeladen ({})", "Downloaded ({})"),
    "library.delete" => ("Löschen", "Delete"),
    "library.delete_sure" => ("Wirklich löschen?", "Really delete?"),
    "library.deleted" => ("Datei gelöscht", "File deleted"),
    "library.saving" => ("Wird gespeichert …", "Saving…"),
    "library.new_playlist" => ("Name der Playlist", "Playlist name"),
    "library.create" => ("Anlegen", "Create"),
    "library.rename" => ("Umbenennen", "Rename"),
    "library.missing" => ("Video nicht gefunden", "Video not found"),
    "library.playlist_gone" => ("Diese Playlist gibt es nicht mehr.", "This playlist no longer exists."),
    "library.total" => ("Zusammen {}", "{} in total"),
    "library.show_folder" => ("Im Ordner zeigen", "Show in folder"),
    "library.not_reached" => ("Kein Relay hat geantwortet. Die Playlist ist unverändert.", "No relay answered. The playlist is unchanged."),
    "library.playlist_saved" => ("Playlist gespeichert", "Playlist saved"),
    "library.playlist_rejected" => ("Nicht signiert. Die Playlist ist unverändert.", "Not signed. The playlist is unchanged."),
    "library.playlist_timeout" => ("Der Signer hat nicht geantwortet", "The signer did not answer"),
    "library.playlist_failed" => ("Die Playlist konnte nicht gespeichert werden", "Could not save the playlist"),
    "login.reason.playlist" => ("Für Playlists anmelden", "Sign in for playlists"),
    "delivery.action.playlist" => ("Playlist", "Playlist"),
    "live.clips" => ("Clips", "Clips"),
    "author.tab.clips" => ("Clips ({})", "Clips ({})"),
    "alerts.is_live" => ("{} ist live", "{} is live"),
    "alerts.new_video" => ("Neues Video von {}", "New video from {}"),
    "alerts.many" => ("{} Neuigkeiten von deinen Kanälen", "{} updates from your channels"),
    "alerts.on" => ("Mitteilungen für diesen Kanal sind an", "Notifications for this channel are on"),
    "alerts.off" => ("Mitteilungen für diesen Kanal sind aus", "Notifications for this channel are off"),
    "settings.general.alert_live" => ("Mitteilung bei Livestreams", "Notify about live streams"),
    "settings.general.alert_live_desc" => ("Wenn ein abonnierter Kanal live geht, solange die App läuft", "When a subscribed channel goes live while the app is running"),
    "settings.general.alert_videos" => ("Mitteilung bei neuen Videos", "Notify about new videos"),
    "settings.general.alert_videos_desc" => ("Wenn ein abonnierter Kanal ein Video veröffentlicht, solange die App läuft", "When a subscribed channel publishes a video while the app is running"),
    "menu.cast" => ("Auf Fernseher abspielen …", "Play on TV…"),
    "cast.airplay_note" => ("Klicke auf das Symbol und wähle deinen Fernseher.", "Click the icon and choose your TV."),
    "cast.lost" => ("Die Verbindung zum Gerät ist getrennt.", "The device is disconnected."),
    "cast.not_possible" => ("Dieses Video lässt sich nicht übertragen. Geeignet sind MP4 und HLS, für Chromecast auch WebM.", "This video cannot be sent. MP4 and HLS work, and WebM for Chromecast."),
    "cast.title" => ("Auf Fernseher abspielen", "Play on TV"),
    "cast.searching" => ("Suche nach Geräten …", "Looking for devices…"),
    "cast.search_failed" => ("Die Suche im Netzwerk ist fehlgeschlagen.", "Searching the network failed."),
    "cast.none_found" => ("Kein Chromecast im Netzwerk gefunden.", "No Chromecast found in the network."),
    "cast.note" => ("Das Gerät lädt das Video selbst vom Server.", "The device loads the video from its server itself."),
    "cast.search_again" => ("Erneut suchen", "Search again"),
    "cast.connecting" => ("Verbinden …", "Connecting…"),
    "cast.loading" => ("Lädt …", "Loading…"),
    "cast.playing" => ("Läuft", "Playing"),
    "cast.paused" => ("Pausiert", "Paused"),
    "cast.ended" => ("Beendet", "Ended"),
    "cast.silent" => ("Das Gerät antwortet nicht", "The device does not answer"),
    "cast.failed" => ("Fehler ({})", "Error ({})"),
    "cast.stop" => ("Übertragung beenden", "Stop casting"),
    "zap.title" => ("Zap senden", "Send a zap"),
    "zap.tip" => ("Klick: {} Sats · Gedrückt halten: Betrag wählen", "Click: {} sats · Hold: choose amount"),
    "zap.own_tip" => ("Erhaltene Zaps", "Zaps received"),
    "zap.amount" => ("Betrag in Sats", "Amount in sats"),
    "zap.comment" => ("Kommentar (optional)", "Comment (optional)"),
    "zap.save_default" => ("Als Standardbetrag speichern", "Save as default amount"),
    "zap.send" => ("{} Sats zappen", "Zap {} sats"),
    "zap.guest" => ("Ohne Anmeldung erscheint deine Zahlung nicht öffentlich als Zap.", "Without signing in, your payment is not shown publicly as a zap."),
    "zap.preparing" => ("Rechnung wird erstellt …", "Creating the invoice…"),
    "zap.preparing_signer" => ("Rechnung wird erstellt. Bestätige den Zap in deiner Signer-App, falls sie danach fragt.", "Creating the invoice. Approve the zap in your signer app if it asks."),
    "zap.sending" => ("Zap wird gesendet …", "Sending the zap…"),
    "zap.paying" => ("Deine Wallet bezahlt …", "Your wallet is paying…"),
    "zap.scan" => ("Scanne den Code mit einer Lightning-Wallet. Sobald bezahlt ist, siehst du es hier.", "Scan the code with a Lightning wallet. You will see here when it is paid."),
    "zap.scan_only" => ("Scanne den Code mit einer Lightning-Wallet. Ob bezahlt wurde, siehst du nur in deiner Wallet.", "Scan the code with a Lightning wallet. Only your wallet can show you whether it was paid."),
    "zap.private" => ("Diese Zahlung erscheint nicht öffentlich als Zap.", "This payment is not shown publicly as a zap."),
    "zap.copy" => ("Rechnung kopieren", "Copy invoice"),
    "zap.copied" => ("Rechnung kopiert", "Invoice copied"),
    "zap.open_wallet" => ("In Wallet öffnen", "Open in wallet"),
    "zap.other_amount" => ("Ändern", "Change"),
    "zap.setup_wallet" => ("Oder Nostr Wallet Connect einrichten", "Or set up Nostr Wallet Connect"),
    "zap.sent" => ("{} Sats gezappt", "Zapped {} sats"),
    "zap.unconfirmed_short" => ("Zap nicht bestätigt: Die Wallet hat nicht geantwortet.", "Zap not confirmed: the wallet did not answer."),
    "zap.unconfirmed" => ("Deine Wallet hat nicht geantwortet. Vielleicht wurde der Zap trotzdem bezahlt. Sieh in der Wallet nach, bevor du es noch einmal versuchst.", "Your wallet did not answer. The zap may have been paid anyway. Check your wallet before you try again."),
    "zap.again" => ("Trotzdem neu zappen", "Zap again anyway"),
    "zap.invalid_amount" => ("Gib einen Betrag von 1 bis {} Sats ein.", "Enter an amount from 1 to {} sats."),
    "zap.err.profile" => ("Das Profil konnte nicht geladen werden.", "The profile could not be loaded."),
    "zap.err.no_address" => ("Dieses Konto hat keine Lightning-Adresse und kann keine Zaps empfangen.", "This account has no Lightning address and cannot receive zaps."),
    "zap.err.provider" => ("Der Lightning-Anbieter meldet: {}", "The Lightning provider says: {}"),
    "zap.err.range" => ("Hier sind {} bis {} Sats möglich.", "You can send {} to {} sats here."),
    "zap.err.invoice" => ("Die Rechnung passt nicht zum Betrag. Es wurde nichts bezahlt.", "The invoice does not match the amount. Nothing was paid."),
    "zap.err.not_signed" => ("Der Zap wurde im Signer nicht bestätigt. Es wurde nichts bezahlt.", "The zap was not approved in the signer. Nothing was paid."),
    "zap.err.account" => ("Das Konto wurde gewechselt. Es wurde nichts bezahlt.", "The account was switched. Nothing was paid."),
    "zap.err.unreachable" => ("Deine Wallet ist nicht erreichbar. Es wurde nichts bezahlt.", "Your wallet cannot be reached. Nothing was paid."),
    "zap.err.wallet" => ("Deine Wallet hat nicht bezahlt: {}", "Your wallet did not pay: {}"),
    "settings.tab.wallet" => ("Zaps & Wallet", "Zaps & wallet"),
    "settings.wallet.default_title" => ("Standardbetrag", "Default amount"),
    "settings.wallet.default_desc" => ("So viele Sats sendet ein Klick auf den Blitz.", "How many sats a click on the bolt sends."),
    "settings.wallet.connect_desc" => ("Füge den Verbindungslink deiner Wallet ein, dann bezahlt sie Zaps ohne QR-Code. Mit dem Link kann die App Geld ausgeben. Lege in der Wallet am besten ein Limit fest.", "Paste the connection link from your wallet, and it pays zaps without a QR code. The link lets the app spend money, so it is best to set a limit in the wallet."),
    "settings.wallet.connect" => ("Verbinden", "Connect"),
    "settings.wallet.connecting" => ("Verbinde …", "Connecting…"),
    "settings.wallet.connected" => ("Verbunden: {}", "Connected: {}"),
    "settings.wallet.stored" => ("Der Verbindungslink liegt im Schlüsselbund. Beim Abmelden wird er gelöscht.", "The connection link is stored in the keychain. Signing out deletes it."),
    "settings.wallet.disconnect" => ("Trennen", "Disconnect"),
    "settings.wallet.sign_in" => ("Melde dich an, um eine Wallet zu verbinden.", "Sign in to connect a wallet."),
    "settings.wallet.err_uri" => ("Das ist kein gültiger Verbindungslink. Er beginnt mit nostr+walletconnect://", "This is not a valid connection link. It starts with nostr+walletconnect://"),
    "settings.wallet.err_unreachable" => ("Die Wallet antwortet nicht. Ist sie online?", "The wallet does not answer. Is it online?"),
    "settings.wallet.err_cannot_pay" => ("Diese Verbindung darf nicht bezahlen. Erlaube in der Wallet das Bezahlen von Rechnungen.", "This connection may not pay. Allow paying invoices in the wallet."),
    "settings.wallet.err_save" => ("Die Wallet ist verbunden, konnte aber nicht im Schlüsselbund gespeichert werden. Nach einem Neustart fehlt sie.", "The wallet is connected but could not be saved to the keychain. It will be gone after a restart."),
    "update.button" => ("Version {}", "Version {}"),
    "update.title" => ("Version {} ist da", "Version {} is available"),
    "update.installed" => ("Installiert ist Version {}.", "You have version {}."),
    "update.skip" => ("Diese Version überspringen", "Skip this version"),
    "update.later" => ("Später", "Later"),
    "update.download" => ("Herunterladen", "Download"),
    "settings.general.updates" => ("Nach Updates suchen", "Check for updates"),
    "settings.general.updates_desc" => ("Installiert: {}. Fragt einmal am Tag bei GitHub nach, installiert aber nichts von selbst.", "Installed: {}. Asks GitHub once a day, but installs nothing by itself."),
    "settings.general.resume_session" => ("Letzte Sitzung fortsetzen", "Resume last session"),
    "settings.general.resume_session_desc" => ("Öffnet beim Start wieder die letzte Ansicht sowie den letzten Titel oder das letzte Video an derselben Stelle.", "Reopens the last view and the last track or video at its saved position on launch."),
    "profile.unknown" => ("Unbekannt", "Unknown"),
    "live.untitled" => ("Livestream", "Live stream"),
    "shorts.loading" => ("Shorts werden geladen…", "Loading Shorts…"),
    "shorts.empty" => ("Noch keine Shorts gefunden.", "No Shorts yet."),
    "shorts.error" => (
        "Shorts konnten nicht geladen werden.",
        "Could not load Shorts.",
    ),
    "shorts.stale_notice" => (
        "Aktualisierung fehlgeschlagen — gespeicherter Stand wird angezeigt.",
        "Refresh failed — showing saved Shorts.",
    ),
    "relay.cached" => ("Lokaler Bestand","Local results"),
    "relay.title" => ("Lokales Nostr-Relay","Local Nostr relay"),
    "relay.description" => ("Über die URL können lokale Apps öffentliche Events lesen und schreiben. Teile sie nur mit Apps, denen du vertraust. Nichts wird automatisch veröffentlicht. Die URL gilt bis zum Beenden.", "With this URL, local apps can read and write public events. Share it only with apps you trust. Nothing is published automatically. The URL is valid until you quit."),
    "relay.copy" => ("Relay-URL kopieren","Copy relay URL"),
    "relay.copied" => ("Lokale Relay-URL kopiert","Local relay URL copied"),
    "relay.unavailable" => ("Lokales Relay nicht verfügbar","Local relay unavailable"),
    "relay.archive" => ("Eigene Videos sichern","Archive my videos"),
    "relay.archive_desc" => ("Kopiert bekannte Videos samt vorhandenen Dateien in einen neuen Ordner. Was fehlt, steht im Manifest.", "Copies known videos and their available files into a new folder. The manifest lists what is missing."),
    "relay.export" => ("Exportieren","Export"),
    "relay.exporting" => ("Archiv wird erstellt…","Creating archive…"),
    "relay.exported" => ("Archiv erstellt. Videodateien für {} von {} Events vorhanden.","Archive created. Video files available for {} of {} events."),
    // App / generic
    "app.name" => ("nostube", "nostube"),
    "common.cancel" => ("Abbrechen", "Cancel"),
    "common.close" => ("Schließen", "Close"),
    "common.loading" => ("Lade…", "Loading…"),
    "common.error" => ("Fehler", "Error"),
    "common.error_detail" => ("Fehler: {}", "Error: {}"),
    "common.try_again" => ("Erneut versuchen", "Try Again"),
    "common.paste" => ("Einfügen", "Paste"),
    "common.on" => ("Ein", "On"),
    "common.off" => ("Aus", "Off"),
    "common.active" => ("Aktiv", "Active"),
    "common.nsfw" => ("NSFW", "NSFW"),
    "common.videos" => ("Videos", "Videos"),
    "common.shorts" => ("Shorts", "Shorts"),
    "common.one_video" => ("1 Video", "1 video"),
    "common.videos_count" => ("{} Videos", "{} videos"),
    "common.section_count" => ("{} ({})", "{} ({})"),

    // Kind / format labels
    "kind.video" => ("Video", "Video"),
    "kind.short" => ("Short", "Short"),
    "kind.nostr" => ("Nostr", "Nostr"),
    "format.stream" => ("Stream", "Stream"),
    "format.hls" => ("HLS", "HLS"),
    "format.mp4" => ("MP4", "MP4"),
    "format.webm" => ("WEBM", "WEBM"),
    "format.mirror" => ("Mirror", "Mirror"),
    "format.cached" => ("{} · Gecacht", "{} · Cached"),

    // Top bar
    "topbar.sign_in" => ("Anmelden", "Sign in"),

    // Introduction on the first start
    "onboarding.title" => ("Willkommen bei nostube", "Welcome to nostube"),
    "onboarding.language" => ("In welcher Sprache möchtest du nostube nutzen?", "Which language would you like to use?"),
    "onboarding.account" => (
        "Mit einem Nostr-Konto kannst du Kanäle abonnieren, kommentieren und Videos liken. Ansehen geht auch ohne.",
        "With a Nostr account you can subscribe to channels, comment and like videos. Watching works without one.",
    ),
    "onboarding.shorts" => ("Shorts: kurze Videos im Hochformat, oben in der Leiste.", "Shorts: short vertical videos, in the bar at the top."),
    "onboarding.live" => ("Live: laufende und geplante Streams mit Chat.", "Live: current and planned streams with chat."),
    "onboarding.settings" => ("Taste S: öffnet die Einstellungen.", "S key: opens the settings."),
    "onboarding.next" => ("Weiter", "Next"),
    "onboarding.guest" => ("Ohne Konto weiter", "Continue without account"),
    "onboarding.skip" => ("Überspringen (Esc)", "Skip (Esc)"),
    "onboarding.done" => ("Loslegen", "Get started"),

    // Login overlay
    "login.title" => ("Mit Nostr anmelden", "Sign in with Nostr"),
    "login.qr_help" => (
        "Scanne den Code mit einer kompatiblen Nostr-App und bestätige dort die Verbindung.",
        "Scan the code with a compatible Nostr app and confirm the connection there.",
    ),
    "login.compatible_apps" => (
        "Zum Beispiel: Amber, Primal, nsec.app",
        "For example: Amber, Primal, nsec.app",
    ),
    "login.key_safe" => (
        "Dein privater Schlüssel bleibt in deiner App.",
        "Your private key stays in your app.",
    ),
    "login.details_toggle" => ("Wie funktioniert das?", "How does this work?"),
    "login.details_body" => ("Verbindung über Nostr Connect (NIP-46). Dein privater Schlüssel (nsec) bleibt in deiner Signer-App. Hier wird nur die Verbindung selbst gespeichert, geschützt im Schlüsselbund des Systems.", "Connects through Nostr Connect (NIP-46). Your private key (nsec) stays in your signer app. Only the connection itself is stored here, protected in the system keychain."),
    "login.qr_missing" => ("Kein QR-Code verfügbar", "No QR code available"),
    "login.qr_generating" => ("Code wird erstellt…", "Creating code…"),
    "login.waiting" => (
        "Warte auf Bestätigung in deiner App…",
        "Waiting for confirmation in your app…",
    ),
    "login.expired" => (
        "Der Code ist abgelaufen. Erstelle einen neuen QR-Code, um fortzufahren.",
        "The code has expired. Create a new QR code to continue.",
    ),
    "login.error_prefix" => (
        "Verbindung fehlgeschlagen: {}",
        "Connection failed: {}",
    ),
    "login.new_qr" => ("Neuer QR-Code", "New QR code"),
    "login.copy_link" => ("Link kopieren", "Copy link"),
    "login.no_link" => ("Kein Link", "No link"),

    // Profile / account overlay
    "profile.title" => ("Konto", "Account"),
    "profile.body" => ("Angemeldet über einen Remote-Signer (NIP-46). Dein nsec bleibt dort; hier liegt nur ein eigener Schlüssel für die Verbindung.", "Signed in through a remote signer (NIP-46). Your nsec stays there; this app only keeps its own key for the connection."),
    "profile.signer_connected" => ("Signer verbunden", "Signer connected"),
    "profile.signer_unreachable" => ("Signer nicht erreichbar", "Signer unreachable"),
    "profile.signer_checking" => ("Prüfe Signer…", "Checking signer…"),
    "profile.copy_npub" => ("npub kopieren", "Copy npub"),
    "profile.check_signer" => ("Signer prüfen", "Check signer"),
    "profile.logout" => ("Abmelden", "Sign out"),
    "profile.mine" => ("Mein Profil", "My profile"),
    "local.file" => ("Lokale Datei", "Local file"),
    "local.folder" => ("Ordner", "Folder"),
    "local.size" => ("Größe", "Size"),
    "local.resolution" => ("Auflösung", "Resolution"),
    "local.duration" => ("Dauer", "Duration"),
    "local.reveal" => ("Im Ordner zeigen", "Show in folder"),

    // Transient notices
    "notice.feed_error" => ("Feed-Fehler: {}", "Feed error: {}"),
    "notice.error_detail" => ("{}: {}", "{}: {}"),
    "notice.load_more_error" => (
        "Mehr laden fehlgeschlagen: {}",
        "Failed to load more: {}",
    ),
    "notice.session_invalid" => (
        "Gespeicherte Session ungültig: {}",
        "Saved session invalid: {}",
    ),
    "notice.keychain_error" => ("Keychain-Fehler: {}", "Keychain error: {}"),
    "notice.signed_in" => ("Angemeldet", "Signed in"),
    "notice.signed_in_not_saved" => (
        "Angemeldet – Session nicht gespeichert: {}",
        "Signed in – session not saved: {}",
    ),
    "notice.login_link_copied" => ("Login-Link kopiert", "Login link copied"),
    "notice.npub_copied" => ("npub kopiert", "npub copied"),
    "notice.no_subtitles" => (
        "Dieses Video hat keine Untertitel",
        "This video has no subtitles",
    ),
    "notice.keychain_delete_failed" => (
        "Keychain-Löschen fehlgeschlagen: {}",
        "Failed to delete from keychain: {}",
    ),
    "notice.signed_out" => ("Abgemeldet", "Signed out"),
    "notice.loading_profile" => ("Lade Profil…", "Loading profile…"),
    "notice.loading_clipboard" => (
        "Lade aus Zwischenablage…",
        "Loading from clipboard…",
    ),
    "notice.nip19_error" => ("NIP-19-Fehler: {}", "NIP-19 error: {}"),
    "notice.playing" => ("Wiedergabe: {}", "Playing {}"),
    "notice.clipboard_empty" => ("Zwischenablage ist leer", "Clipboard is empty"),
    "notice.clipboard_no_video" => (
        "Keine Video-URL, nevent oder npub in Zwischenablage",
        "No video URL, nevent or npub in clipboard",
    ),
    "notice.resume_at" => ("Weiter bei {}", "Resuming at {}"),
    "notice.save_error" => ("Speicherfehler: {}", "Save error: {}"),
    "notice.auto_play_playlist" => ("Auto-Play {}/{}: {}", "Auto-play {}/{}: {}"),
    "notice.auto_play_related" => ("Empfehlung {}/{}: {}", "Related {}/{}: {}"),
    "notice.auto_play_short" => ("Short {}/{}", "Short {}/{}"),
    "notice.cache_cleaned" => (
        "{} alte Cache-Dateien bereinigt ({})",
        "Removed {} old cache files ({})",
    ),
    "notice.cache_cleared" => ("Media-Cache geleert", "Media cache cleared"),
    "notice.cache_error" => ("Cache-Fehler: {}", "Cache error: {}"),

    // Error labels
    "error.feed" => ("Feed-Fehler", "Feed error"),
    "error.search" => ("Suchfehler", "Search error"),
    "error.tag" => ("Tag-Fehler", "Tag error"),
    "error.feed_load" => (
        "Nostr-Feed konnte nicht geladen werden",
        "Failed to load Nostr feed",
    ),
    "error.search_load" => ("Suche fehlgeschlagen", "Search failed"),
    "error.tag_load" => (
        "Tag konnte nicht geladen werden",
        "Failed to load tag",
    ),

    // Feed sidebar / list
    "feed.title" => ("Nostr-Feed", "Nostr Feed"),
    "feed.count_results" => ("{} Treffer", "{} results"),
    "feed.fetching" => (
        "Lade Videos von Nostr-Relays…",
        "Fetching videos from Nostr relays…",
    ),
    "feed.empty" => ("Noch keine Videos.", "No videos yet."),
    "feed.loading_more" => ("Lade weitere Videos…", "Loading more videos…"),
    "feed.no_more" => ("Keine weiteren Videos", "No more videos"),
    "feed.load_more" => ("Mehr laden", "Load more"),

    // Search
    "search.placeholder" => ("Videos oder #Tag suchen", "Search videos or #tag"),
    "search.mode_online" => ("Online", "Online"),
    "search.mode_offline" => ("Offline", "Offline"),
    "settings.general.search_mode" => ("Online-Suche & Empfehlungen", "Online search & recommendations"),
    "settings.general.search_mode_desc" => ("Nutzt den Such- und Empfehlungsdienst. Aus: Suche nur auf diesem Gerät, ohne Empfehlungen.", "Uses the search and recommendation service. Off: search only this device, without recommendations."),
    "settings.general.image_proxy" => ("Bild-Proxy", "Image proxy"),
    "settings.general.image_proxy_desc" => ("Lädt Bilder verkleinert über einen nostube-Dienst, der auch fehlende Vorschaubilder erzeugt. Ohne Proxy kommen sie direkt von den Quellen.", "Loads smaller images through a nostube service, which also creates missing thumbnails. Without the proxy, they come straight from their sources."),
    "settings.general.search_service_url" => ("Suchservice-URL", "Search service URL"),
    "settings.general.image_proxy_url" => ("Bild-Proxy-URL", "Image proxy URL"),
    "settings.general.service_url_desc" => (
        "Optionaler eigener Endpunkt. Leer lassen für den Standard.",
        "Optional custom endpoint. Leave empty to use the default.",
    ),
    "settings.general.save_url" => ("Speichern", "Save"),
    "settings.general.invalid_url" => (
        "Bitte eine gültige http://- oder https://-URL eingeben.",
        "Please enter a valid http:// or https:// URL.",
    ),
    "time.just_now" => ("gerade eben", "just now"),
    "settings.appearance.accent_title" => ("Akzentfarbe", "Accent color"),
    "settings.appearance.accent_desc" => ("Für Knöpfe, Schalter und Markierungen.", "For buttons, switches and highlights."),
    "settings.appearance.accent_reset" => ("Zurücksetzen", "Reset"),
    "settings.appearance.accent_invalid" => ("Bitte eine Farbe wie #8B5CF6 eingeben.", "Please enter a color like #8B5CF6."),
    "settings.appearance.lock_window_title" => (
        "Playergröße an Video koppeln",
        "Lock player size to video",
    ),
    "settings.appearance.lock_window_desc" => ("Das Fenster behält das Seitenverhältnis des Videos, auch beim Ändern der Größe. Nicht bei Shorts oder offener Seitenleiste.", "The window keeps the video's aspect ratio, also while you resize it. Not for Shorts or with an open sidebar."),
    "search.title" => ("Suche", "Search"),
    "search.heading_query" => ("Suche „{}“", "Search “{}”"),
    "search.heading_tag" => ("Tag #{}", "Tag #{}"),
    "search.searching" => ("Suche läuft…", "Searching…"),
    "search.loading_tag" => ("Lade #{}…", "Loading #{}…"),
    "search.loading_tagged" => (
        "Lade getaggte Videos…",
        "Loading tagged videos…",
    ),
    "search.no_results" => ("Keine Treffer für „{}“.", "No results for “{}”."),
    "search.no_tag_results" => ("Keine Videos mit #{}.", "No videos tagged #{}."),

    // Search filters
    "filters.type.all" => ("Alle", "All"),
    "filters.type.audio" => ("Audio", "Audio"),
    "filters.any" => ("Beliebig", "Any"),
    "filters.duration.short" => ("Kurz", "Short"),
    "filters.duration.medium" => ("Mittel", "Medium"),
    "filters.duration.long" => ("Lang", "Long"),
    "filters.date.today" => ("Heute", "Today"),
    "filters.date.week" => ("Woche", "Week"),
    "filters.date.month" => ("Monat", "Month"),
    "filters.date.year" => ("Jahr", "Year"),
    "filters.sort.relevance" => ("Relevanz", "Relevance"),
    "filters.sort.newest" => ("Neueste", "Newest"),
    "filters.sort.oldest" => ("Älteste", "Oldest"),
    "filters.sort.duration" => ("Dauer", "Duration"),
    "filters.feature.captions" => ("Untertitel", "Captions"),
    "filters.feature.hd" => ("HD", "HD"),
    "filters.feature.nostr_native" => ("Nostr-nativ", "Nostr-native"),
    "filters.row.type" => ("Typ", "Type"),
    "filters.row.duration" => ("Dauer", "Duration"),
    "filters.row.date" => ("Datum", "Date"),
    "filters.row.sort" => ("Sortierung", "Sort"),
    "filters.row.features" => ("Funktionen", "Features"),
    "filters.reset" => ("Filter zurücksetzen", "Reset filters"),
    "filters.button" => ("Filter", "Filter"),
    "filters.button_count" => ("Filter ({})", "Filter ({})"),

    // Browse grid / history
    "grid.section.videos" => ("VIDEOS", "VIDEOS"),
    "grid.section.shorts" => ("SHORTS", "SHORTS"),
    "history.continue_watching" => ("WEITERSCHAUEN", "CONTINUE WATCHING"),

    // Shorts
    "shorts.position" => ("{} / {}", "{} / {}"),

    // Info sidebar
    "info.title_video" => ("Video-Info", "Video Info"),
    "info.title_shorts" => ("Short-Info", "Short Info"),
    "info.empty" => (
        "Wähle ein Video aus, um Stream-Details und Mirrors zu sehen.",
        "Select a video to inspect stream details and mirrors.",
    ),
    "info.profile_link" => ("Profil →", "Profile →"),
    "info.meta" => ("{} (kind {}) · {}{}", "{} (kind {}) · {}{}"),
    "info.warning_suffix" => (" · ⚠ {}", " · ⚠ {}"),
    "info.tags" => ("TAGS", "TAGS"),
    "info.up_next" => ("ALS NÄCHSTES", "UP NEXT"),
    "info.related_loading" => ("Lade Empfehlungen…", "Loading recommendations…"),
    "info.related_unavailable" => (
        "Empfehlungen nicht verfügbar: {}",
        "Recommendations unavailable: {}",
    ),
    "info.related_empty" => ("Keine Empfehlungen.", "No recommendations."),
    "info.stream" => ("STREAM", "STREAM"),
    "info.resolution" => ("Auflösung", "Resolution"),
    "info.format" => ("Format", "Format"),
    "info.status" => ("Status", "Status"),
    "info.streams_mirrors" => (
        "STREAMS / MIRRORS ({})",
        "STREAMS / MIRRORS ({})",
    ),
    "info.description" => ("BESCHREIBUNG", "DESCRIPTION"),
    "info.tab_info" => ("Info", "Info"),
    "info.tab_comments" => ("Kommentare", "Comments"),
    "info.tab_related" => ("Empfehlungen", "Up next"),
    "info.playback_details" => ("Wiedergabedetails", "Playback details"),
    "info.more" => ("Mehr", "More"),
    "info.share" => ("Teilen", "Share"),
    "info.show_more" => ("Mehr anzeigen", "Show more"),
    "info.show_less" => ("Weniger anzeigen", "Show less"),
    "info.chapters" => ("Kapitel", "Chapters"),
    "startup.no_runtime" => (
        "nostube konnte nicht starten: Das System stellt keine weiteren Threads bereit.",
        "nostube could not start: the system provides no more threads.",
    ),
    "startup.no_display" => (
        "Kein Bildschirm gefunden: Weder WAYLAND_DISPLAY noch DISPLAY ist nutzbar. Starte nostube in der Desktop-Sitzung, nicht über SSH.",
        "No display found: neither WAYLAND_DISPLAY nor DISPLAY is usable. Start nostube inside the desktop session, not over SSH.",
    ),
    "startup.no_window" => (
        "Das Fenster konnte nicht geöffnet werden.",
        "The window could not be opened.",
    ),
    "startup.no_window_linux" => (
        "Das Fenster konnte nicht geöffnet werden. Meist fehlt ein Grafiktreiber für Vulkan oder OpenGL. „vulkaninfo --summary“ und „eglinfo -B“ zeigen, was vorhanden ist.",
        "The window could not be opened. Usually a graphics driver for Vulkan or OpenGL is missing. “vulkaninfo --summary” and “eglinfo -B” show what is available.",
    ),
    "startup.no_player" => (
        "Der Videoplayer (libmpv) konnte nicht gestartet werden.",
        "The video player (libmpv) could not be started.",
    ),
    "startup.crashed" => (
        "nostube ist beim Start abgestürzt: {}",
        "nostube crashed while starting: {}",
    ),
    "notice.crash_report" => (
        "Nach einem Absturz liegt ein Bericht in {}",
        "There is a report of a crash in {}",
    ),
    "notice.link_copied" => ("Link kopiert", "Link copied"),
    "player.retry_same" => ("Erneut versuchen", "Try again"),
    "player.other_source" => ("Andere Quelle", "Other source"),
    "player.technical_details" => ("Technische Details", "Technical details"),

    // Transport bar
    "transport.playlist_badge" => ("Playlist {}/{} · Auto", "Playlist {}/{} · Auto"),
    "transport.cc" => ("CC", "CC"),
    "transport.subtitles_off" => ("Aus", "Off"),
    "transport.subtitle_track" => ("Untertitel {}", "Subtitle {}"),

    // Player canvas
    "player.empty_hint" => ("Wähle ein Video aus der Übersicht oder füge einen Link ein.", "Pick a video from the overview or paste a link."),
    "player.open_grid" => ("Übersicht öffnen", "Open overview"),
    "player.connecting" => ("Verbinde…", "Connecting…"),
    "player.buffering" => ("Puffert…", "Buffering…"),
    "player.unable_to_play" => (
        "Dieses Video lässt sich nicht abspielen",
        "This video can’t be played",
    ),
    "player.unable_to_play_live" => (
        "Dieser Stream lässt sich nicht abspielen",
        "This stream can’t be played",
    ),
    "player.error_unreachable" => ("Die Quelle ist nicht erreichbar. Vielleicht wurde sie gelöscht, oder dein Internet ist gestört.", "The source can’t be reached. It may have been deleted, or your internet connection is down."),
    "player.error_format" => (
        "Die Datei ist beschädigt oder hat ein Format, das nostube nicht abspielen kann.",
        "The file is damaged or has a format that nostube can’t play.",
    ),
    "player.error_other" => (
        "Beim Abspielen ist ein Fehler aufgetreten.",
        "Something went wrong during playback.",
    ),
    "mini.unable_to_play" => ("Nicht abspielbar", "Can’t play"),
    "player.try_next" => ("Nächstes Video", "Next video"),
    "player.switching_stream" => ("Wechsle Stream…", "Switching stream…"),
    "player.status_ready" => ("Bereit", "Ready"),

    // Author overview / full view
    "author.loading_full" => ("Lade Creator-Kanal…", "Loading creator channel…"),
    "author.load_failed" => (
        "Fehler beim Laden des Profils",
        "Failed to load profile",
    ),
    "author.no_videos" => ("Keine Videos gefunden.", "No videos found."),
    "author.no_playlists" => ("Keine Playlists gefunden.", "No playlists found."),
    "author.no_shorts" => ("Keine Shorts gefunden.", "No shorts found."),
    "author.tab.videos" => ("Videos ({})", "Videos ({})"),
    "author.tab.playlists" => ("Playlists ({})", "Playlists ({})"),
    "author.tab.shorts" => ("Shorts ({})", "Shorts ({})"),
    "author.no_profile" => (
        "Kein Creator-Profil geladen.",
        "No creator profile loaded.",
    ),

    // Playlist queue
    "playlist.title" => ("Playlist", "Playlist"),
    "playlist.loading" => (
        "Lade Playlist-Videos von Relays…",
        "Loading playlist videos from relays…",
    ),
    "playlist.empty" => (
        "Keine abspielbaren Videos in dieser Playlist.",
        "No playable videos in this playlist.",
    ),

    // Settings window
    "settings.window_title" => ("Einstellungen", "Settings"),
    "settings.tab.general" => ("Allgemein", "General"),
    "settings.tab.appearance" => ("Darstellung", "Appearance"),
    "settings.appearance.chat" => ("LIVE-CHAT", "LIVE CHAT"),
    "settings.appearance.chat_font_size" => ("Schriftgröße", "Font size"),
    "settings.appearance.chat_avatars" => ("Avatare", "Avatars"),
    "settings.appearance.chat_colored_names" => ("Farbige Namen", "Colored names"),
    "settings.appearance.chat_timestamps" => ("Uhrzeit", "Timestamps"),
    "settings.appearance.chat_trust" => ("Vertrauens-Badges", "Trust badges"),
    "settings.appearance.chat_trust_desc" => ("Fragt den Dienst Relatr nach den Leuten im Chat, ohne dein Konto zu nennen.", "Asks the service Relatr about the people in the chat, without naming your account."),
    "settings.appearance.chat_images" => ("Bilder in Chat und Kommentaren", "Pictures in chat and comments"),
    "settings.appearance.chat_images_desc" => ("Vertrauenswürdig: du, Streamer oder Videoautor, Abos und Leute mit grünem oder gelbem Schild. Andere erst nach Klick.", "Trusted: you, the streamer or video author, subscriptions and people with a green or yellow shield. Others after a click."),
    "settings.appearance.chat_images_trusted" => ("Vertrauenswürdige", "Trusted"),
    "settings.appearance.chat_images_all" => ("Alle", "All"),
    "live.chat_show_image" => ("Bild anzeigen · {}", "Show picture · {}"),
    "settings.appearance.chat_min_trust" => ("Mindestvertrauen", "Minimum trust"),
    "settings.appearance.chat_min_trust_desc" => (
        "Blendet Konten mit niedrigerem Wert aus. Konten ohne Wert bleiben sichtbar.",
        "Hides accounts with a lower score. Accounts without a score stay visible.",
    ),
    "settings.appearance.off" => ("Aus", "Off"),
    "settings.tab.playback" => ("Wiedergabe", "Playback"),
    "settings.tab.content_filter" => ("Inhalte & Moderation", "Content & Moderation"),
    "settings.tab.cache" => ("Speicher", "Storage"),
    "settings.tab.account" => ("Konto", "Account"),
    "settings.tab.advanced" => ("Erweitert", "Advanced"),
    "settings.tab.relays" => ("Netzwerk & Relays", "Network & Relays"),
    "settings.tab.blossom" => ("Medienserver (Blossom)", "Media Servers (Blossom)"),
    "settings.tab.local_relay" => ("Lokales Relay", "Local Relay"),
    "settings.account.guest_title" => ("Als Gast unterwegs", "Browsing as guest"),
    "settings.account.guest_desc" => ("Melde dich an, um zu abonnieren, zu kommentieren und dein Nostr-Profil zu nutzen. Deine Server-Einstellungen bleiben.", "Sign in to subscribe, comment and use your Nostr profile. Your server settings stay as they are."),
    "settings.account.signed_in_title" => ("Angemeldetes Konto", "Signed-in account"),
    "settings.account.signed_in_desc" => (
        "Öffne dein Profil, um Sitzungsdetails, Signer-Status oder Abmeldung zu verwalten.",
        "Open your profile to manage session details, signer status, or sign out.",
    ),
    "settings.account.sign_in_btn" => ("Anmelden…", "Sign in…"),
    "settings.account.open_profile_btn" => ("Profil öffnen…", "Open profile…"),
    "settings.account.signer_status" => ("Signer-Verbindung", "Signer connection"),
    "settings.general.language" => ("Sprache", "Language"),
    "settings.general.language_desc" => (
        "Sprache für alle Oberflächen-Texte.",
        "Language for interface labels.",
    ),
    "settings.reset_defaults" => ("Standard wiederherstellen", "Reset Defaults"),
    "settings.add" => ("+ Hinzufügen", "+ Add"),
    "settings.relays.purpose" => (
        "Eigene Relays für deine Video-Feeds (Home, Shorts, Live). Getrennt von deiner persönlichen NIP-65-Liste.",
        "Custom relays used to load your video feeds (Home, Shorts, Live). Separate from your personal NIP-65 Inbox/Outbox list.",
    ),
    "settings.relays.heading" => (
        "Video-Feed-Relays ({})",
        "Video Feed Relays ({})",
    ),
    "settings.relays.placeholder" => (
        "wss://relay.example.com",
        "wss://relay.example.com",
    ),
    "settings.relays.invalid_url" => (
        "Relay-URL muss mit wss:// oder ws:// beginnen.",
        "Relay URL must start with wss:// or ws://.",
    ),
    "settings.relays.duplicate" => (
        "Dieser Relay ist bereits in der Liste.",
        "This relay is already in the list.",
    ),
    "settings.nip65.title" => (
        "Inbox- & Outbox-Relays (NIP-65)",
        "Inbox & Outbox Relays (NIP-65)",
    ),
    "settings.nip65.purpose" => (
        "Outbox: wohin du Videos, Kommentare & Updates veröffentlichst. Inbox: wo andere dir Antworten, Erwähnungen & Zaps senden.",
        "Outbox: where you publish videos, comments & updates. Inbox: where others send replies, mentions & zaps to you.",
    ),
    "settings.nip65.sign_in_prompt" => (
        "Melde dich an, um deine NIP-65-Relay-Liste zu verwalten.",
        "Sign in to manage your NIP-65 relay list.",
    ),
    "settings.nip65.inbox" => ("Inbox", "Inbox"),
    "settings.nip65.outbox" => ("Outbox", "Outbox"),
    "settings.nip65.invalid_url" => (
        "Öffentliche NIP-65-Relays müssen mit wss:// beginnen (kein localhost/127.0.0.1).",
        "Public NIP-65 relays must start with wss:// (no localhost/127.0.0.1).",
    ),
    "settings.nip65.save_publish" => (
        "Speichern & NIP-65 veröffentlichen",
        "Save & publish NIP-65",
    ),
    "settings.nip65.saving" => ("Wird veröffentlicht…", "Publishing…"),
    "settings.nip65.saved" => ("NIP-65-Liste veröffentlicht.", "NIP-65 list published."),
    "settings.private_relays.heading" => (
        "Private Relays ({})",
        "Private Relays ({})",
    ),
    "settings.private_relays.purpose" => (
        "Werden nie in deiner öffentlichen NIP-65-Liste veröffentlicht. Für verschlüsselte private Listen (z. B. Stummschaltung) und Backups. Unterstützt wss:// oder lokales ws://127.0.0.1.",
        "Never published in your public NIP-65 list. Stores private encrypted lists (e.g. private mute list) and personal backups. Supports wss:// or local ws://127.0.0.1 relays.",
    ),
    "settings.private_relays.placeholder" => (
        "ws://127.0.0.1:4869 oder wss://…",
        "ws://127.0.0.1:4869 or wss://…",
    ),
    "settings.private_relays.invalid_url" => (
        "Erlaubt sind wss:// oder lokales ws://127.0.0.1 / ws://localhost.",
        "Allowed: wss:// or local ws://127.0.0.1 / ws://localhost.",
    ),
    "settings.blossom.purpose" => ("Auf diesen Medienservern (Blossom) liegen die Video- und Bilddateien.", "These media servers (Blossom) hold the video and image files."),
    "settings.local_relay.purpose" => ("Stellt lokal gespeicherte Nostr-Events für vertraute Apps auf diesem Gerät bereit und zeigt den Event-Bestand.", "Makes locally stored Nostr events available to trusted apps on this device and shows the event store."),
    "settings.local_relay.section_access" => ("ZUGRIFF FÜR LOKALE APPS", "ACCESS FOR LOCAL APPS"),
    "settings.local_relay.section_store" => ("GESPEICHERTE EVENTS", "STORED EVENTS"),
    "settings.local_relay.db_path" => ("Datenbankdatei", "Database file"),
    "settings.blossom.heading" => (
        "Blossom Server ({} aktiv)",
        "Blossom servers ({} active)",
    ),
    "settings.blossom.placeholder" => (
        "https://blossom.example.com",
        "https://blossom.example.com",
    ),
    "settings.blossom.invalid_url" => (
        "Blossom-URL muss mit https:// oder http:// beginnen.",
        "Blossom URL must start with https:// or http://.",
    ),
    "settings.blossom.duplicate" => (
        "Dieser Blossom-Server ist bereits in der Liste.",
        "This Blossom server is already in the list.",
    ),
    "settings.filter.nsfw_title" => ("NSFW-Filter", "NSFW Filter"),
    "settings.filter.section_chat" => ("CHAT & KOMMENTARE", "CHAT & COMMENTS"),
    "settings.filter.nsfw_desc" => ("Was mit Videos passiert, die als NSFW / sensibel markiert sind.", "What happens to videos marked NSFW / sensitive."),
    "settings.filter.hide" => ("Verstecken", "Hide"),
    "settings.filter.warn" => ("Warnen", "Warn"),
    "settings.filter.show" => ("Anzeigen", "Show"),
    "settings.filter.preset_title" => (
        "Moderations-Preset",
        "Moderation preset",
    ),
    "settings.filter.preset_desc" => ("Wähle ein Preset (NIP-78) oder gib einen npub oder Hex-Pubkey ein.", "Choose a preset (NIP-78) or enter an npub or hex pubkey."),
    "settings.filter.presets_loading" => (
        "Presets werden von Relays geladen…",
        "Loading presets from relays…",
    ),
    "settings.filter.presets_empty" => (
        "Keine Presets gefunden. Du kannst unten einen eigenen Pubkey eingeben oder neu laden.",
        "No presets found. You can enter a custom pubkey below or refresh.",
    ),
    "settings.filter.preset_default_badge" => (
        "Standard",
        "Default",
    ),
    "settings.filter.preset_stats" => (
        "{} Relays · {} blockiert · {} NSFW",
        "{} relays · {} blocked · {} NSFW",
    ),
    "settings.filter.preset_placeholder" => (
        "npub1… oder Hex-Pubkey",
        "npub1… or hex pubkey",
    ),
    "settings.filter.invalid_preset" => (
        "Ungültiger npub oder Hex-Pubkey",
        "Invalid npub or hex pubkey",
    ),
    "settings.filter.apply" => ("Übernehmen", "Apply"),
    "settings.filter.remove_preset" => ("Entfernen", "Remove"),
    "settings.filter.daily_title" => (
        "Max. 1 Video pro Autor & Tag",
        "Max. 1 video per author & tag",
    ),
    "settings.filter.daily_desc" => (
        "Gruppiert Uploads desselben Autors pro Tag für einen ruhigeren Feed.",
        "Groups uploads by the same author per day for a calmer feed.",
    ),
    "settings.filter.trust_title" => ("Vertrauensfilter", "Trust filter"),
    "settings.filter.trust_desc" => ("Zeigt vor allem bekannte, abonnierte und vertrauenswürdige Kanäle. Sperren und deine Meldungen als illegal gelten immer.", "Shows mostly known, followed and trusted channels. Blocks and your illegal reports always apply."),
    "settings.playback.playlist_auto_title" => (
        "Playlist-Autowiedergabe",
        "Playlist Auto-Advance",
    ),
    "settings.playback.playlist_auto_desc" => (
        "Startet am Ende eines Tracks automatisch den nächsten in der Playlist.",
        "Automatically starts the next track in the playlist when one ends.",
    ),
    "settings.playback.related_auto_title" => (
        "Empfehlungs-Autowiedergabe",
        "Related Auto-Advance",
    ),
    "settings.playback.related_auto_desc" => ("Startet am Ende automatisch die nächste Empfehlung aus „Als Nächstes“.", "Automatically starts the next recommendation from “Up Next” when playback ends."),
    "settings.playback.start_volume" => ("Start-Lautstärke", "Start volume"),
    "settings.playback.start_volume_desc" => ("Gilt sofort und bei jedem Start.", "Applies right away and at every start."),
    "settings.playback.audio_offset" => ("Tonversatz", "Audio offset"),
    "settings.playback.audio_offset_desc" => ("+ spielt den Ton später, − früher. AirPlay am Mac wird automatisch ausgeglichen.", "+ plays the sound later, − earlier. AirPlay on the Mac is corrected automatically."),
    "settings.playback.loudness_norm" => ("Lautstärke-Normalisierung", "Loudness normalization"),
    "settings.playback.loudness_norm_desc" => ("Gleicht leise und laute Passagen automatisch an.", "Evens out quiet and loud passages automatically."),
    "common.copy" => ("Kopieren", "Copy"),
    "transport.quality" => ("Qualität", "Quality"),
    "transport.audio" => ("Tonspur", "Audio track"),
    "transport.audio_track" => ("Ton {}", "Audio {}"),
    "share.title" => ("Video teilen", "Share video"),
    "share.nostr_link" => ("Nostr-Link", "Nostr link"),
    "share.web_link" => ("Web-Link (nostu.be)", "Web link (nostu.be)"),
    "share.pointer_label" => ("Nostr-ID ({})", "Nostr ID ({})"),
    "share.start_at" => ("Ab {} starten", "Start at {}"),
    "nip05.verified" => ("NIP-05 bestätigt", "NIP-05 verified"),
    "nip05.mismatch" => ("NIP-05 stimmt nicht mit diesem Schlüssel überein", "NIP-05 does not match this key"),
    "nav.audio" => ("Audio", "Audio"),
    "author.tab.audio" => ("Audio ({})", "Audio ({})"),
    "audio.title" => ("Audio", "Audio"),
    "audio.subtitle" => ("Musik & Tracks von Nostr-Relays (kind 36787 & 31337)", "Music & tracks from Nostr relays (kind 36787 & 31337)"),
    "audio.empty" => ("Keine Audio-Tracks gefunden.", "No audio tracks found."),
    "audio.shuffle_on" => ("Zufallswiedergabe einschalten", "Turn shuffle on"),
    "audio.shuffle_off" => ("Zufallswiedergabe ausschalten", "Turn shuffle off"),
    "audio.repeat_all" => ("Alle wiederholen", "Repeat all"),
    "audio.repeat_one" => ("Titel wiederholen", "Repeat one"),
    "audio.repeat_off" => ("Wiederholen ausschalten", "Turn repeat off"),
    "audio.preview" => ("Vorschau", "Preview"),
    "audio.tab.tracks" => ("Tracks ({})", "Tracks ({})"),
    "audio.tab.albums" => ("Alben ({})", "Albums ({})"),
    "audio.tab.artists" => ("Artists ({})", "Artists ({})"),
    "audio.filter_placeholder" => ("Nach Track, Album, Artist filtern…", "Filter tracks, albums, artists…"),
    "audio.tracks_count" => ("{} Tracks", "{} tracks"),
    "audio.albums_count" => ("{} Alben", "{} albums"),
    "audio.no_albums" => ("Keine Alben gefunden.", "No albums found."),
    "audio.no_artists" => ("Keine Artists gefunden.", "No artists found."),
    "audio.artist_label" => ("ARTIST", "ARTIST"),
    "audio.open_channel" => ("Nostr-Kanal", "Nostr channel"),
    "audio.play_all" => ("Abspielen", "Play"),
    "audio.albums_heading" => ("Alben & Releases", "Albums & Releases"),
    "audio.tracks_heading" => ("Tracks", "Tracks"),
    "audio.back" => ("Zurück", "Back"),
    "audio.source_all" => ("Alle", "All"),
    "audio.source_local" => ("Lokal", "Local"),
    "audio.source_nostr" => ("Nostr", "Nostr"),
    "audio.search_heading" => ("Suche: „{}“", "Search: “{}”"),
    "audio.search_scope_all" => ("Alle Treffer", "All results"),
    "audio.search_artists" => ("Artists", "Artists"),
    "audio.search_show_all" => ("Alle {} anzeigen", "Show all {}"),
    "audio.search_empty" => ("Keine Treffer für „{}“.", "No results for “{}”."),
    "audio.search_all_sources" => ("In allen Quellen suchen", "Search all sources"),
    "audio.scan_done" => ("Lokale Musikbibliothek aktualisiert ({} Dateien).", "Local music library updated ({} files)."),
    "audio.scan_error" => ("Scan fehlgeschlagen: {}", "Scan failed: {}"),
    "audio.scan_discovering" => ("Durchsuche Ordner ({} Ordner · {} Dateien)…", "Scanning folders ({} folders · {} files)…"),
    "audio.scan_indexing" => ("Lese Titel {} / {} ({} %)…", "Reading tracks {} / {} ({}%)…"),
    "audio.scan_finalizing" => ("Aktualisiere Datenbank…", "Updating database…"),
    "audio.expand_library" => ("Bibliothek öffnen", "Open library"),
    "settings.playback.system_status" => ("SYSTEM & STATUS", "SYSTEM & STATUS"),
    "settings.playback.hardware_decoding" => (
        "Hardware-Dekodierung",
        "Hardware decoding",
    ),
    "settings.playback.videotoolbox" => (
        "VideoToolbox · auto-copy",
        "VideoToolbox · auto-copy",
    ),
    "settings.playback.config_file" => ("Konfigurationsdatei", "Configuration file"),
    "settings.general.section_search" => ("SUCHE", "SEARCH"),
    "settings.general.section_privacy" => ("DATENSCHUTZ", "PRIVACY"),
    "settings.general.section_alerts" => ("BENACHRICHTIGUNGEN", "NOTIFICATIONS"),
    "settings.general.section_app" => ("APP", "APP"),
    "settings.playback.section_autoplay" => ("AUTOPLAY", "AUTOPLAY"),
    "settings.playback.section_sound" => ("TON", "SOUND"),
    "settings.playback.file_assoc_videos" => ("Videodateien mit nostube öffnen", "Open video files with nostube"),
    "settings.playback.file_assoc_audio" => ("Audiodateien mit nostube öffnen", "Open audio files with nostube"),
    "settings.playback.file_assoc_single" => ("Einzelne Formate", "Individual formats"),
    "settings.playback.file_assoc_section" => ("DATEIVERKNÜPFUNGEN", "FILE ASSOCIATIONS"),
    "settings.playback.file_assoc_register_title" => (
        "Mit Finder verknüpfen („Öffnen mit“)",
        "Register with Finder (“Open With”)",
    ),
    "settings.playback.file_assoc_register_desc" => ("Zeigt nostube bei Videos und Audiodateien unter „Öffnen mit“, über ~/Applications/nostube.app. Dein Standard-Player bleibt.", "Lists nostube under “Open With” for video and audio files, using ~/Applications/nostube.app. Your default player stays."),
    "settings.playback.file_assoc_registered_at" => (
        "Registriert unter {}",
        "Registered at {}",
    ),
    "settings.playback.file_assoc_create_btn" => (
        "Verknüpfung anlegen",
        "Create association",
    ),
    "settings.playback.file_assoc_remove_btn" => ("Entfernen", "Remove"),
    "settings.playback.file_assoc_refresh_btn" => ("Aktualisieren", "Refresh"),
    "settings.playback.file_assoc_default" => ("Standard für {}", "Default for {}"),
    "settings.playback.file_assoc_default_desc" => (
        "{} beim Doppelklick direkt mit nostube öffnen.",
        "Open {} directly with nostube on double-click.",
    ),
    "drop.play" => ("Loslassen zum Abspielen", "Drop to play"),
    "drop.unsupported" => (
        "Dieses Dateiformat wird nicht unterstützt",
        "This file format is not supported",
    ),
    "notice.file_not_found" => (
        "Datei nicht gefunden: {}",
        "File not found: {}",
    ),
    "notice.file_assoc_registered" => (
        "Verknüpfung angelegt: {}",
        "Association registered: {}",
    ),
    "notice.file_assoc_removed" => (
        "Dateiverknüpfung entfernt.",
        "File association removed.",
    ),
    "notice.file_assoc_default_set" => (
        "nostube ist jetzt Standard-Player für {}.",
        "nostube is now the default player for {}.",
    ),
    "notice.file_assoc_default_restored" => (
        "Vorheriger Standard-Player für {} wiederhergestellt.",
        "Restored previous default player for {}.",
    ),
    "notice.file_assoc_error" => (
        "Dateiverknüpfung fehlgeschlagen: {}",
        "File association failed: {}",
    ),
    "settings.cache.media_cache" => (
        "Speicher (Zwischenspeicher / Cache)",
        "Storage (Local Cache)",
    ),
    "settings.cache.subtitle" => ("Bilder und Videos, die auf diesem Gerät gespeichert sind.", "Images and videos stored on this device."),
    "settings.cache.thumbnails_title" => (
        "Vorschaubilder und Avatare cachen",
        "Cache thumbnails and avatars",
    ),
    "settings.cache.thumbnails_desc" => (
        "Speichert Vorschaubilder und Avatare lokal, getrennt nach Blossom und externen Quellen.",
        "Stores thumbnails and avatars locally, separating Blossom images from external sources.",
    ),
    "settings.cache.videos_title" => ("Videos cachen", "Cache videos"),
    "settings.cache.videos_desc" => ("Speichert abgespielte Videos, damit sie beim nächsten Mal sofort starten. Blossom und andere Quellen getrennt.", "Stores played videos so they start instantly next time. Blossom and other sources are kept apart."),
    "settings.cache.max_size" => ("Maximale Cache-Größe", "Maximum cache size"),
    "settings.cache.max_size_desc" => ("Ist das Limit erreicht, werden die am längsten ungenutzten Dateien gelöscht.", "Once the limit is reached, the least recently used files are deleted."),
    "settings.cache.storage_heading" => (
        "SPEICHERPLATZ ({} Dateien · {} / {})",
        "STORAGE ({} files · {} / {})",
    ),
    "settings.cache.clear" => ("Cache leeren", "Clear cache"),
    "settings.cache.section_media" => ("MEDIEN-CACHE", "MEDIA CACHE"),
    "settings.cache.section_database" => ("LOKALE DATENBANK", "LOCAL DATABASE"),
    "settings.cache.section_backup" => ("SICHERUNG", "BACKUP"),
    "settings.cache.event_db_title" => ("Event-Datenbank", "Event database"),
    "settings.cache.open_local_relay" => ("Lokales Relay…", "Local relay…"),
    "settings.cache.section_music_library" => ("LOKALE MUSIKBIBLIOTHEK", "LOCAL MUSIC LIBRARY"),
    "settings.cache.music_folders_title" => ("Musikordner", "Music folders"),
    "settings.cache.music_folders_desc" => ("Scant MP3, FLAC, M4A, Ogg, Opus und WAV im Hintergrund in die durchsuchbare Audio-Datenbank.", "Scans MP3, FLAC, M4A, Ogg, Opus and WAV in the background into the searchable audio database."),
    "settings.cache.music_indexed" => ("{} lokale Titel indexiert", "{} local tracks indexed"),
    "settings.cache.music_scanning" => ("Scanne Musikordner…", "Scanning music folders…"),
    "settings.cache.music_add_folder" => ("Ordner hinzufügen…", "Add folder…"),
    "settings.cache.music_rescan" => ("Neu scannen", "Rescan"),
    "settings.cache.music_pick_prompt" => ("Musikordner auswählen", "Choose music folder"),
    "settings.cache.relay_heading" => ("Lokales Relay (Event-Cache)", "Local Relay (Event Cache)"),
    "settings.cache.relay_subtitle" => (
        "SQLite-Datenbank für gecachte Nostr-Events, Offline-Suche und Sync.",
        "SQLite database for cached Nostr events, offline search, and sync.",
    ),
    "settings.cache.relay_summary" => ("{} Events · {}", "{} events · {}"),
    "settings.cache.relay_loading" => ("Lade Relay-Statistiken…", "Loading relay stats…"),
    "settings.cache.relay_unavailable" => (
        "Lokales Relay nicht verfügbar.",
        "Local relay unavailable.",
    ),
    "settings.cache.relay_videos" => ("Videos (Kind 21 / 34235)", "Videos (Kind 21 / 34235)"),
    "settings.cache.relay_shorts" => ("Shorts (Kind 22 / 34236)", "Shorts (Kind 22 / 34236)"),
    "settings.cache.relay_live" => ("Livestreams (Kind 30311)", "Live streams (Kind 30311)"),
    "settings.cache.relay_audio" => ("Audio & Alben (Kind 31337 / 34139 / 36787)", "Audio & albums (Kind 31337 / 34139 / 36787)"),
    "settings.cache.relay_profiles" => ("Profile (Kind 0)", "Profiles (Kind 0)"),
    "settings.cache.relay_comments" => (
        "Kommentare & Chat (Kind 1 / 1111 / 1311)",
        "Comments & chat (Kind 1 / 1111 / 1311)",
    ),
    "settings.cache.relay_reactions" => ("Reaktionen (Kind 7)", "Reactions (Kind 7)"),
    "settings.cache.relay_other" => ("Sonstige Events", "Other events"),
    "settings.cache.blossom_blobs" => (
        "Blossom Blobs (SHA-256)",
        "Blossom blobs (SHA-256)",
    ),
    "settings.cache.external_media" => (
        "Externe Medien (URL-Hash)",
        "External media (URL hash)",
    ),
    "settings.cache.files_bytes" => ("{} Dateien · {}", "{} files · {}"),

    // App menus
    "menu.file" => ("Datei", "File"),
    "menu.playback" => ("Wiedergabe", "Playback"),
    "menu.view" => ("Ansicht", "View"),
    "menu.account" => ("Konto…", "Account…"),
    "menu.settings" => ("Einstellungen…", "Settings…"),
    "menu.services" => ("Dienste", "Services"),
    "menu.quit" => ("nostube beenden", "Quit nostube"),
    "menu.open_clipboard" => (
        "URL / nevent / npub aus Zwischenablage öffnen",
        "Open URL / nevent / npub from Clipboard",
    ),
    "menu.refresh_feed" => ("Feed aktualisieren", "Refresh Feed"),
    "menu.play_pause" => ("Abspielen / Pause", "Play / Pause"),
    "menu.mute_unmute" => ("Stumm / Ton an", "Mute / Unmute"),
    "menu.search" => ("Suchen…", "Search…"),
    "menu.toggle_info_sidebar" => (
        "Info-Seitenleiste umschalten",
        "Toggle Info Sidebar",
    ),
    "menu.toggle_browse_grid" => (
        "Rasteransicht umschalten",
        "Toggle Browse Grid",
    ),
    "menu.toggle_fullscreen" => ("Vollbild umschalten", "Toggle Fullscreen"),
    "menu.keep_on_top" => ("Immer im Vordergrund", "Keep on Top"),
    "menu.mini_player" => ("Mini-Player", "Mini Player"),
    "on_top.on" => ("Fenster bleibt im Vordergrund", "Window stays on top"),
    "on_top.off" => ("Fenster nicht mehr angeheftet", "Window no longer pinned"),
    "on_top.unsupported" => ("Auf diesem System nicht möglich", "Not possible on this system"),
    "on_top.release" => ("Nicht mehr im Vordergrund halten", "Stop keeping on top"),

    // Community v1 navigation
    "nav.feed" => ("Start", "Home"),
    "nav.subscriptions" => ("Abos", "Subscriptions"),
    "nav.expand" => ("Vergrößern", "Expand"),
    "mini.close" => ("Anhalten und ausblenden", "Stop and hide"),
    "nav.open_gallery" => ("Galerie öffnen", "Open gallery"),
    "nav.back_to_playback" => ("Zur Wiedergabe", "Back to playback"),
    "nav.back" => ("Zurück", "Back"),
    "nav.live" => ("Live", "Live"),
    "nav.shorts" => ("Shorts", "Shorts"),
    "nav.library" => ("Playlists", "Playlists"),
    "nav.notifications" => ("Mitteilungen", "Notifications"),
    "nav.notifications_count" => ("Mitteilungen ({})", "Notifications ({})"),

    // Trust filter
    "trust.on" => ("Trust: An", "Trust: On"),
    "trust.off" => ("Trust: Aus", "Trust: Off"),
    "trust.warning_title" => (
        "Vertrauensfilter deaktivieren?",
        "Disable trust filter?",
    ),
    "trust.warning_body" => ("Ohne den Filter siehst du beim Entdecken auch unbekannte Autoren. Sperren und deine Meldungen als illegal gelten weiter.", "Without the filter, you also see unknown authors when discovering videos. Blocks and your illegal reports still apply."),
    "trust.keep_on" => ("Beibehalten", "Keep enabled"),
    "trust.disable_confirm" => ("Trotzdem ausschalten", "Disable anyway"),
    "trust.filtered_info" => (
        "{} Einträge durch Vertrauensfilter ausgeblendet",
        "{} items hidden by trust filter",
    ),
    "trust.unavailable" => ("Vertrauenswerte gerade nicht verfügbar. Bekannte und abonnierte Kanäle bleiben sichtbar.", "Trust scores are unavailable right now. Known and followed channels stay visible."),

    // Subscriptions & follows
    "subs.title" => ("Medienabos", "Media subscriptions"),
    "subs.guest_hint" => (
        "Melde dich an, um deine Medienabos (NIP-51 / Kind 10020) anzuzeigen.",
        "Sign in to view your media subscriptions (NIP-51 / kind 10020).",
    ),
    "subs.empty" => ("Noch keine Medienabos vorhanden.", "No media subscriptions yet."),
    "subs.unknown" => (
        "Aboliste (Kind 10020) noch nicht geladen.",
        "Follow list (kind 10020) not loaded yet.",
    ),
    "subs.loading" => ("Aboliste wird geladen…", "Loading follow list…"),
    "subs.error" => ("Aboliste konnte nicht geladen werden.", "Failed to load follow list."),
    "subs.channels_heading" => ("Abonnierte Kanäle ({})", "Followed channels ({})"),
    "subs.feed_heading" => ("Videos aus deinen Abos", "Videos from your subscriptions"),
    "subs.feed_empty" => (
        "Keine Videos von deinen abonnierten Kanälen gefunden.",
        "No videos found from your followed channels.",
    ),
    "subs.import_contacts" => ("Kontakte importieren", "Import contacts"),
    "subs.import_title" => ("Kontakte in Medienabos übernehmen", "Import contacts into media follows"),
    "subs.import_incomplete" => (
        "Suche noch unvollständig ({}/{})",
        "Scan incomplete ({}/{})",
    ),
    "subs.import_apply" => ("Auswahl übernehmen ({})", "Apply selection ({})"),
    "subs.follow" => ("Abonnieren", "Subscribe"),
    "subs.following" => ("Abonniert", "Subscribed"),
    "subs.unfollow" => ("Deabonnieren", "Unsubscribe"),

    // Delivery status
    "delivery.signing" => ("Signiere…", "Signing…"),
    "delivery.sending" => ("Sende…", "Sending…"),
    "delivery.confirmed" => ("Bestätigt", "Confirmed"),
    "delivery.partial" => ("Teilweise bestätigt", "Partially confirmed"),
    "delivery.failed" => ("Fehlgeschlagen", "Failed"),
    "delivery.rejected" => ("Abgelehnt", "Rejected"),
    "delivery.timeout" => ("Zeitüberschreitung", "Timed out"),
    "delivery.retry" => ("Wiederholen", "Retry"),
    "delivery.queue_title" => ("Aktivitäten", "Activity"),
    "delivery.clear_done" => ("Erledigte löschen", "Clear done"),
    "delivery.relays_confirmed" => ("{}/{} Relays bestätigt", "{}/{} relays confirmed"),
    "delivery.action.follow" => ("Abonnieren", "Subscribe"),
    "delivery.action.reaction" => ("Reaktion", "Reaction"),
    "delivery.action.comment" => ("Kommentar", "Comment"),
    "delivery.action.live_chat" => ("Live-Chat", "Live chat"),
    "delivery.action.report" => ("Meldung", "Report"),
    "delivery.action.other" => ("Aktion", "Action"),

    // Moderation, mutes & reports
    "mod.mute" => ("Stummschalten", "Mute"),
    "mod.unmute" => ("Freigeben", "Unmute"),
    "mod.muted" => ("Stummgeschaltet", "Muted"),
    "mod.mutes_heading" => ("Stummgeschaltete Autoren ({})", "Muted authors ({})"),
    "mod.report" => ("Melden", "Report"),
    "mod.report_title" => ("Inhalt melden (NIP-56)", "Report content (NIP-56)"),
    "mod.report_confirm" => ("Öffentlich melden", "Submit public report"),
    "mod.report_illegal_hint" => ("Sobald die Meldung gesendet ist, wird der Autor überall dauerhaft gesperrt.", "Once the report is sent, the author is blocked everywhere for good."),
    "mod.reveal_warning" => ("Trotz Warnung anzeigen", "Show despite warning"),
    "mod.blocked_author" => (
        "Dieser Autor ist gesperrt.",
        "This author is blocked.",
    ),

    // Comments & reactions
    "comments.title" => ("Kommentare ({})", "Comments ({})"),
    "comments.empty" => ("Noch keine Kommentare.", "No comments yet."),
    "comments.loading" => ("Kommentare werden geladen…", "Loading comments…"),
    "comments.reply" => ("Antworten", "Reply"),
    "comments.replying_to" => ("Antwort an {}", "Replying to {}"),
    "comments.cancel_reply" => ("Abbrechen", "Cancel"),
    "comments.placeholder" => ("Kommentar schreiben…", "Write a comment…"),
    "comments.send" => ("Senden", "Send"),
    "comments.guest_hint" => (
        "Zum Kommentieren oder Reagieren bitte anmelden.",
        "Sign in to comment or react.",
    ),
    "reactions.like" => ("Like", "Like"),
    "reactions.dislike" => ("Dislike", "Dislike"),

    // Live & chat
    "live.title" => ("Livestreams", "Live streams"),
    "live.now" => ("Jetzt live ({})", "Live now ({})"),
    "live.planned" => ("Geplant ({})", "Planned ({})"),
    "live.ended" => ("Beendet ({})", "Ended ({})"),
    "live.empty" => ("Aktuell keine Livestreams gefunden.", "No live streams found right now."),
    "live.loading" => ("Livestreams werden geladen…", "Loading live streams…"),
    "live.badge" => ("LIVE", "LIVE"),
    "live.watching" => ("{} schauen zu", "{} watching"),
    "live.stale" => ("VERALTET", "STALE"),
    "live.reconnect" => ("Neu verbinden", "Reconnect"),
    "live.jump_live_edge" => ("Zum Live-Rand springen", "Jump to live edge"),
    "login.reason.comment" => ("Zum Kommentieren anmelden", "Sign in to comment"),
    "login.reason.reaction" => ("Zum Reagieren anmelden", "Sign in to react"),
    "login.reason.live_chat" => ("Für den Live-Chat anmelden", "Sign in to chat"),
    "login.reason.follow" => ("Zum Abonnieren anmelden", "Sign in to subscribe"),
    "login.reason.report" => ("Zum Melden anmelden", "Sign in to report"),
    "login.reason.subscriptions" => ("Für deine Abos anmelden", "Sign in for subscriptions"),
    "notif.back" => ("← Mitteilungen", "← Notifications"),
    "notif.missing_video_detail" => (
        "Das zugehörige Video ist lokal nicht vorhanden.",
        "The referenced video is not available locally.",
    ),
    "notif.jump_target_label" => ("Antwort aus Mitteilung", "Reply from notification"),
    "live.no_recording" => (
        "Stream beendet – keine Aufzeichnung verfügbar.",
        "Stream ended – no recording available.",
    ),
    "live.chat_title" => ("Live-Chat", "Live chat"),
    "live.chat_empty" => ("Noch keine Chatnachrichten.", "No chat messages yet."),
    "live.trust_high" => ("Hohes Vertrauen ({} %)", "High trust ({}%)"),
    "live.trust_medium" => ("Mittleres Vertrauen ({} %)", "Medium trust ({}%)"),
    "live.trust_low" => ("Geringes Vertrauen ({} %)", "Low trust ({}%)"),
    "live.chat_load_older" => ("Ältere laden", "Load older"),
    "live.chat_jump_latest" => ("Zu den neuesten", "Jump to latest"),
    "live.chat_placeholder" => (
        "Nachricht schreiben… (Cmd/Strg+Enter sendet)",
        "Write a message… (Cmd/Ctrl+Enter sends)",
    ),
    "live.chat_emoji" => ("Emoji einfügen", "Insert emoji"),
    "live.chat_send" => ("Senden", "Send"),
    "live.chat_guest" => (
        "Zum Chatten bitte anmelden.",
        "Sign in to chat.",
    ),

    // Library & history
    "library.title" => ("Bibliothek", "Library"),
    "library.history" => ("Verlauf ({})", "History ({})"),
    "library.history_empty" => ("Noch kein lokaler Verlauf.", "No local watch history yet."),
    "library.clear_history" => ("Verlauf leeren", "Clear history"),
    "library.clear_confirm_title" => (
        "Lokalen Verlauf wirklich leeren?",
        "Clear local watch history?",
    ),
    "library.clear_confirm_body" => (
        "Alle gespeicherten Einträge und Abspielpositionen werden lokal gelöscht.",
        "All saved entries and playback positions will be removed locally.",
    ),
    "library.likes" => ("Likes ({})", "Likes ({})"),
    "library.playlists" => ("Playlists ({})", "Playlists ({})"),
    "playlists.title" => ("Playlists", "Playlists"),
    "playlists.liked" => ("Gefällt mir", "Liked videos"),
    "playlists.own_empty" => ("Noch keine eigenen Playlists.", "No playlists yet."),
    "playlists.unresolved" => ("{} nicht verfügbar", "{} unavailable"),
    "history.watched" => ("Angesehen {} · {}", "Watched {} · {}"),
    "history.title" => ("Verlauf", "History"),
    "history.today" => ("Heute", "Today"),
    "history.yesterday" => ("Gestern", "Yesterday"),
    "history.this_week" => ("Diese Woche", "This week"),
    "history.older" => ("Älter", "Older"),
    "profile.history" => ("Verlauf", "History"),
    "home.live_now" => ("Gerade live", "Live now"),
    "home.from_subs" => ("Neu aus deinen Abos", "New from subscriptions"),
    "home.discover" => ("Entdecken", "Discover"),
    "home.see_all" => ("Alle ansehen", "See all"),
    "richtext.nostr_video" => ("Nostr-Video", "Nostr video"),

    // Notifications
    "notif.title" => ("Antworten & Mitteilungen", "Replies & notifications"),
    "notif.empty" => ("Keine neuen Mitteilungen.", "No new notifications."),
    "notif.guest_hint" => (
        "Melde dich an, um Antworten auf deine Kommentare zu sehen.",
        "Sign in to view replies to your comments.",
    ),
    "notif.mark_all_read" => ("Alle gelesen", "Mark all read"),
    "notif.missing_target" => (
        "Zielvideo oder Kommentar nicht mehr verfügbar.",
        "Target video or comment is no longer available.",
    ),

    // Common dialogs
    "common.confirm" => ("Bestätigen", "Confirm"),
    "common.sign_in" => ("Anmelden", "Sign in"),
    "common.remove" => ("Entfernen", "Remove"),
    "common.refresh" => ("Aktualisieren", "Refresh"),
}

/// "5 minutes ago". `unit` counts from minutes over hours, days, weeks and months to years.
pub fn ago(lang: Language, n: u64, unit: usize) -> String {
    let forms: [[&str; 3]; 6] = match lang {
        Language::De => [
            ["Minute", "Minuten", ""],
            ["Stunde", "Stunden", ""],
            ["Tag", "Tagen", ""],
            ["Woche", "Wochen", ""],
            ["Monat", "Monaten", ""],
            ["Jahr", "Jahren", ""],
        ],
        Language::En => [
            ["minute", "minutes", ""],
            ["hour", "hours", ""],
            ["day", "days", ""],
            ["week", "weeks", ""],
            ["month", "months", ""],
            ["year", "years", ""],
        ],
        Language::Es => [
            ["minuto", "minutos", ""],
            ["hora", "horas", ""],
            ["día", "días", ""],
            ["semana", "semanas", ""],
            ["mes", "meses", ""],
            ["año", "años", ""],
        ],
        Language::Pt => [
            ["minuto", "minutos", ""],
            ["hora", "horas", ""],
            ["dia", "dias", ""],
            ["semana", "semanas", ""],
            ["mês", "meses", ""],
            ["ano", "anos", ""],
        ],
        Language::It => [
            ["minuto", "minuti", ""],
            ["ora", "ore", ""],
            ["giorno", "giorni", ""],
            ["settimana", "settimane", ""],
            ["mese", "mesi", ""],
            ["anno", "anni", ""],
        ],
        Language::Fr => [
            ["minute", "minutes", ""],
            ["heure", "heures", ""],
            ["jour", "jours", ""],
            ["semaine", "semaines", ""],
            ["mois", "mois", ""],
            ["an", "ans", ""],
        ],
        Language::Ru => [
            ["минуту", "минуты", "минут"],
            ["час", "часа", "часов"],
            ["день", "дня", "дней"],
            ["неделю", "недели", "недель"],
            ["месяц", "месяца", "месяцев"],
            ["год", "года", "лет"],
        ],
        Language::Ja => [
            ["分", "", ""],
            ["時間", "", ""],
            ["日", "", ""],
            ["週間", "", ""],
            ["か月", "", ""],
            ["年", "", ""],
        ],
    };
    let plural = match lang {
        Language::Ja => 0,
        Language::Ru => match (n % 10, n % 100) {
            (_, 11..=14) => 2,
            (1, _) => 0,
            (2..=4, _) => 1,
            _ => 2,
        },
        _ => usize::from(n != 1),
    };
    let unit = forms[unit][plural];
    match lang {
        Language::De => format!("vor {n} {unit}"),
        Language::Es => format!("hace {n} {unit}"),
        Language::Fr => format!("il y a {n} {unit}"),
        Language::Pt => format!("há {n} {unit}"),
        Language::En => format!("{n} {unit} ago"),
        Language::It => format!("{n} {unit} fa"),
        Language::Ru => format!("{n} {unit} назад"),
        Language::Ja => format!("{n}{unit}前"),
    }
}

/// Template translation: replaces each `{}` placeholder in order with `args`.
/// Extra args are ignored; missing args leave remaining placeholders as-is.
pub fn tf(lang: Language, key: &str, args: &[&str]) -> String {
    let template = tr(lang, key);
    let mut out = String::with_capacity(template.len());
    let mut args = args.iter();
    let mut rest = template;

    while let Some(idx) = rest.find("{}") {
        out.push_str(&rest[..idx]);
        match args.next() {
            Some(arg) => out.push_str(arg),
            None => out.push_str("{}"),
        }
        rest = &rest[idx + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "i18n_tests.rs"]
mod tests;
