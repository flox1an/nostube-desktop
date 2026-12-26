//! What the player bar leaves out as it gets narrower. Everything hidden stays reachable
//! by keyboard or in the side panel.

/// The optional parts of the bar, in the order they are given up.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) struct BarFit {
    pub(super) skip_ten: bool,
    /// Like, comment and zap.
    pub(super) actions: bool,
    /// Resolution and playlist position.
    pub(super) badges: bool,
    pub(super) previous_next: bool,
    /// Speed and subtitles.
    pub(super) speed_subtitles: bool,
    pub(super) volume_percent: bool,
}

/// `actions` and `playlist` say what the bar has to hold besides its usual buttons.
pub(super) fn bar_fit(width: f32, actions: bool, playlist: bool) -> BarFit {
    let extra = if playlist { 100.0 } else { 0.0 };
    // Without like and zap there is room for the skip buttons for much longer.
    let skip_from = if actions { 940.0 } else { 660.0 };
    BarFit {
        skip_ten: width >= skip_from + extra,
        actions: width >= 840.0 + extra,
        badges: width >= 600.0 + extra,
        previous_next: width >= 500.0,
        speed_subtitles: width >= 430.0,
        volume_percent: width >= 380.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(fit: BarFit) -> [bool; 6] {
        [
            fit.skip_ten,
            fit.actions,
            fit.badges,
            fit.previous_next,
            fit.speed_subtitles,
            fit.volume_percent,
        ]
    }

    #[test]
    fn parts_disappear_in_order() {
        for (actions, playlist) in [(true, false), (true, true), (false, false), (false, true)] {
            let mut last = shown(bar_fit(1600.0, actions, playlist));
            assert_eq!(last, [true; 6]);
            for width in (200..1600).rev().step_by(5) {
                let now = shown(bar_fit(width as f32, actions, playlist));
                // Nothing comes back, and a later part never goes before an earlier one.
                assert!(now.iter().zip(last).all(|(now, before)| !now || before));
                let order = if actions {
                    &now[..]
                } else {
                    // There are no actions whose place in the order would matter.
                    &now[2..]
                };
                assert!(order.windows(2).all(|pair| !pair[0] || pair[1]), "{width}");
                last = now;
            }
            assert_eq!(last, [false; 6]);
        }
    }
}
