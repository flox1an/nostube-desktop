//! What the audio views show at a given window size. Pure, so that every size can be tested.

pub(crate) const PADDING: f32 = 16.0;
pub(crate) const COLUMN_MAX: f32 = 520.0;
/// Height of the one-line bar of small windows, without and with the progress line.
const COMPACT_ROW: f32 = 48.0;
const COMPACT_ROW_PROGRESS: f32 = 62.0;
/// Lower windows drop the progress line.
const PROGRESS_MIN_HEIGHT: f32 = 160.0;
/// The smallest window: a cover, the names and the play button.
pub(crate) const MIN_WINDOW_HEIGHT: f32 = 64.0;
/// Width the mini player keeps free beside its cover.
const MINI_BODY: f32 = 160.0;

const COVER_MAX: f32 = 300.0;
const COVER_PREFERRED: f32 = 190.0;
const COVER_MIN: f32 = 80.0;
const WIDE_COVER_MAX: f32 = 560.0;
/// Below this width the side column gets too narrow for the controls.
const WIDE_MIN_WIDTH: f32 = 560.0;
/// Title, artist, progress and the transport buttons with their gaps.
const ESSENTIAL: f32 = 180.0;
// What each further part adds to that, from the line heights and gaps of the player.
const LARGE_TITLE: f32 = 13.0;
const UTILITIES: f32 = 48.0;
const ALBUM_LINE: f32 = 24.0;
const GENRES: f32 = 34.0;
const DESCRIPTION: f32 = 46.0;
const MIN_COLUMN: f32 = 208.0;

/// The full player: cover, track, progress and controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Full {
    /// Cover beside the column instead of above it.
    pub(crate) wide: bool,
    /// `None` when there is no room for it.
    pub(crate) cover: Option<f32>,
    pub(crate) column: f32,
    pub(crate) large_title: bool,
    // In the order in which they are given up, last first.
    pub(crate) utilities: bool,
    pub(crate) album_line: bool,
    pub(crate) genres: bool,
    pub(crate) description: bool,
    pub(crate) modes: bool,
    pub(crate) volume_slider: bool,
    pub(crate) queue_position: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PlayerLayout {
    Full(Full),
    /// A one-line bar at the bottom under a large cover.
    Compact {
        cover: f32,
    },
    /// Too low for that: the whole window, without top bar.
    Mini(Mini),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mini {
    pub(crate) cover: f32,
    /// The cover fills the height, without margin.
    pub(crate) flush: bool,
    /// Names above the buttons instead of beside them.
    pub(crate) stacked: bool,
    pub(crate) progress: bool,
    pub(crate) skip: bool,
}

fn mini_layout(width: f32, height: f32) -> Mini {
    let flush = width - height >= MINI_BODY;
    let cover = if flush {
        height
    } else {
        (width - MINI_BODY).min(height - 16.0).max(0.0)
    };
    let stacked = height >= 100.0;
    Mini {
        cover: cover.floor(),
        flush,
        stacked,
        progress: height >= 120.0,
        skip: stacked || width - cover >= 280.0,
    }
}

/// One line under a large cover, or the mini player if no large cover fits.
fn compact_layout(width: f32, height: f32) -> PlayerLayout {
    let side = (height - COMPACT_ROW_PROGRESS - 2.0 * PADDING)
        .min(width - 2.0 * PADDING)
        .min(COVER_MAX);
    if side < COVER_MIN {
        return PlayerLayout::Mini(mini_layout(width, height));
    }
    PlayerLayout::Compact {
        cover: side.floor(),
    }
}

pub(crate) fn player_layout(width: f32, height: f32) -> PlayerLayout {
    let inner_w = width - 2.0 * PADDING;
    // The top bar fades in over the player, so no room is kept for it and the content
    // sits in the middle of the whole window.
    let inner_h = height - 2.0 * PADDING;
    if inner_w < MIN_COLUMN || inner_h < ESSENTIAL {
        return compact_layout(width, height);
    }
    let wide = width >= WIDE_MIN_WIDTH && width > height * 1.2;
    let cover_gap = 20.0;
    // Height the column may use, and the cover's share of it when they are stacked.
    let budget = if wide {
        inner_h
    } else {
        inner_h - COVER_PREFERRED.min(inner_w) - cover_gap
    };
    // The column is only known later, so a tall window reserves the large title.
    let mut used = ESSENTIAL + if height >= 480.0 { LARGE_TITLE } else { 0.0 };
    let mut fits = |extra: f32| {
        let fits = used + extra <= budget;
        if fits {
            used += extra;
        }
        fits
    };
    let utilities = fits(UTILITIES);
    let album_line = utilities && fits(ALBUM_LINE);
    let genres = album_line && fits(GENRES);
    let description = genres && fits(DESCRIPTION);

    let side = if wide {
        inner_h.min(width * 0.42).min(WIDE_COVER_MAX)
    } else {
        (inner_h - used - cover_gap)
            .min(inner_w)
            .min((height * 0.38).max(COVER_PREFERRED))
            .min(COVER_MAX)
    };
    // The cover is never given up: without room for it the bar layout takes over.
    if side < COVER_MIN {
        return compact_layout(width, height);
    }
    let cover = Some(side.floor());
    let beside = if wide { side.floor() + 40.0 } else { 0.0 };
    let column = (inner_w - beside).min(COLUMN_MAX);
    PlayerLayout::Full(Full {
        wide,
        cover,
        column,
        large_title: column >= 360.0 && height >= 480.0,
        utilities,
        album_line,
        genres,
        description,
        // Without the utilities row the mute button sits beside the centred transport row.
        modes: column >= if utilities { 260.0 } else { 312.0 },
        volume_slider: column >= 300.0,
        queue_position: column >= 360.0,
    })
}

/// The bar below the full views.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum BarLayout {
    /// Now playing, transport with progress, and volume.
    Full {
        volume_slider: bool,
    },
    Compact,
}

pub(crate) fn bar_layout(width: f32, height: f32) -> BarLayout {
    if width < 620.0 || height < 420.0 {
        return BarLayout::Compact;
    }
    BarLayout::Full {
        volume_slider: width >= 820.0,
    }
}

/// What the compact bar has room for besides the play button and the title.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CompactBar {
    pub(crate) height: f32,
    pub(crate) progress: bool,
    pub(crate) mute: bool,
    pub(crate) skip: bool,
}

/// The cover thumbnail is always there, so only the buttons depend on the width.
pub(crate) fn compact_bar(width: f32, window_height: f32) -> CompactBar {
    let progress = window_height >= PROGRESS_MIN_HEIGHT;
    CompactBar {
        height: if progress {
            COMPACT_ROW_PROGRESS
        } else {
            COMPACT_ROW
        },
        progress,
        mute: width >= 230.0,
        skip: width >= 380.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(width: f32, height: f32) -> Full {
        match player_layout(width, height) {
            PlayerLayout::Full(full) => full,
            other => panic!("{width}x{height}: {other:?}"),
        }
    }

    #[test]
    fn large_windows_show_everything() {
        for (w, h) in [(1320.0, 840.0), (700.0, 1000.0)] {
            let f = full(w, h);
            assert!(f.description && f.modes && f.volume_slider && f.queue_position);
            assert_eq!(f.wide, w > h);
        }
    }

    #[test]
    fn details_go_first_and_the_cover_last() {
        let low = full(900.0, 300.0);
        assert!(low.wide && low.utilities && !low.genres);
        let narrow = full(280.0, 600.0);
        assert!(!narrow.wide && !narrow.modes && !narrow.volume_slider);
        // Too low to stack cover and column: the bar layout keeps the cover.
        assert!(matches!(
            player_layout(400.0, 260.0),
            PlayerLayout::Compact { .. }
        ));
    }

    #[test]
    fn low_windows_get_the_mini_player() {
        let PlayerLayout::Mini(tiny) = player_layout(240.0, MIN_WINDOW_HEIGHT) else {
            panic!("not mini");
        };
        assert!(tiny.flush && !tiny.stacked && !tiny.progress && !tiny.skip);
        let PlayerLayout::Mini(roomy) = player_layout(600.0, 160.0) else {
            panic!("not mini");
        };
        assert!(roomy.flush && roomy.stacked && roomy.progress && roomy.skip);
        assert_eq!(
            player_layout(230.0, 500.0),
            PlayerLayout::Compact { cover: 198.0 }
        );
    }

    #[test]
    fn the_mini_player_fits_the_window() {
        for width in (240..2000).step_by(23) {
            for height in (56..174).step_by(3) {
                let (w, h) = (width as f32, height as f32);
                let PlayerLayout::Mini(m) = player_layout(w, h) else {
                    panic!("{w}x{h}");
                };
                assert!(m.cover >= 40.0 && m.cover <= h, "{w}x{h}: {m:?}");
                assert!(w - m.cover >= MINI_BODY, "{w}x{h}: {m:?}");
            }
        }
    }

    #[test]
    fn whatever_is_shown_fits_the_window() {
        for width in (200..2000).step_by(37) {
            for height in (100..1400).step_by(29) {
                let (w, h) = (width as f32, height as f32);
                if let PlayerLayout::Full(f) = player_layout(w, h) {
                    assert!(f.column >= MIN_COLUMN, "{w}x{h}: {f:?}");
                    let cover = f.cover.unwrap_or(0.0);
                    let across = if f.wide { cover + f.column } else { f.column };
                    assert!(across <= w && cover <= h, "{w}x{h}: {f:?}");
                }
            }
        }
    }

    #[test]
    fn stacked_and_column_heights_fit() {
        for width in (240..2000).step_by(23) {
            for height in (200..1400).step_by(7) {
                let (w, h) = (width as f32, height as f32);
                let PlayerLayout::Full(f) = player_layout(w, h) else {
                    continue;
                };
                let part = |shown: bool, size: f32| if shown { size } else { 0.0 };
                let column = ESSENTIAL
                    + part(f.large_title, LARGE_TITLE)
                    + part(f.utilities, UTILITIES)
                    + part(f.album_line, ALBUM_LINE)
                    + part(f.genres, GENRES)
                    + part(f.description, DESCRIPTION);
                let cover = f.cover.unwrap_or(0.0);
                let total = match (f.wide, f.cover) {
                    (true, _) => column.max(cover),
                    (false, Some(_)) => cover + 20.0 + column,
                    (false, None) => column,
                };
                assert!(total <= h - 2.0 * PADDING, "{w}x{h}: {f:?}");
            }
        }
    }

    #[test]
    fn bar_drops_the_slider_and_then_turns_compact() {
        assert_eq!(
            bar_layout(1200.0, 800.0),
            BarLayout::Full {
                volume_slider: true
            }
        );
        assert_eq!(
            bar_layout(700.0, 800.0),
            BarLayout::Full {
                volume_slider: false
            }
        );
        assert_eq!(bar_layout(500.0, 800.0), BarLayout::Compact);
        assert_eq!(bar_layout(1200.0, 300.0), BarLayout::Compact);
    }

    #[test]
    fn the_lowest_windows_drop_the_progress_line() {
        let tiny = compact_bar(240.0, 100.0);
        assert!(!tiny.progress && tiny.mute && !tiny.skip);
        assert!(compact_bar(400.0, 500.0).progress && compact_bar(400.0, 500.0).skip);
    }
}
