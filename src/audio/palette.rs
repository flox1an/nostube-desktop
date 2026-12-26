//! Extracts a Spotify-style two-color backdrop gradient and highlight accent from decoded
//! cover-art BGRA pixels. Pure and GPUI-free for fast unit testing.

/// Extracted theme colors for an audio track's cover art.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoverPalette {
    /// Rich upper gradient color (darkened to keep white text legible).
    pub top: u32,
    /// Deeper complementary lower gradient color.
    pub bottom: u32,
    /// Bright vibrant highlight for progress bars and active indicators.
    pub accent: u32,
}

impl Default for CoverPalette {
    fn default() -> Self {
        Self {
            top: 0x262338,
            bottom: 0x0e0e14,
            accent: 0x1db954,
        }
    }
}

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = f32::from(r) / 255.0;
    let gf = f32::from(g) / 255.0;
    let bf = f32::from(b) / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let h = if delta < 1e-5 {
        0.0
    } else if (max - rf).abs() < 1e-5 {
        60.0 * (((gf - bf) / delta) % 6.0)
    } else if (max - gf).abs() < 1e-5 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let h = if h < 0.0 { h + 360.0 } else { h };
    let s = if max < 1e-5 { 0.0 } else { delta / max };
    (h, s, max)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let r = ((r + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((g + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((b + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | b
}

/// Extracts two harmonious gradient stops and a vivid accent from GPUI's BGRA pixel buffer.
pub fn extract_palette_from_bgra(bgra: &[u8]) -> CoverPalette {
    let pixel_count = bgra.len() / 4;
    if pixel_count == 0 {
        return CoverPalette::default();
    }

    // Sample at most ~1,500 pixels so extraction stays sub-millisecond.
    let stride = (pixel_count / 1500).max(1);
    const BUCKETS: usize = 12;
    let mut weight = [0.0f32; BUCKETS];
    let mut sum_h = [0.0f32; BUCKETS];
    let mut sum_s = [0.0f32; BUCKETS];

    let mut idx = 0;
    while idx < pixel_count {
        let off = idx * 4;
        let b = bgra[off];
        let g = bgra[off + 1];
        let r = bgra[off + 2];
        let a = bgra[off + 3];
        if a > 128 {
            let (h, s, v) = rgb_to_hsv(r, g, b);
            // Favor saturated mid-bright colors; ignore pure black/white/gray.
            if s >= 0.18 && (0.14..=0.95).contains(&v) {
                let bucket = ((h / 30.0) as usize) % BUCKETS;
                let w = s * s * (1.0 - (v - 0.58).abs()).max(0.2);
                weight[bucket] += w;
                sum_h[bucket] += h * w;
                sum_s[bucket] += s * w;
            }
        }
        idx += stride;
    }

    let Some((primary_idx, &primary_w)) = weight
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .filter(|(_, w)| **w > 0.05)
    else {
        return CoverPalette::default();
    };

    let primary_h = sum_h[primary_idx] / primary_w;
    let primary_s = (sum_s[primary_idx] / primary_w).clamp(0.32, 0.85);

    // Pick a second distinct hue bucket at least 2 sectors (60°) away if prominent enough;
    // otherwise shift the primary hue slightly for a smooth dual-tone backdrop.
    let secondary = weight
        .iter()
        .enumerate()
        .filter(|(i, w)| {
            let dist = i.abs_diff(primary_idx);
            let circular = dist.min(BUCKETS - dist);
            circular >= 2 && **w >= primary_w * 0.18
        })
        .max_by(|a, b| a.1.total_cmp(b.1));

    let (second_h, second_s) = match secondary {
        Some((sec_idx, &sec_w)) => (
            sum_h[sec_idx] / sec_w,
            (sum_s[sec_idx] / sec_w).clamp(0.28, 0.78),
        ),
        None => (
            (primary_h + 38.0) % 360.0,
            (primary_s * 0.8).clamp(0.25, 0.7),
        ),
    };

    CoverPalette {
        top: hsv_to_rgb(primary_h, (primary_s * 0.78).clamp(0.28, 0.72), 0.36),
        bottom: hsv_to_rgb(second_h, (second_s * 0.72).clamp(0.22, 0.65), 0.14),
        accent: hsv_to_rgb(primary_h, primary_s.clamp(0.48, 0.90), 0.86),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_gray_images_fall_back_to_default_palette() {
        assert_eq!(extract_palette_from_bgra(&[]), CoverPalette::default());
        let gray: Vec<u8> = [120u8, 120, 120, 255].repeat(64);
        assert_eq!(extract_palette_from_bgra(&gray), CoverPalette::default());
    }

    #[test]
    fn extracts_distinct_dominant_and_secondary_hues() {
        // 70% warm crimson (BGRA: B=40, G=45, R=210), 30% teal (BGRA: B=180, G=160, R=30).
        let mut pixels = Vec::with_capacity(100 * 4);
        for _ in 0..70 {
            pixels.extend_from_slice(&[40, 45, 210, 255]);
        }
        for _ in 0..30 {
            pixels.extend_from_slice(&[180, 160, 30, 255]);
        }
        let p = extract_palette_from_bgra(&pixels);
        assert_ne!(p, CoverPalette::default());
        // Top is crimson-tinted (R > B), bottom is teal-tinted (B > R).
        let top_r = (p.top >> 16) & 0xff;
        let top_b = p.top & 0xff;
        assert!(top_r > top_b, "expected warm top, got {:#08x}", p.top);
        let bot_r = (p.bottom >> 16) & 0xff;
        let bot_b = p.bottom & 0xff;
        assert!(bot_b > bot_r, "expected cool bottom, got {:#08x}", p.bottom);
    }
}
