//! Shared recognition of hash-addressed blobs and construction of mirror URLs.
use url::Url;

/// Servers that look like Blossom servers (64-hex filenames) but resize/re-encode
/// content, so the SHA-256 in the URL does not match the returned bytes.
pub const NON_BLOSSOM_SERVERS: &[&str] = &[
    "video.nostr.build",
    "image.nostr.build",
    "pfp.nostr.build",
    "cdn.nostrcheck.me",
    "imgproxy.nostu.be",
];

pub fn is_non_blossom_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    NON_BLOSSOM_SERVERS
        .iter()
        .any(|server| lower.contains(server))
}

pub(crate) fn normalize_extension(ext: &str) -> Option<String> {
    let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if clean.is_empty() || clean.len() > 10 || !clean.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    if clean == "jpeg" {
        return Some("jpg".to_string());
    }
    Some(clean)
}

pub(crate) fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn normalize_blossom_servers(blossom_servers: &[String]) -> Vec<String> {
    blossom_servers
        .iter()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| {
            !s.is_empty()
                && Url::parse(s).is_ok_and(|url| {
                    matches!(url.scheme(), "http" | "https")
                        && url
                            .host_str()
                            .is_some_and(|host| !is_non_blossom_host(host))
                })
        })
        .collect()
}

#[derive(Clone, Copy)]
pub(crate) enum Purpose {
    Disk,
    Preview,
    // Video events can point to a hash in a subdirectory on an ordinary CDN.
    VideoHint,
}

pub(crate) struct Blob {
    pub hash: String,
    pub ext: Option<String>,
    pub host: String,
}

pub(crate) fn parse(raw: &str, purpose: Purpose) -> Option<Blob> {
    let url = Url::parse(raw.trim()).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if !matches!(url.scheme(), "http" | "https") || is_non_blossom_host(&host) {
        return None;
    }
    let segment = match purpose {
        Purpose::VideoHint => url.path_segments()?.next_back()?,
        Purpose::Disk => url.path().trim_matches('/'),
        Purpose::Preview => url.path().trim_start_matches('/'),
    };
    let (hash, ext) = segment
        .rsplit_once('.')
        .map_or((segment, None), |(h, e)| (h, Some(e)));
    if !is_sha256_hex(hash) {
        return None;
    }
    let ext = match purpose {
        Purpose::Disk => ext.and_then(normalize_extension),
        Purpose::Preview if ext.is_some_and(|e| normalize_extension(e).is_none()) => return None,
        _ => ext
            .filter(|e| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric()))
            .map(str::to_ascii_lowercase),
    };
    Some(Blob {
        hash: hash.to_ascii_lowercase(),
        ext,
        host,
    })
}

pub(crate) fn filename(hash: &str, ext: Option<&str>) -> String {
    match ext {
        Some(ext) => format!("{hash}.{ext}"),
        None => hash.to_owned(),
    }
}

pub(crate) fn mirrors(
    servers: &[String],
    hash: &str,
    ext: Option<&str>,
) -> impl Iterator<Item = String> {
    let file = filename(hash, ext);
    servers.iter().map(move |server| format!("{server}/{file}"))
}
