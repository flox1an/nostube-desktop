use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum RightSidebarTab {
    #[default]
    Info,
    Comments,
    Related,
    /// Only offered while a playlist is playing.
    Playlist,
    Chat,
}

/// Status shown in the Live tab (mirrors nostube web's `live | planned | ended`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum LiveStatusFilter {
    #[default]
    Live,
    Planned,
    Ended,
}

pub(crate) struct SimpleTooltip {
    pub(crate) text: SharedString,
}

impl Render for SimpleTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(0x1f1f2a))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .text_xs()
            .text_color(rgb(TEXT_PRIMARY))
            .child(self.text.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum AuthorTab {
    Videos,
    Playlists,
    Shorts,
    Audio,
    Clips,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum MainViewMode {
    Player,
    Shorts,
    ShortsGrid,
    AudioGrid,
    AudioArtist,
    AudioAlbum,
    AudioPlayer,
    BrowseGrid,
    AuthorFull(AuthorTab),
    Subscriptions,
    Live,
    Library,
    History,
    Notifications,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NavSnapshot {
    pub(crate) main_view_mode: MainViewMode,
    pub(crate) browse_mode: BrowseMode,
    pub(crate) active_author_pubkey: Option<String>,
    /// Audio artist page: artist key and the uploader of the link that opened it.
    pub(crate) audio_artist: Option<(String, String)>,
    pub(crate) audio_album: Option<String>,
    /// The search has its "Shorts" filter from the Shorts page.
    pub(crate) shorts_filter: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoginReason {
    Comment,
    Reaction,
    LiveChat,
    Follow,
    Report,
    Subscriptions,
    Playlist,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LoginPhase {
    Idle,
    Waiting,
    Expired,
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BrowseMode {
    Feed,
    Search(String),
    Tag(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SearchIntent {
    Empty,
    Tag(String),
    Query(String),
}

pub(crate) fn parse_search_intent(input: &str) -> SearchIntent {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed == "#" {
        return SearchIntent::Empty;
    }
    if let Some(tag) = trimmed.strip_prefix('#') {
        let tag = tag.trim();
        if !tag.is_empty() {
            return SearchIntent::Tag(tag.to_lowercase());
        }
    }
    SearchIntent::Query(trimmed.to_string())
}

#[derive(Clone, Debug)]
pub(crate) enum ActiveQueue {
    GlobalFeed,
    ShortsFeed,
    AuthorVideos,
    AuthorShorts,
    Playlist {
        title: String,
        videos: Arc<[VideoItem]>,
    },
    Related {
        videos: Arc<Vec<VideoItem>>,
    },
    /// A fixed list in its own order: the history, or a channel's videos.
    Fixed {
        videos: Arc<[VideoItem]>,
    },
}
