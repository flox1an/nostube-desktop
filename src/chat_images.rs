//! Pictures linked in chat messages and comments: which links are pictures and whose are
//! shown without asking.

use crate::moderation::relatr::TrustLevel;
use crate::settings::ChatImages;

/// More pictures of one message stay links.
const MAX_PER_MESSAGE: usize = 3;
const EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "png", "gif", "webp", "apng"];

/// The picture links of a text, as written and in order.
pub(crate) fn image_links(text: &str) -> Vec<&str> {
    let mut links: Vec<&str> = Vec::new();
    for word in text.split_whitespace() {
        let link = word.trim_end_matches(['.', ',', '!', '?', ';', ':', ')', ']', '"', '\'']);
        if is_image_url(link) && !links.contains(&link) {
            links.push(link);
            if links.len() == MAX_PER_MESSAGE {
                break;
            }
        }
    }
    links
}

fn is_image_url(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.path().rsplit_once('.').is_some_and(|(_, ext)| {
            EXTENSIONS
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// The text without the links that are shown as pictures.
pub(crate) fn without_links(text: &str, links: &[&str]) -> String {
    let mut out = text.to_owned();
    // Longest first: one link can be the start of another.
    let mut links = links.to_vec();
    links.sort_by_key(|link| std::cmp::Reverse(link.len()));
    for link in links {
        out = out.replace(link, "");
    }
    out.trim().to_owned()
}

/// Who wrote the text, as far as showing their pictures is concerned.
pub(crate) struct Author<'a> {
    pub pubkey: &'a str,
    pub me: Option<&'a str>,
    /// The streamer, or the author of the video.
    pub host: Option<&'a str>,
    pub followed: &'a [String],
    pub score: Option<f64>,
}

/// Whether pictures are loaded without a click. An unknown score is not trust.
pub(crate) fn shows_at_once(setting: ChatImages, author: &Author) -> bool {
    match setting {
        ChatImages::All => true,
        ChatImages::Off => false,
        ChatImages::Trusted => {
            author.me == Some(author.pubkey)
                || author.host == Some(author.pubkey)
                || author.followed.iter().any(|key| key == author.pubkey)
                || author
                    .score
                    .is_some_and(|score| TrustLevel::of(score) != TrustLevel::Low)
        }
    }
}

/// The host of a link, to say where a picture would come from.
pub(crate) fn host_of(link: &str) -> String {
    url::Url::parse(link)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_picture_links_only() {
        let text = "lol https://a.example/x.GIF, (https://b.example/y.png?w=2) \
                    https://c.example/page https://d.example/v.mp4 ftp://e.example/z.jpg";
        assert_eq!(image_links(text), ["https://a.example/x.GIF"]);
        assert_eq!(
            image_links("https://b.example/y.png?w=2 and https://b.example/y.png?w=2"),
            ["https://b.example/y.png?w=2"]
        );
        let many = "https://h.example/1.jpg https://h.example/2.jpg \
                    https://h.example/3.jpg https://h.example/4.jpg";
        assert_eq!(image_links(many).len(), MAX_PER_MESSAGE);
    }

    #[test]
    fn shown_links_leave_the_text() {
        let text = "look https://a.example/x.gif!";
        assert_eq!(without_links(text, &image_links(text)), "look !");
        assert_eq!(
            without_links("https://a.example/x.gif", &["https://a.example/x.gif"]),
            ""
        );
    }

    #[test]
    fn only_trusted_authors_show_pictures_at_once() {
        let followed = vec!["friend".to_owned()];
        let author = |pubkey, score| Author {
            pubkey,
            me: Some("me"),
            host: Some("host"),
            followed: &followed,
            score,
        };
        let trusted = |a| shows_at_once(ChatImages::Trusted, &a);
        assert!(trusted(author("me", None)));
        assert!(trusted(author("host", None)));
        assert!(trusted(author("friend", None)));
        assert!(trusted(author("other", Some(0.9))));
        assert!(!trusted(author("other", Some(0.0))));
        assert!(!trusted(author("other", None)));
        assert!(shows_at_once(ChatImages::All, &author("other", None)));
        assert!(!shows_at_once(ChatImages::Off, &author("me", Some(1.0))));
    }
}
