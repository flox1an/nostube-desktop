use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum RightSidebarTab {
    #[default]
    Info,
    Comments,
    Related,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SidebarMode {
    Feed,
    AuthorOverview,
    PlaylistQueue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuthorTab {
    Videos,
    Playlists,
    Shorts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MainViewMode {
    Player,
    Shorts,
    ShortsGrid,
    BrowseGrid,
    AuthorFull(AuthorTab),
    Subscriptions,
    Live,
    Library,
    History,
    Notifications,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SavedSidebarLayout {
    pub(crate) show_feed: bool,
    pub(crate) show_info: bool,
    pub(crate) right_tab: RightSidebarTab,
}

#[derive(Clone, Debug)]
pub(crate) struct NavSnapshot {
    pub(crate) main_view_mode: MainViewMode,
    pub(crate) sidebar_mode: SidebarMode,
    pub(crate) show_feed_sidebar: bool,
    pub(crate) browse_mode: BrowseMode,
    pub(crate) active_author_pubkey: Option<String>,
    pub(crate) label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoginReason {
    Comment,
    Reaction,
    LiveChat,
    Follow,
    Report,
    Subscriptions,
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
    History {
        videos: Arc<[VideoItem]>,
    },
}
