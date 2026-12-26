//! What mpv may do with a source, depending on where it comes from.
//!
//! Videos in events are chosen by strangers, and FFmpeg has hundreds of rarely used parsers
//! written in C. A strict source gets the common ones only. More important: it must not
//! name other files, as playlists do. Files the user opens are not restricted.

use std::path::Path;

use super::ffi::{MpvHandle, error_string, run_command};
use crate::media_url::clean_http_url;

const RECONNECT: &str = "reconnect=1,reconnect_streamed=1,reconnect_delay_max=5";

/// What an HLS or DASH manifest may point to; above all not `file`.
const PROTOCOLS: &str = "http,https,httpproxy,libcurl,tcp,tls,crypto,data";

/// FFmpeg demuxers. Unknown names are ignored, so this may list more than a build has.
/// Left out: game formats, single images, raw data, and formats that name other sources
/// (concat, sdp, rtsp). mpv's own playlists and EDL are ruled out by `demuxer=lavf`.
const FORMATS: &[&str] = &[
    // Video
    "mov",
    "mp4",
    "matroska",
    "webm",
    "hls",
    "dash",
    "mpegts",
    "mpeg",
    "mpegvideo",
    "avi",
    "asf",
    "flv",
    "live_flv",
    "ogg",
    "rm",
    "mxf",
    "dv",
    "nut",
    "wtv",
    "ivf",
    "h264",
    "hevc",
    "av1",
    "obu",
    // Audio
    "mp3",
    "aac",
    "flac",
    "wav",
    "w64",
    "aiff",
    "caf",
    "au",
    "ac3",
    "eac3",
    "dts",
    "dtshd",
    "truehd",
    "amr",
    "ape",
    "wv",
    "tta",
    "mpc",
    "mpc8",
    "dsf",
    "loas",
    // Subtitles
    "webvtt",
    "srt",
    "ass",
    "ttml",
    "sami",
    "subviewer",
    "microdvd",
    "lrc",
];

const VIDEO_DECODERS: &[&str] = &[
    "h264",
    "hevc",
    "vvc",
    "av1",
    "libdav1d",
    "libaom-av1",
    "vp8",
    "vp9",
    "libvpx",
    "libvpx-vp9",
    "vp6",
    "vp6a",
    "vp6f",
    "vp7",
    "theora",
    "vp3",
    "mpeg1video",
    "mpeg2video",
    "mpegvideo",
    "mpeg4",
    "h261",
    "h263",
    "h263i",
    "h263p",
    "flv",
    "msmpeg4",
    "msmpeg4v1",
    "msmpeg4v2",
    "wmv1",
    "wmv2",
    "wmv3",
    "vc1",
    "rv10",
    "rv20",
    "rv30",
    "rv40",
    "prores",
    "dnxhd",
    "dvvideo",
    "cfhd",
    "ffv1",
    "huffyuv",
    "ffvhuff",
    "utvideo",
    "svq1",
    "svq3",
    "cinepak",
    "indeo3",
    "indeo4",
    "indeo5",
    "msvideo1",
    "qtrle",
    "rpza",
    // Also cover pictures of audio files.
    "mjpeg",
    "png",
];

/// Decoders of their own for graphics chips, `<codec>_<suffix>`.
const HARDWARE_CODECS: &[&str] = &["h264", "hevc", "av1", "vp8", "vp9", "mpeg2", "mpeg4", "vc1"];
const HARDWARE_SUFFIXES: &[&str] = &["cuvid", "qsv", "v4l2m2m", "rkmpp", "amf"];

const AUDIO_DECODERS: &[&str] = &[
    "aac",
    "aac_fixed",
    "aac_latm",
    "aac_at",
    "libfdk_aac",
    "mp1",
    "mp1float",
    "mp1_at",
    "mp2",
    "mp2float",
    "mp2_at",
    "mp3",
    "mp3float",
    "mp3_at",
    "mp3adu",
    "mp3adufloat",
    "mp3on4",
    "mp3on4float",
    "opus",
    "libopus",
    "vorbis",
    "libvorbis",
    "flac",
    "alac",
    "alac_at",
    "ac3",
    "ac3_fixed",
    "ac3_at",
    "eac3",
    "eac3_at",
    "dca",
    "truehd",
    "mlp",
    "wmav1",
    "wmav2",
    "wmapro",
    "wmalossless",
    "wmavoice",
    "cook",
    "sipr",
    "real_144",
    "real_288",
    "ralf",
    "amrnb",
    "amrwb",
    "amr_nb_at",
    "libopencore_amrnb",
    "libopencore_amrwb",
    "ape",
    "wavpack",
    "tta",
    "mpc7",
    "mpc8",
    "speex",
    "libspeex",
    "nellymoser",
    "gsm",
    "gsm_ms",
    "gsm_ms_at",
    "qdm2",
    "qdm2_at",
    "qdmc",
    "qdmc_at",
    "mace3",
    "mace6",
    "dvaudio",
    "s302m",
    "g722",
    "g726",
    "adpcm_ms",
    "adpcm_ima_wav",
    "adpcm_ima_qt",
    "adpcm_ima_qt_at",
    "adpcm_swf",
    "adpcm_yamaha",
    "pcm_alaw",
    "pcm_alaw_at",
    "pcm_mulaw",
    "pcm_mulaw_at",
    "pcm_bluray",
    "pcm_dvd",
    "pcm_u8",
    "pcm_s8",
    "pcm_s16le",
    "pcm_s16be",
    "pcm_s24le",
    "pcm_s24be",
    "pcm_s32le",
    "pcm_s32be",
    "pcm_f32le",
    "pcm_f32be",
    "pcm_f64le",
    "pcm_f64be",
    "dsd_lsbf",
    "dsd_msbf",
    "dsd_lsbf_planar",
    "dsd_msbf_planar",
];

const SUBTITLE_DECODERS: &[&str] = &[
    "webvtt",
    "subrip",
    "srt",
    "ass",
    "ssa",
    "mov_text",
    "text",
    "ttml",
    "libaribb24",
    "libaribcaption",
    "cc_dec",
    "dvbsub",
    "dvdsub",
    "pgssub",
    "xsub",
    "sami",
    "subviewer",
    "microdvd",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trust {
    /// From the network, now or earlier.
    Strict,
    /// A file the user has opened.
    Own,
}

/// A checked source. Everything that is loaded passes through here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Source {
    pub(super) url: String,
    trust: Trust,
}

impl Source {
    /// `None` for anything but HTTP(S) and absolute paths: mpv knows many other protocols
    /// and would take the rest for a relative path.
    pub(super) fn new(raw: &str) -> Option<Self> {
        let saved = crate::saved_videos::folder();
        Self::with_foreign(
            raw,
            &[crate::media_cache::MediaCache::global().root(), &saved],
        )
    }

    fn with_foreign(raw: &str, foreign: &[&Path]) -> Option<Self> {
        let raw = raw.trim();
        if let Some(url) = clean_http_url(raw) {
            let trust = Trust::Strict;
            return Some(Self { url, trust });
        }
        let path = Path::new(raw);
        // Cached and saved files are foreign, although mpv takes any local file for harmless.
        let trust = if foreign.iter().any(|dir| path.starts_with(dir)) {
            Trust::Strict
        } else if path.is_absolute() {
            Trust::Own
        } else {
            return None;
        };
        let url = raw.to_string();
        Some(Self { url, trust })
    }

    /// A file of the user's own, not a download.
    pub(super) fn is_own_file(&self) -> bool {
        self.trust == Trust::Own
    }

    /// Sets the limits for the next `loadfile`. The source must not be loaded if this fails.
    pub(super) fn apply(&self, mpv: *mut MpvHandle) -> bool {
        options(self.trust).iter().all(|(name, value)| {
            let rc = run_command(mpv, &["set", name, value]);
            if rc < 0 {
                eprintln!(
                    "[mpv] cannot limit the source, {name}: {}",
                    error_string(rc)
                );
            }
            rc >= 0
        })
    }
}

fn options(trust: Trust) -> [(&'static str, String); 5] {
    let (demuxer, lavf, video, audio) = match trust {
        Trust::Own => ("", RECONNECT.to_string(), String::new(), String::new()),
        Trust::Strict => {
            let hardware = HARDWARE_CODECS
                .iter()
                .flat_map(|codec| {
                    HARDWARE_SUFFIXES
                        .iter()
                        .map(move |suffix| format!("{codec}_{suffix}"))
                })
                .collect::<Vec<_>>()
                .join(",");
            let video = format!("{},{hardware}", VIDEO_DECODERS.join(","));
            let audio = AUDIO_DECODERS.join(",");
            // FFmpeg also decodes while it looks for the streams, before mpv picks a decoder.
            let all = format!("{video},{audio},{}", SUBTITLE_DECODERS.join(","));
            let lavf = [
                RECONNECT.to_string(),
                list_option("format_whitelist", &FORMATS.join(",")),
                list_option("protocol_whitelist", PROTOCOLS),
                list_option("codec_whitelist", &all),
            ]
            .join(",");
            (
                "lavf",
                lavf,
                list_option("codec_whitelist", &video),
                list_option("codec_whitelist", &audio),
            )
        }
    };
    [
        ("demuxer", demuxer.to_string()),
        ("sub-demuxer", demuxer.to_string()),
        ("demuxer-lavf-o", lavf),
        ("vd-lavc-o", video),
        ("ad-lavc-o", audio),
    ]
}

/// `key=value` with mpv's quoting by length, as the value contains commas.
fn list_option(key: &str, value: &str) -> String {
    format!("{key}=%{}%{value}", value.len())
}

#[cfg(test)]
#[path = "mpv_source_tests.rs"]
mod tests;
