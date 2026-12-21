use gpui::AnyElement;

use crate::components::primitives::{BadgeTone, badge};
use crate::icons::Icon;

/// Formats a satoshi amount with space thousands separators (e.g. `21 000`).
pub(crate) fn format_sats_amount(sats: u64) -> String {
    let digits = sats.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

/// Renders a read-only NIP-57 zap amount badge with lightning bolt icon.
pub(crate) fn zap_badge(sats: u64) -> AnyElement {
    badge(
        BadgeTone::Amber,
        format!("{} sats", format_sats_amount(sats)),
        Some(Icon::Zap),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_sats_amount_inserts_thousand_separators() {
        assert_eq!(format_sats_amount(0), "0");
        assert_eq!(format_sats_amount(21), "21");
        assert_eq!(format_sats_amount(999), "999");
        assert_eq!(format_sats_amount(1_000), "1 000");
        assert_eq!(format_sats_amount(21_000), "21 000");
        assert_eq!(format_sats_amount(1_234_567), "1 234 567");
    }
}
