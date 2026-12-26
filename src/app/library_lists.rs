//! Actions on the user's lists: watch later, saved videos and playlists. The dialogs are in
//! `library_dialog.rs`, everything without UI in [`crate::saved_videos`] and
//! [`crate::community::playlist_edit`].

use crate::community::delivery::OperationPhase;
use crate::community::library::KIND_PLAYLIST;
use crate::community::playlist_edit::{self, PlaylistChange};
use crate::community_ui::fetch_filters_once;
use crate::nip46::{SignOutcome, SignRequest};
use crate::saved_videos::{self, Progress, SavedVideos};
use crate::text_edit::TextEditBuffer;
use crate::*;
use nostr_sdk::prelude::{Event, Filter, Kind, PublicKey};
use std::collections::{HashMap, HashSet};

const REDRAW_INTERVAL: Duration = Duration::from_millis(400);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ListId {
    Later,
    Saved,
    /// `30005:<owner>:<identifier>`
    Playlist(String),
}

pub(crate) enum DialogContent {
    /// Where to put this video.
    Save(Box<VideoItem>),
    /// Change one list.
    Edit(ListId),
}

pub(crate) struct LibraryDialog {
    pub(crate) content: DialogContent,
    /// Title of a new playlist, or the changed title of this one.
    pub(crate) title: TextEditBuffer,
    pub(crate) typing: bool,
    /// What a second click will delete for good: an entry, or the whole list if empty.
    pub(crate) confirm: Option<String>,
}

struct Download {
    progress: Arc<Progress>,
    task: tokio::task::AbortHandle,
}

pub(crate) struct LibraryState {
    pub(crate) saved: SavedVideos,
    pub(crate) dialog: Option<LibraryDialog>,
    downloads: HashMap<String, Download>,
    /// Playlists whose newest version is being fetched, by address. New ones have none.
    busy: HashSet<String>,
}

impl Default for LibraryState {
    fn default() -> Self {
        Self {
            saved: SavedVideos::load(saved_videos::folder()),
            dialog: None,
            downloads: HashMap::new(),
            busy: HashSet::new(),
        }
    }
}

const NEW_PLAYLIST: &str = "new";

fn delivery_key(address: &str) -> String {
    format!("playlist:{address}")
}

impl NosTubeApp {
    pub(crate) fn open_save_dialog(&mut self, video: VideoItem, cx: &mut Context<Self>) {
        self.community.index_videos(std::slice::from_ref(&video));
        self.open_library_dialog(DialogContent::Save(Box::new(video)), String::new(), cx);
    }

    pub(crate) fn open_list_editor(&mut self, list: ListId, title: String, cx: &mut Context<Self>) {
        self.open_library_dialog(DialogContent::Edit(list), title, cx);
    }

    fn open_library_dialog(
        &mut self,
        content: DialogContent,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let mut title = TextEditBuffer::new();
        title.set_text(&text);
        self.search_focused = false;
        self.community.active_input = community_ui::ActiveCommunityInput::None;
        self.library.dialog = Some(LibraryDialog {
            content,
            title,
            typing: false,
            confirm: None,
        });
        cx.notify();
    }

    pub(crate) fn close_library_dialog(&mut self, cx: &mut Context<Self>) {
        self.library.dialog = None;
        cx.notify();
    }

    pub(crate) fn toggle_watch_later(&mut self, video: &VideoItem, cx: &mut Context<Self>) {
        if is_local_video_item(video) {
            return;
        }
        let added = self.library.saved.toggle_later(video);
        let key = if added {
            "library.later_added"
        } else {
            "library.later_removed"
        };
        self.set_notice(tr(self.settings.language, key), cx);
    }

    /// The first `Some` is a running download, the second its share if known.
    pub(crate) fn download_progress(&self, video: &VideoItem) -> Option<Option<u8>> {
        let download = self
            .library
            .downloads
            .get(&video.video_ref().canonical_key())?;
        Some(download.progress.percent())
    }

    pub(crate) fn start_download(&mut self, video: VideoItem, cx: &mut Context<Self>) {
        let key = video.video_ref().canonical_key();
        if self.library.downloads.contains_key(&key)
            || self.library.saved.file_of(&video).is_some()
            || !saved_videos::can_save(&video)
        {
            return;
        }
        let progress = Arc::new(Progress::default());
        let task = self.runtime.spawn(saved_videos::save_file(
            video.clone(),
            self.library.saved.dir().to_path_buf(),
            media_cache::MediaCache::global().clone(),
            progress.clone(),
        ));
        self.library.downloads.insert(
            key.clone(),
            Download {
                progress,
                task: task.abort_handle(),
            },
        );
        let redraw_key = key.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REDRAW_INTERVAL).await;
                let running = this.update(cx, |this, cx| {
                    cx.notify();
                    this.library.downloads.contains_key(&redraw_key)
                });
                if !matches!(running, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            // Cancelled: `cancel_download` has cleaned up.
            let Ok(result) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.library.downloads.remove(&key);
                let lang = this.settings.language;
                let title = truncate_chars(&video.title, 36);
                let notice = match result {
                    Ok((file, bytes)) => {
                        this.library.saved.add_file(video, file, bytes);
                        tf(lang, "library.saved", &[&title])
                    }
                    Err(err) => {
                        eprintln!("[saved] download failed: {err:#}");
                        tf(lang, "library.save_failed", &[&title])
                    }
                };
                this.set_notice(notice, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn cancel_download(&mut self, video: &VideoItem, cx: &mut Context<Self>) {
        let key = video.video_ref().canonical_key();
        if let Some(download) = self.library.downloads.remove(&key) {
            download.task.abort();
        }
        cx.notify();
    }

    pub(crate) fn delete_saved_video(&mut self, video: &VideoItem, cx: &mut Context<Self>) {
        let lang = self.settings.language;
        let notice = match self.library.saved.delete_file(video) {
            Ok(()) => tr(lang, "library.deleted").to_string(),
            Err(err) => tf(lang, "common.error_detail", &[&err.to_string()]),
        };
        self.set_notice(notice, cx);
    }

    /// Where the player looks for a video, best place first.
    pub(crate) fn playback_urls(&self, video: &VideoItem) -> Vec<String> {
        if is_local_video_item(video) {
            return video.video_urls.clone();
        }
        let now = Instant::now();
        let blob = crate::blossom_discovery::blob_identity_from_urls(&video.video_urls);
        let author_servers = self
            .blossom_failover
            .author_servers
            .get_fresh(&video.pubkey, now)
            .unwrap_or(&[]);
        let nip94_urls = blob
            .as_ref()
            .and_then(|(hash, _)| self.blossom_failover.blob_mirrors.get_fresh(hash, now))
            .unwrap_or(&[]);
        let own_servers = self.settings.active_blossom_servers();
        let mut urls = crate::blossom_discovery::merge_failover_urls(
            &video.video_urls,
            author_servers,
            nip94_urls,
            &own_servers,
            blob.as_ref().map(|(h, _)| h.as_str()),
            blob.as_ref().and_then(|(_, e)| e.as_deref()),
        );
        if let Some(path) = self.library.saved.file_of(video) {
            urls.insert(0, path.to_string_lossy().into_owned());
        } else if self.settings.cache_videos {
            let cache = media_cache::MediaCache::global();
            if let Some(path) = cache.find_cached_video(&urls) {
                urls.insert(0, path.to_string_lossy().into_owned());
            } else if let Some(proxy) = &self.video_proxy
                && let Some(proxy_url) = proxy.proxy_url_for(urls.clone())
            {
                urls.insert(0, proxy_url);
            }
        }
        urls
    }

    /// Asynchronously fetches the creator's BUD-03 `kind 10063` server list and NIP-94
    /// `kind 1063` `x`-tag mirrors for a video's Blossom blob, pushing newly discovered URLs
    /// straight into the active video proxy session for live failover.
    pub(crate) fn ensure_blossom_mirrors_fetched(
        &mut self,
        video: &VideoItem,
        cx: &mut Context<Self>,
    ) {
        if is_local_video_item(video) {
            return;
        }
        let Some((sha256, ext)) =
            crate::blossom_discovery::blob_identity_from_urls(&video.video_urls)
        else {
            return;
        };
        let now = Instant::now();
        let mut relays = self
            .community
            .author_relays
            .get_fresh(&video.pubkey, now)
            .map(|l| l.outbox_relays.clone())
            .unwrap_or_default();
        relays.extend(self.settings.active_relays());
        if relays.is_empty() {
            return;
        }

        if is_real_author_pubkey(&video.pubkey)
            && self
                .blossom_failover
                .author_servers
                .begin_fetch(&video.pubkey, now)
        {
            let pubkey = video.pubkey.clone();
            let fetch_pubkey = pubkey.clone();
            let fetch_relays = relays.clone();
            let hash = sha256.clone();
            let ext_opt = ext.clone();
            let (tx, rx) = oneshot::channel();
            self.runtime.spawn(async move {
                let servers = crate::blossom_discovery::fetch_author_blossom_servers(
                    &fetch_relays,
                    &fetch_pubkey,
                )
                .await;
                let _ = tx.send(servers);
            });
            cx.spawn(async move |this, cx| {
                let Ok(servers) = rx.await else {
                    return;
                };
                let _ = this.update(cx, |this, _| {
                    let mirror_urls: Vec<String> =
                        crate::blossom::mirrors(&servers, &hash, ext_opt.as_deref()).collect();
                    this.blossom_failover
                        .author_servers
                        .store(&pubkey, servers, Instant::now());
                    if !mirror_urls.is_empty()
                        && let Some(proxy) = &this.video_proxy
                    {
                        proxy.add_candidates_for_hash(&hash, mirror_urls);
                    }
                });
            })
            .detach();
        }

        if self.blossom_failover.blob_mirrors.begin_fetch(&sha256, now) {
            let hash = sha256.clone();
            let fetch_hash = sha256;
            let (tx, rx) = oneshot::channel();
            self.runtime.spawn(async move {
                let urls =
                    crate::blossom_discovery::fetch_nip94_mirrors_by_hash(&relays, &fetch_hash)
                        .await;
                let _ = tx.send(urls);
            });
            cx.spawn(async move |this, cx| {
                let Ok(urls) = rx.await else {
                    return;
                };
                let _ = this.update(cx, |this, _| {
                    this.blossom_failover
                        .blob_mirrors
                        .store(&hash, urls.clone(), Instant::now());
                    if !urls.is_empty()
                        && let Some(proxy) = &this.video_proxy
                    {
                        proxy.add_candidates_for_hash(&hash, urls);
                    }
                });
            })
            .detach();
        }
    }

    /// Whether a change to this playlist is on its way.
    pub(crate) fn playlist_busy(&self, address: &str) -> bool {
        self.library.busy.contains(address)
            || self
                .community
                .delivery
                .get(&delivery_key(address))
                .is_some_and(|op| {
                    matches!(op.phase, OperationPhase::Signing | OperationPhase::Sending)
                })
    }

    pub(crate) fn new_playlist_busy(&self) -> bool {
        self.playlist_busy(NEW_PLAYLIST)
    }

    /// Fetches the newest version first: another device may have changed the playlist, and
    /// what is published here replaces all of it.
    pub(crate) fn change_playlist(
        &mut self,
        address: String,
        change: PlaylistChange,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.account_session.clone() else {
            self.open_login_panel_for(Some(LoginReason::Playlist), cx);
            return;
        };
        let owner = session.user_pubkey.clone();
        let Ok(author) = PublicKey::from_hex(&owner) else {
            return;
        };
        if self.playlist_busy(&address) || !self.library.busy.insert(address.clone()) {
            return;
        }
        let ticket = self.session_state.current_ticket();
        let identifier = playlist_edit::identifier_in(&address).to_owned();
        let filter = Filter::new()
            .kind(Kind::from_u16(KIND_PLAYLIST))
            .author(author)
            .identifier(&identifier);
        let plan = self.session_state.relay_plan(&self.settings.relays);
        let mut relays = plan.read_relays;
        relays.extend(plan.write_relays);
        relays.sort();
        relays.dedup();
        let task = self
            .runtime
            .spawn(async move { fetch_filters_once(&relays, vec![filter], 5).await });
        cx.spawn(async move |this, cx| {
            let fetched = task.await;
            let _ = this.update(cx, |this, cx| {
                this.library.busy.remove(&address);
                cx.notify();
                if !this.session_state.is_current(&ticket) {
                    return;
                }
                let Ok(Ok(fetched)) = fetched else {
                    this.set_notice(tr(this.settings.language, "library.not_reached"), cx);
                    return;
                };
                let known = fetched.iter().chain(&this.community.own_playlists);
                let Some(current) = playlist_edit::newest(known, &owner, &identifier).cloned()
                else {
                    return;
                };
                let request =
                    playlist_edit::change_request(&current, &change, &owner, ticket.generation);
                this.remember_playlist(current);
                // None: another device has already made this change.
                if let Some(request) = request {
                    this.sign_playlist(session, address, request, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn create_playlist(
        &mut self,
        title: &str,
        first: Option<&VideoItem>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.account_session.clone() else {
            self.open_login_panel_for(Some(LoginReason::Playlist), cx);
            return false;
        };
        let mut id = [0u8; 8];
        if self.new_playlist_busy() || getrandom::fill(&mut id).is_err() {
            return false;
        }
        let owner = session.user_pubkey.clone();
        let generation = self.session_state.current_ticket().generation;
        let request = playlist_edit::create_request(
            title,
            &media_cache::hex_encode(&id),
            first.map(VideoItem::video_ref).as_ref(),
            &owner,
            generation,
        );
        let Some(request) = request else {
            return false;
        };
        self.sign_playlist(session, NEW_PLAYLIST.to_owned(), request, cx);
        true
    }

    pub(crate) fn delete_playlist(&mut self, address: &str, cx: &mut Context<Self>) {
        let Some(session) = self.account_session.clone() else {
            return;
        };
        if self.playlist_busy(address) {
            return;
        }
        let generation = self.session_state.current_ticket().generation;
        let request = playlist_edit::delete_request(address, &session.user_pubkey, generation);
        self.sign_playlist(session, address.to_owned(), request, cx);
    }

    fn sign_playlist(
        &mut self,
        session: Nip46Session,
        address: String,
        request: SignRequest,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_signed_action(
            session,
            delivery_key(&address),
            request,
            |this, event, cx| {
                if event.kind.as_u16() == KIND_PLAYLIST {
                    this.remember_playlist(event);
                } else {
                    this.community.own_deletions.push(event);
                }
                this.set_notice(tr(this.settings.language, "library.playlist_saved"), cx);
            },
            |this, outcome, cx| {
                let lang = this.settings.language;
                let notice = match outcome {
                    Some(SignOutcome::Rejected { .. } | SignOutcome::Cancelled) => {
                        "library.playlist_rejected"
                    }
                    Some(SignOutcome::Timeout) => "library.playlist_timeout",
                    // Signed, but no relay took it: the delivery list offers to send it again.
                    _ => "library.playlist_failed",
                };
                this.set_notice(tr(lang, notice), cx);
            },
            cx,
        );
    }

    fn remember_playlist(&mut self, event: Event) {
        let identifier = playlist_edit::identifier_of(&event);
        self.community
            .own_playlists
            .retain(|old| playlist_edit::identifier_of(old) != identifier);
        self.community.own_playlists.push(event);
    }
}
