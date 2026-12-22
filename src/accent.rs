//! The accent colour: chosen freely by the user, with every other shade derived from it.
//!
//! Views ask for a shade while rendering (`accent::fill()`), so a new colour shows as soon as
//! the windows are redrawn.

use std::sync::{PoisonError, RwLock};

use crate::ui_controls::CARD_BG;

pub(crate) const DEFAULT: u32 = 0x8b5cf6;

/// Least contrast of `fill` against a card, so a switch stays visible in any colour.
const MIN_FILL_CONTRAST: f32 = 1.8;
/// Least contrast of coloured text against a card.
const MIN_TEXT_CONTRAST: f32 = 7.0;
/// White is used on the accent colour from this contrast on, dark text below it.
const MIN_WHITE_CONTRAST: f32 = 3.0;
const DARK_TEXT: u32 = 0x14141a;
const WHITE: u32 = 0xffffff;

/// All shades as `0xRRGGBB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Palette {
    fill: u32,
    hover: u32,
    text: u32,
    border: u32,
    on_fill: u32,
}

/// The original shades, picked by hand.
const DEFAULT_PALETTE: Palette = Palette {
    fill: DEFAULT,
    hover: 0x7c3aed,
    text: 0xc4b5fd,
    border: 0x3b2f63,
    on_fill: WHITE,
};

static PALETTE: RwLock<Palette> = RwLock::new(DEFAULT_PALETTE);

impl Palette {
    fn from_base(base: u32) -> Self {
        if base == DEFAULT {
            return DEFAULT_PALETTE;
        }
        let fill = lighten_until(base, 0.0, MIN_FILL_CONTRAST);
        let on_fill = if contrast(WHITE, fill) >= MIN_WHITE_CONTRAST {
            WHITE
        } else {
            DARK_TEXT
        };
        Self {
            fill,
            // Away from the text on it, so that stays readable.
            hover: if on_fill == WHITE {
                mix(fill, 0x000000, 0.14)
            } else {
                mix(fill, WHITE, 0.3)
            },
            text: lighten_until(fill, 0.5, MIN_TEXT_CONTRAST),
            border: mix(CARD_BG, fill, 0.3),
            on_fill,
        }
    }
}

fn current() -> Palette {
    *PALETTE.read().unwrap_or_else(PoisonError::into_inner)
}

/// Changes the colour of the whole app. Windows need a redraw afterwards.
pub(crate) fn set(base: u32) {
    *PALETTE.write().unwrap_or_else(PoisonError::into_inner) = Palette::from_base(base);
}

/// Buttons, switches, progress bars and focus rings.
pub(crate) fn fill() -> u32 {
    current().fill
}

/// `fill` under the mouse.
pub(crate) fn hover() -> u32 {
    current().hover
}

/// Coloured text and icons on dark backgrounds.
pub(crate) fn text() -> u32 {
    current().text
}

/// Dark border around tinted areas.
pub(crate) fn border() -> u32 {
    current().border
}

/// Text and icons on top of `fill`.
pub(crate) fn on_fill() -> u32 {
    current().on_fill
}

/// `fill` with an alpha value, as `0xRRGGBBAA`.
pub(crate) fn tint(alpha: u8) -> u32 {
    (current().fill << 8) | u32::from(alpha)
}

fn channels(color: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| ((color >> shift) & 0xff) as f32 / 255.0)
}

fn from_channels(channels: [f32; 3]) -> u32 {
    channels.into_iter().fold(0, |color, channel| {
        (color << 8) | (channel.clamp(0.0, 1.0) * 255.0).round() as u32
    })
}

fn mix(from: u32, to: u32, amount: f32) -> u32 {
    let (from, to) = (channels(from), channels(to));
    from_channels(std::array::from_fn(|i| {
        from[i] + (to[i] - from[i]) * amount
    }))
}

/// WCAG contrast ratio.
fn contrast(a: u32, b: u32) -> f32 {
    let luminance = |color| {
        let [r, g, b] = channels(color).map(|c| {
            if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Mixes in white, starting with the share `start`, until `color` stands out from a card.
fn lighten_until(color: u32, start: f32, min_contrast: f32) -> u32 {
    let mut amount = start;
    loop {
        let mixed = mix(color, WHITE, amount);
        if amount >= 1.0 || contrast(mixed, CARD_BG) >= min_contrast {
            return mixed;
        }
        amount += 0.05;
    }
}

/// Reads `#RRGGBB` or `#RGB`; the `#` is optional.
pub(crate) fn parse_hex(input: &str) -> Option<u32> {
    let digits = input.trim();
    let digits = digits.strip_prefix('#').unwrap_or(digits);
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some(value),
        3 => Some([8, 4, 0].into_iter().fold(0, |color, shift| {
            (color << 8) | (((value >> shift) & 0xf) * 0x11)
        })),
        _ => None,
    }
}

pub(crate) fn to_hex(color: u32) -> String {
    format!("#{color:06X}")
}

/// Hue, saturation and value, each from 0 to 1: the axes of the colour picker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hsv {
    pub(crate) h: f32,
    pub(crate) s: f32,
    pub(crate) v: f32,
}

impl Hsv {
    pub(crate) fn from_rgb(color: u32) -> Self {
        let [r, g, b] = channels(color);
        let max = r.max(g).max(b);
        let range = max - r.min(g).min(b);
        let sector = if range == 0.0 {
            0.0
        } else if max == r {
            ((g - b) / range).rem_euclid(6.0)
        } else if max == g {
            (b - r) / range + 2.0
        } else {
            (r - g) / range + 4.0
        };
        Self {
            h: sector / 6.0,
            s: if max == 0.0 { 0.0 } else { range / max },
            v: max,
        }
    }

    pub(crate) fn to_rgb(self) -> u32 {
        from_channels([5.0, 3.0, 1.0].map(|offset| {
            let k = (offset + self.h * 6.0).rem_euclid(6.0);
            self.v * (1.0 - self.s * k.min(4.0 - k).clamp(0.0, 1.0))
        }))
    }

    /// Takes over `color`, but keeps the hue if it has none (grey), so the picker does not jump.
    pub(crate) fn follow(&mut self, color: u32) {
        let new = Self::from_rgb(color);
        *self = Self {
            h: if new.s == 0.0 { self.h } else { new.h },
            ..new
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: [u32; 12] = [
        0x000000, 0xffffff, 0x808080, 0xff0000, 0x00ff00, 0x0000ff, 0xffff00, 0x00ffff, 0xff00ff,
        0x1a0033, 0xf59e0b, 0x8b5cf5,
    ];

    #[test]
    fn the_default_keeps_the_original_shades() {
        assert_eq!(Palette::from_base(DEFAULT), DEFAULT_PALETTE);
    }

    #[test]
    fn derived_shades_come_close_to_the_original_ones() {
        let derived = Palette::from_base(0x8b5cf5);
        for (a, b) in [
            (derived.text, DEFAULT_PALETTE.text),
            (derived.border, DEFAULT_PALETTE.border),
        ] {
            let (a, b) = (channels(a), channels(b));
            assert!((0..3).all(|i| (a[i] - b[i]).abs() < 0.06), "{a:?} {b:?}");
        }
        assert_eq!(derived.on_fill, WHITE);
    }

    #[test]
    fn every_colour_stays_readable() {
        for base in SAMPLES {
            let palette = Palette::from_base(base);
            assert!(contrast(palette.fill, CARD_BG) >= 1.79, "{base:06x}");
            assert!(contrast(palette.text, CARD_BG) >= 6.99, "{base:06x}");
            for background in [palette.fill, palette.hover] {
                assert!(contrast(palette.on_fill, background) >= 3.0, "{base:06x}");
            }
        }
    }

    #[test]
    fn visible_colours_are_used_unchanged() {
        for base in [0xff0000, 0x0000ff, 0xffff00, 0xffffff] {
            assert_eq!(Palette::from_base(base).fill, base);
        }
    }

    #[test]
    fn hex_input() {
        assert_eq!(parse_hex("#8B5CF6"), Some(DEFAULT));
        assert_eq!(parse_hex(" 8b5cf6 "), Some(DEFAULT));
        assert_eq!(parse_hex("#f0a"), Some(0xff00aa));
        for wrong in [
            "", "#", "#12", "#12345", "#1234567", "+12345", "#ggg", "äöü",
        ] {
            assert_eq!(parse_hex(wrong), None, "{wrong}");
        }
        assert_eq!(to_hex(0x00ff0a), "#00FF0A");
    }

    #[test]
    fn hsv_round_trip() {
        for color in SAMPLES {
            assert_eq!(Hsv::from_rgb(color).to_rgb(), color, "{color:06x}");
        }
    }

    #[test]
    fn grey_keeps_the_hue() {
        let mut hsv = Hsv::from_rgb(0x0000ff);
        let hue = hsv.h;
        hsv.follow(0x808080);
        assert_eq!((hsv.h, hsv.s), (hue, 0.0));
    }
}
