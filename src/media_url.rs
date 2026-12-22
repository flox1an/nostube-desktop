//! Checks for media URLs that come from other people: events, profiles, search results.
//!
//! Private networks stay reachable on purpose (home servers, FIPS). Only this computer is
//! off limits, unless the user has entered a server there.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{OnceLock, RwLock};

use url::{Host, Origin, Url};

const MAX_REDIRECTS: usize = 10;

fn own_origins() -> &'static RwLock<Vec<Origin>> {
    static SLOT: OnceLock<RwLock<Vec<Origin>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

/// Servers from the settings. They may run on this computer.
pub(crate) fn set_own_servers<S: AsRef<str>>(servers: &[S]) {
    *own_origins().write().unwrap_or_else(|e| e.into_inner()) = origins(servers);
}

fn origins<S: AsRef<str>>(servers: &[S]) -> Vec<Origin> {
    servers
        .iter()
        .filter_map(|server| Url::parse(server.as_ref().trim()).ok())
        .map(|url| url.origin())
        .collect()
}

/// An HTTP(S) URL the way every library reads it. `Url` ignores tabs and line breaks and
/// repairs slashes, while mpv would take such text for the name of a local file.
/// A URL without such oddities stays as it is, because the cache is keyed by its text.
pub(crate) fn clean_http_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
        return None;
    }
    let plain = raw
        .strip_prefix(url.scheme())
        .and_then(|rest| rest.strip_prefix("://"))
        .is_some_and(|rest| !rest.starts_with('/'))
        && !raw.contains(|c: char| c.is_control() || c == '\\');
    Some(if plain {
        raw.to_string()
    } else {
        url.to_string()
    })
}

/// [`clean_http_url`] for a URL chosen by somebody else.
pub(crate) fn foreign_http_url(raw: &str) -> Option<String> {
    let clean = clean_http_url(raw)?;
    is_allowed(&Url::parse(&clean).ok()?).then_some(clean)
}

/// Whether a URL chosen by somebody else may be requested.
pub(crate) fn is_allowed(url: &Url) -> bool {
    let own = own_origins().read().unwrap_or_else(|e| e.into_inner());
    allowed_with(url, &own)
}

fn allowed_with(url: &Url, own: &[Origin]) -> bool {
    !is_this_computer(url) || own.contains(&url.origin())
}

/// Whether the host is written as this computer. Names that merely resolve to it are not
/// recognized.
pub(crate) fn is_this_computer(url: &Url) -> bool {
    let v4 = |ip: Ipv4Addr| ip.is_loopback() || ip.is_unspecified();
    match url.host() {
        None => true,
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => v4(ip),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.is_unspecified() || ip.to_ipv4_mapped().is_some_and(v4)
        }
    }
}

/// Whether the host is in the FIPS mesh (`<npub>.fips` or `fd00::/8`). The mesh encrypts
/// and the address proves who answers, so plain `http` and `ws` are fine there.
pub(crate) fn is_fips(url: &Url) -> bool {
    let is_mesh_address = |ip: Ipv6Addr| ip.octets()[0] == 0xfd;
    match url.host() {
        Some(Host::Domain(name)) => name
            .trim_end_matches('.')
            .to_ascii_lowercase()
            .ends_with(".fips"),
        Some(Host::Ipv6(ip)) => is_mesh_address(ip),
        _ => false,
    }
}

/// Keeps a foreign server from sending the app on to this computer.
pub(crate) fn redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| match redirect_error(&attempt) {
        Some(error) => attempt.error(error),
        None => attempt.follow(),
    })
}

/// Why a redirect must not be followed, for clients with a policy of their own.
pub(crate) fn redirect_error(attempt: &reqwest::redirect::Attempt<'_>) -> Option<&'static str> {
    if attempt.previous().len() >= MAX_REDIRECTS {
        return Some("too many redirects");
    }
    let from_here = attempt.previous().last().is_some_and(is_this_computer);
    (!from_here && !is_allowed(attempt.url())).then_some("redirect to this computer blocked")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(raw: &str) -> Url {
        Url::parse(raw).unwrap()
    }

    #[test]
    fn ordinary_urls_keep_their_text() {
        for raw in [
            "https://cdn.example/a%20b.mp4?x=1#t",
            "http://192.168.1.2:8080/ü b.mp4",
            "https://cdn.example",
            "http://[fd12::1]/v.mp4",
        ] {
            assert_eq!(clean_http_url(raw).as_deref(), Some(raw));
        }
        assert_eq!(
            clean_http_url("  https://cdn.example/a.mp4 ").as_deref(),
            Some("https://cdn.example/a.mp4")
        );
    }

    #[test]
    fn odd_urls_are_rewritten_the_way_they_were_checked() {
        for raw in [
            "ht\ttps://cdn.example/a.mp4",
            "https:\n//cdn.example/a.mp4",
            "HTTPS://cdn.example/a.mp4",
            "https:/cdn.example/a.mp4",
            "https:cdn.example/a.mp4",
            "https:\\\\cdn.example\\a.mp4",
            "https:///cdn.example/a.mp4",
        ] {
            assert_eq!(
                clean_http_url(raw).as_deref(),
                Some("https://cdn.example/a.mp4"),
                "{raw:?}"
            );
        }
        for raw in [
            "",
            "file:///etc/passwd",
            "/etc/passwd",
            "lavf://x",
            "ftp://a/b",
        ] {
            assert_eq!(clean_http_url(raw), None, "{raw}");
        }
    }

    #[test]
    fn only_this_computer_is_off_limits() {
        for raw in [
            "http://localhost/a.mp4",
            "http://LOCALHOST.:80/a.mp4",
            "http://a.localhost/a.mp4",
            "http://127.0.0.1/a.mp4",
            "http://127.9.9.9/a.mp4",
            "http://2130706433/a.mp4",
            "http://0x7f.1/a.mp4",
            "http://0.0.0.0/a.mp4",
            "http://[::1]/a.mp4",
            "http://[::]/a.mp4",
            "http://[::ffff:127.0.0.1]/a.mp4",
            "http://127.0.0.1\\@cdn.example/a.mp4",
            "http://user@localhost/a.mp4",
        ] {
            assert_eq!(foreign_http_url(raw), None, "{raw}");
        }
        for raw in [
            "http://192.168.1.2/a.mp4",
            "http://10.0.0.2/a.mp4",
            "http://nas.local/a.mp4",
            "http://[fd12:3456::1]/a.mp4",
            "http://npub1xyz.fips/a.mp4",
            "https://localhost.example/a.mp4",
        ] {
            assert_eq!(foreign_http_url(raw).as_deref(), Some(raw));
        }
    }

    #[test]
    fn a_server_the_user_entered_may_run_here() {
        let own = origins(&["http://localhost:24242/"]);
        assert!(allowed_with(&url("http://localhost:24242/a.mp4"), &own));
        assert!(!allowed_with(&url("http://localhost:631/a.mp4"), &own));
        assert!(!allowed_with(&url("http://127.0.0.1:24242/a.mp4"), &own));
    }

    #[test]
    fn recognizes_fips_hosts() {
        assert!(is_fips(&url("http://npub1xyz.fips/")));
        assert!(is_fips(&url("http://NPUB1xyz.FIPS.:8080/")));
        assert!(is_fips(&url("ws://[fd00::1]:7777")));
        assert!(!is_fips(&url("http://fips/")));
        assert!(!is_fips(&url("http://npub1xyz.fips.example/")));
        assert!(!is_fips(&url("http://[fc00::1]/")));
        assert!(!is_fips(&url("http://[2001:db8::1]/")));
        assert!(!is_fips(&url("http://192.168.1.2/")));
    }

    #[tokio::test]
    async fn redirects_stay_away_from_this_computer() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // Both ends are local, so the first hop only counts as foreign through its name.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0; 1024];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let answer = if buf[..n].starts_with(b"GET /go") {
                    format!(
                        "302 Found\r\nLocation: http://127.0.0.1:{}/end",
                        addr.port()
                    )
                } else {
                    "200 OK".to_string()
                };
                let answer =
                    format!("HTTP/1.1 {answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(answer.as_bytes()).await;
            }
        });
        let client = reqwest::Client::builder()
            .redirect(redirect_policy())
            .resolve("cdn.example", addr)
            .no_proxy()
            .build()
            .unwrap();
        let get = |host: &str| {
            client
                .get(format!("http://{host}:{}/go", addr.port()))
                .send()
        };
        assert!(get("cdn.example").await.unwrap_err().is_redirect());
        assert!(get("127.0.0.1").await.unwrap().status().is_success());
    }
}
