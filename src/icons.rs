use std::borrow::Cow;

use gpui::{
    AssetSource, IntoElement, Result, SharedString, Styled, TransformationMatrix, canvas, px,
};

/// Embedded Lucide monochrome SVG icons matching `nostube` web.
pub struct EmbeddedAssets;

impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: Option<&'static [u8]> = match path {
            "flags/de.svg" => Some(include_bytes!("../assets/flags/de.svg")),
            "flags/en.svg" => Some(include_bytes!("../assets/flags/en.svg")),
            "flags/es.svg" => Some(include_bytes!("../assets/flags/es.svg")),
            "flags/pt.svg" => Some(include_bytes!("../assets/flags/pt.svg")),
            "flags/fr.svg" => Some(include_bytes!("../assets/flags/fr.svg")),
            "flags/it.svg" => Some(include_bytes!("../assets/flags/it.svg")),
            "flags/ru.svg" => Some(include_bytes!("../assets/flags/ru.svg")),
            "flags/ja.svg" => Some(include_bytes!("../assets/flags/ja.svg")),
            "icons/menu.svg" => Some(include_bytes!("../assets/icons/menu.svg")),
            "icons/layout-grid.svg" => Some(include_bytes!("../assets/icons/layout-grid.svg")),
            "icons/message-circle.svg" => {
                Some(include_bytes!("../assets/icons/message-circle.svg"))
            }
            "icons/info.svg" => Some(include_bytes!("../assets/icons/info.svg")),
            "icons/bell.svg" => Some(include_bytes!("../assets/icons/bell.svg")),
            "icons/thumbs-up.svg" => Some(include_bytes!("../assets/icons/thumbs-up.svg")),
            "icons/thumbs-down.svg" => Some(include_bytes!("../assets/icons/thumbs-down.svg")),
            "icons/play.svg" => Some(include_bytes!("../assets/icons/play.svg")),
            "icons/pause.svg" => Some(include_bytes!("../assets/icons/pause.svg")),
            "icons/skip-back.svg" => Some(include_bytes!("../assets/icons/skip-back.svg")),
            "icons/skip-forward.svg" => Some(include_bytes!("../assets/icons/skip-forward.svg")),
            "icons/rotate-ccw.svg" => Some(include_bytes!("../assets/icons/rotate-ccw.svg")),
            "icons/rotate-cw.svg" => Some(include_bytes!("../assets/icons/rotate-cw.svg")),
            "icons/shuffle.svg" => Some(include_bytes!("../assets/icons/shuffle.svg")),
            "icons/repeat.svg" => Some(include_bytes!("../assets/icons/repeat.svg")),
            "icons/repeat-1.svg" => Some(include_bytes!("../assets/icons/repeat-1.svg")),
            "icons/shield.svg" => Some(include_bytes!("../assets/icons/shield.svg")),
            "icons/volume-1.svg" => Some(include_bytes!("../assets/icons/volume-1.svg")),
            "icons/volume-2.svg" => Some(include_bytes!("../assets/icons/volume-2.svg")),
            "icons/volume-x.svg" => Some(include_bytes!("../assets/icons/volume-x.svg")),
            "icons/maximize.svg" => Some(include_bytes!("../assets/icons/maximize.svg")),
            "icons/minimize.svg" => Some(include_bytes!("../assets/icons/minimize.svg")),
            "icons/panel-left.svg" => Some(include_bytes!("../assets/icons/panel-left.svg")),
            "icons/panel-right.svg" => Some(include_bytes!("../assets/icons/panel-right.svg")),
            "icons/user.svg" => Some(include_bytes!("../assets/icons/user.svg")),
            "icons/bookmark.svg" => Some(include_bytes!("../assets/icons/bookmark.svg")),
            "icons/download.svg" => Some(include_bytes!("../assets/icons/download.svg")),
            "icons/cast.svg" => Some(include_bytes!("../assets/icons/cast.svg")),
            "icons/ellipsis.svg" => Some(include_bytes!("../assets/icons/ellipsis.svg")),
            "icons/history.svg" => Some(include_bytes!("../assets/icons/history.svg")),
            "icons/log-out.svg" => Some(include_bytes!("../assets/icons/log-out.svg")),
            "icons/pin.svg" => Some(include_bytes!("../assets/icons/pin.svg")),
            "icons/copy.svg" => Some(include_bytes!("../assets/icons/copy.svg")),
            "icons/x.svg" => Some(include_bytes!("../assets/icons/x.svg")),
            "icons/chevron-down.svg" => Some(include_bytes!("../assets/icons/chevron-down.svg")),
            "icons/chevron-right.svg" => Some(include_bytes!("../assets/icons/chevron-right.svg")),
            "icons/chevron-up.svg" => Some(include_bytes!("../assets/icons/chevron-up.svg")),
            "icons/arrow-up.svg" => Some(include_bytes!("../assets/icons/arrow-up.svg")),
            "icons/arrow-down.svg" => Some(include_bytes!("../assets/icons/arrow-down.svg")),
            "icons/arrow-left.svg" => Some(include_bytes!("../assets/icons/arrow-left.svg")),
            "icons/share-2.svg" => Some(include_bytes!("../assets/icons/share-2.svg")),
            "icons/check.svg" => Some(include_bytes!("../assets/icons/check.svg")),
            "icons/refresh-cw.svg" => Some(include_bytes!("../assets/icons/refresh-cw.svg")),
            "icons/radio.svg" => Some(include_bytes!("../assets/icons/radio.svg")),
            "icons/search.svg" => Some(include_bytes!("../assets/icons/search.svg")),
            "icons/smile.svg" => Some(include_bytes!("../assets/icons/smile.svg")),
            "icons/zap.svg" => Some(include_bytes!("../assets/icons/zap.svg")),
            "icons/list-video.svg" => Some(include_bytes!("../assets/icons/list-video.svg")),
            "icons/settings.svg" => Some(include_bytes!("../assets/icons/settings.svg")),
            "icons/sparkles.svg" => Some(include_bytes!("../assets/icons/sparkles.svg")),
            "icons/hard-drive.svg" => Some(include_bytes!("../assets/icons/hard-drive.svg")),
            "icons/server.svg" => Some(include_bytes!("../assets/icons/server.svg")),
            "icons/database.svg" => Some(include_bytes!("../assets/icons/database.svg")),
            _ => None,
        };
        Ok(bytes.map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path.is_empty() || path == "icons" || path == "icons/" {
            return Ok(vec![
                "icons/menu.svg".into(),
                "icons/layout-grid.svg".into(),
                "icons/message-circle.svg".into(),
                "icons/info.svg".into(),
                "icons/bell.svg".into(),
                "icons/thumbs-up.svg".into(),
                "icons/thumbs-down.svg".into(),
                "icons/play.svg".into(),
                "icons/pause.svg".into(),
                "icons/skip-back.svg".into(),
                "icons/skip-forward.svg".into(),
                "icons/rotate-ccw.svg".into(),
                "icons/rotate-cw.svg".into(),
                "icons/shield.svg".into(),
                "icons/volume-1.svg".into(),
                "icons/volume-2.svg".into(),
                "icons/volume-x.svg".into(),
                "icons/maximize.svg".into(),
                "icons/minimize.svg".into(),
                "icons/panel-left.svg".into(),
                "icons/panel-right.svg".into(),
                "icons/copy.svg".into(),
                "icons/x.svg".into(),
                "icons/chevron-down.svg".into(),
                "icons/chevron-right.svg".into(),
                "icons/chevron-up.svg".into(),
                "icons/arrow-up.svg".into(),
                "icons/arrow-down.svg".into(),
                "icons/arrow-left.svg".into(),
                "icons/share-2.svg".into(),
                "icons/check.svg".into(),
                "icons/refresh-cw.svg".into(),
                "icons/radio.svg".into(),
                "icons/search.svg".into(),
                "icons/smile.svg".into(),
                "icons/zap.svg".into(),
                "icons/sparkles.svg".into(),
                "icons/list-video.svg".into(),
                "icons/settings.svg".into(),
                "icons/hard-drive.svg".into(),
                "icons/server.svg".into(),
                "icons/database.svg".into(),
                "icons/ellipsis.svg".into(),
                "icons/cast.svg".into(),
                "icons/download.svg".into(),
                "icons/bookmark.svg".into(),
            ]);
        }
        Ok(Vec::new())
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Menu,
    LayoutGrid,
    MessageCircle,
    Info,
    Bell,
    ThumbsUp,
    ThumbsDown,
    Play,
    Pause,
    SkipBack,
    SkipForward,
    RotateCcw,
    RotateCw,
    Shuffle,
    Repeat,
    Repeat1,
    Shield,
    Volume1,
    Volume2,
    VolumeX,
    Maximize,
    Minimize,
    PanelLeft,
    PanelRight,
    Copy,
    LogOut,
    History,
    Ellipsis,
    Cast,
    Download,
    Bookmark,
    Pin,
    User,
    X,
    ChevronDown,
    ChevronRight,
    ChevronUp,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    Share2,
    Check,
    RefreshCw,
    Radio,
    Search,
    ListVideo,
    Settings,
    Sparkles,
    Smile,
    Zap,
    HardDrive,
    Server,
    Database,
}

impl Icon {
    pub fn path(self) -> &'static str {
        match self {
            Self::Menu => "icons/menu.svg",
            Self::LayoutGrid => "icons/layout-grid.svg",
            Self::MessageCircle => "icons/message-circle.svg",
            Self::Info => "icons/info.svg",
            Self::Bell => "icons/bell.svg",
            Self::ThumbsUp => "icons/thumbs-up.svg",
            Self::ThumbsDown => "icons/thumbs-down.svg",
            Self::Play => "icons/play.svg",
            Self::Pause => "icons/pause.svg",
            Self::SkipBack => "icons/skip-back.svg",
            Self::SkipForward => "icons/skip-forward.svg",
            Self::RotateCcw => "icons/rotate-ccw.svg",
            Self::RotateCw => "icons/rotate-cw.svg",
            Self::Shuffle => "icons/shuffle.svg",
            Self::Repeat => "icons/repeat.svg",
            Self::Repeat1 => "icons/repeat-1.svg",
            Self::Shield => "icons/shield.svg",
            Self::Volume1 => "icons/volume-1.svg",
            Self::Volume2 => "icons/volume-2.svg",
            Self::VolumeX => "icons/volume-x.svg",
            Self::Maximize => "icons/maximize.svg",
            Self::Minimize => "icons/minimize.svg",
            Self::PanelLeft => "icons/panel-left.svg",
            Self::PanelRight => "icons/panel-right.svg",
            Self::Copy => "icons/copy.svg",
            Self::LogOut => "icons/log-out.svg",
            Self::Bookmark => "icons/bookmark.svg",
            Self::Download => "icons/download.svg",
            Self::Cast => "icons/cast.svg",
            Self::Ellipsis => "icons/ellipsis.svg",
            Self::History => "icons/history.svg",
            Self::Pin => "icons/pin.svg",
            Self::User => "icons/user.svg",
            Self::X => "icons/x.svg",
            Self::ChevronDown => "icons/chevron-down.svg",
            Self::ChevronRight => "icons/chevron-right.svg",
            Self::ChevronUp => "icons/chevron-up.svg",
            Self::ArrowUp => "icons/arrow-up.svg",
            Self::ArrowDown => "icons/arrow-down.svg",
            Self::ArrowLeft => "icons/arrow-left.svg",
            Self::Share2 => "icons/share-2.svg",
            Self::Check => "icons/check.svg",
            Self::RefreshCw => "icons/refresh-cw.svg",
            Self::Radio => "icons/radio.svg",
            Self::Search => "icons/search.svg",
            Self::ListVideo => "icons/list-video.svg",
            Self::Settings => "icons/settings.svg",
            Self::Sparkles => "icons/sparkles.svg",
            Self::Smile => "icons/smile.svg",
            Self::Zap => "icons/zap.svg",
            Self::HardDrive => "icons/hard-drive.svg",
            Self::Server => "icons/server.svg",
            Self::Database => "icons/database.svg",
        }
    }
}

/// Renders a monochrome Lucide SVG icon inheriting `window.text_style().color`.
pub fn icon(i: Icon, size: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let color = window.text_style().color;
            let _ = window.paint_svg(
                bounds,
                SharedString::from(i.path()),
                None,
                TransformationMatrix::default(),
                color,
                cx,
            );
        },
    )
    .size(px(size))
    .flex_shrink_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_ICONS: &[Icon] = &[
        Icon::Menu,
        Icon::LayoutGrid,
        Icon::MessageCircle,
        Icon::Info,
        Icon::Bell,
        Icon::ThumbsUp,
        Icon::ThumbsDown,
        Icon::Play,
        Icon::Pause,
        Icon::SkipBack,
        Icon::SkipForward,
        Icon::RotateCcw,
        Icon::RotateCw,
        Icon::Shield,
        Icon::Volume1,
        Icon::Volume2,
        Icon::VolumeX,
        Icon::Maximize,
        Icon::Minimize,
        Icon::PanelLeft,
        Icon::PanelRight,
        Icon::Copy,
        Icon::X,
        Icon::ChevronDown,
        Icon::ChevronRight,
        Icon::ChevronUp,
        Icon::ArrowUp,
        Icon::ArrowDown,
        Icon::ArrowLeft,
        Icon::Share2,
        Icon::Check,
        Icon::RefreshCw,
        Icon::Radio,
        Icon::Search,
    ];

    #[test]
    fn all_icon_variants_are_listed_in_icons_and_root() {
        let icons_list = EmbeddedAssets.list("icons").expect("list icons");
        let root_list = EmbeddedAssets.list("").expect("list root");

        for icon in ALL_ICONS {
            let path = icon.path();
            assert!(
                icons_list.iter().any(|p| p.as_ref() == path),
                "missing {path} from list(\"icons\")"
            );
            assert!(
                root_list.iter().any(|p| p.as_ref() == path),
                "missing {path} from list(\"\")"
            );
        }
    }

    #[test]
    fn every_listed_asset_loads_valid_lucide_svg() {
        for path in EmbeddedAssets.list("icons").expect("list icons") {
            let bytes = EmbeddedAssets
                .load(path.as_ref())
                .expect("load asset")
                .unwrap_or_else(|| panic!("expected bytes for {path}"));
            let svg = std::str::from_utf8(&bytes).expect("valid utf-8 svg");

            assert!(svg.starts_with("<svg"), "{path} should start with <svg");
            assert!(
                svg.contains(r#"xmlns="http://www.w3.org/2000/svg""#),
                "{path} missing SVG xmlns"
            );
            assert!(
                svg.contains(r#"viewBox="0 0 24 24""#),
                "{path} missing viewBox=\"0 0 24 24\""
            );
        }
    }

    #[test]
    fn unknown_asset_and_directory_return_empty() {
        assert!(
            EmbeddedAssets
                .load("icons/does-not-exist.svg")
                .expect("load unknown")
                .is_none()
        );
        assert!(
            EmbeddedAssets
                .list("unknown")
                .expect("list unknown")
                .is_empty()
        );
    }
}
