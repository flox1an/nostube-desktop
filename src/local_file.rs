//! What belongs to a video file the user opens from disk: the subtitle files next to it
//! and the facts shown about it.

use std::path::Path;

const SUBTITLE_EXTENSIONS: [&str; 4] = ["srt", "vtt", "ass", "ssa"];

/// The language tag of `name` if it is a subtitle file of the video called `stem`:
/// `film.srt` has none, `film.de.srt` has `de`.
fn subtitle_tag(stem: &str, name: &str) -> Option<String> {
    let (base, ext) = name.rsplit_once('.')?;
    if !SUBTITLE_EXTENSIONS
        .iter()
        .any(|known| ext.eq_ignore_ascii_case(known))
    {
        return None;
    }
    if base == stem {
        return Some(String::new());
    }
    let tag = base.strip_prefix(stem)?.strip_prefix('.')?;
    (!tag.is_empty() && !tag.contains('.')).then(|| tag.to_owned())
}

/// Subtitle files next to the video as (path, language tag), the one without a tag first.
pub(crate) fn sidecar_subtitles(video: &Path) -> Vec<(String, String)> {
    let (Some(dir), Some(stem)) = (video.parent(), video.file_stem().and_then(|s| s.to_str()))
    else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, String)> = entries
        .flatten()
        .filter_map(|entry| {
            let tag = subtitle_tag(stem, entry.file_name().to_str()?)?;
            let path = entry.path();
            path.is_file()
                .then(|| (path.to_string_lossy().into_owned(), tag))
        })
        .collect();
    found.sort_by(|a, b| (&a.1, &a.0).cmp(&(&b.1, &b.0)));
    found
}

pub(crate) fn readable_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 999.95 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_files_carry_the_name_of_the_video() {
        assert_eq!(subtitle_tag("film", "film.srt"), Some(String::new()));
        assert_eq!(subtitle_tag("film", "film.de.VTT"), Some("de".into()));
        assert_eq!(subtitle_tag("a.b", "a.b.en.ass"), Some("en".into()));
        assert_eq!(subtitle_tag("film", "film.mp4"), None);
        assert_eq!(subtitle_tag("film", "film2.srt"), None);
        assert_eq!(subtitle_tag("film", "film.part.de.srt"), None);
    }

    #[test]
    fn finds_the_files_next_to_the_video() {
        let dir = std::env::temp_dir().join(format!("nostube-subs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["film.mp4", "film.en.srt", "film.srt", "other.srt"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let tags: Vec<String> = sidecar_subtitles(&dir.join("film.mp4"))
            .into_iter()
            .map(|(_, tag)| tag)
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(tags, ["", "en"]);
    }

    #[test]
    fn sizes_use_decimal_units() {
        assert_eq!(readable_size(12), "12 B");
        assert_eq!(readable_size(1_500), "1.5 KB");
        assert_eq!(readable_size(999_999), "1.0 MB");
        assert_eq!(readable_size(2_340_000_000), "2.3 GB");
    }
}
