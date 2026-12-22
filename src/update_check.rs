//! Asks GitHub once a day whether there is a newer release. The app only points to the
//! download; it never installs anything by itself.
//!
//! Packages that are updated by a package manager are built with `NOSTUBE_NO_UPDATE_CHECK`
//! set, which removes the check and its setting.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, bail};
use serde::{Deserialize, Serialize};

const LATEST_RELEASE: &str = "https://api.github.com/repos/flox1an/nostube-desktop/releases/latest";
const RELEASE_PAGES: &str = "https://github.com/flox1an/nostube-desktop/releases/";
const DAY: u64 = 24 * 60 * 60;
const MAX_NOTES: usize = 6000;

pub(crate) const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) fn is_supported() -> bool {
    option_env!("NOSTUBE_NO_UPDATE_CHECK").is_none()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Release {
    /// Without the leading `v`.
    pub version: String,
    pub notes: String,
    pub url: String,
}

/// Remembered between runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct UpdateState {
    checked_at: u64,
    release: Option<Release>,
    skipped: Option<String>,
}

impl UpdateState {
    pub(crate) fn load() -> Self {
        state_file()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub(crate) fn save(&self) {
        if let (Some(path), Ok(bytes)) = (state_file(), serde_json::to_vec(self)) {
            crate::persist::write_in_background(path, bytes);
        }
    }

    /// Also after the clock was set back.
    pub(crate) fn is_due(&self, now: u64) -> bool {
        now < self.checked_at || now - self.checked_at >= DAY
    }

    /// Remembers a check that reached GitHub. A useless answer keeps the known release.
    pub(crate) fn checked(&mut self, release: Option<Release>, now: u64) {
        self.checked_at = now;
        if release.is_some() {
            self.release = release;
        }
    }

    pub(crate) fn skip(&mut self) {
        self.skipped = self.release.as_ref().map(|r| r.version.clone());
    }

    /// The release to point out, if it is newer than `current` and was not skipped.
    pub(crate) fn news(&self, current: &str) -> Option<&Release> {
        self.release.as_ref().filter(|release| {
            is_newer(&release.version, current) && self.skipped.as_ref() != Some(&release.version)
        })
    }
}

fn state_file() -> Option<PathBuf> {
    crate::paths::data_dir().map(|dir| dir.join("update.json"))
}

fn version_numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.').map(|part| part.parse().ok());
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

/// `false` for anything but plain `major.minor.patch` versions.
fn is_newer(version: &str, current: &str) -> bool {
    match (version_numbers(version), version_numbers(current)) {
        (Some(version), Some(current)) => version > current,
        _ => false,
    }
}

pub(crate) async fn fetch_latest() -> anyhow::Result<Release> {
    let response = reqwest::Client::builder()
        .user_agent("nostube")
        .timeout(Duration::from_secs(20))
        .build()?
        .get(LATEST_RELEASE)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?;
    parse_release(&response.text().await?)
}

/// Whether GitHub answered at all. Without a connection it is worth trying again soon.
pub(crate) fn was_answered(err: &anyhow::Error) -> bool {
    err.downcast_ref::<reqwest::Error>()
        .is_none_or(|err| err.status().is_some())
}

fn parse_release(json: &str) -> anyhow::Result<Release> {
    #[derive(Deserialize)]
    struct Answer {
        tag_name: String,
        html_url: String,
        body: Option<String>,
    }
    let answer: Answer = serde_json::from_str(json)?;
    let version = answer
        .tag_name
        .strip_prefix('v')
        .unwrap_or(&answer.tag_name);
    version_numbers(version).context("unexpected version")?;
    if !answer.html_url.starts_with(RELEASE_PAGES) {
        bail!("unexpected release page");
    }
    Ok(Release {
        version: version.to_string(),
        notes: answer
            .body
            .unwrap_or_default()
            .chars()
            .take(MAX_NOTES)
            .collect(),
        url: answer.html_url,
    })
}

#[derive(Debug, PartialEq)]
pub(crate) enum NoteLine {
    Heading(String),
    Item(String),
    Text(String),
}

/// The little Markdown that release notes use, without the link to the list of changes.
pub(crate) fn note_lines(notes: &str) -> Vec<NoteLine> {
    notes
        .lines()
        .map(|line| line.replace("**", "").replace('`', ""))
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with("Full Changelog") {
                None
            } else if line.starts_with('#') {
                Some(NoteLine::Heading(
                    line.trim_start_matches('#').trim().to_string(),
                ))
            } else if let Some(item) = line.strip_prefix("- ").or(line.strip_prefix("* ")) {
                Some(NoteLine::Item(item.to_string()))
            } else {
                Some(NoteLine::Text(line.to_string()))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str) -> Release {
        Release {
            version: version.into(),
            notes: String::new(),
            url: format!("{RELEASE_PAGES}tag/v{version}"),
        }
    }

    #[test]
    fn compares_versions_by_number() {
        assert!(is_newer("0.0.10", "0.0.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.0.5", "0.0.5"));
        assert!(!is_newer("0.0.4", "0.0.5"));
        assert!(!is_newer("0.1.0-beta", "0.0.5"));
        assert!(!is_newer("nightly", "0.0.5"));
        assert!(version_numbers(CURRENT_VERSION).is_some());
    }

    #[test]
    fn checks_once_a_day() {
        let mut state = UpdateState::default();
        assert!(state.is_due(10 * DAY));
        state.checked(Some(release("0.0.6")), 10 * DAY);
        assert!(!state.is_due(11 * DAY - 1));
        assert!(state.is_due(11 * DAY));
        assert!(state.is_due(9 * DAY));
        state.checked(None, 11 * DAY);
        assert!(!state.is_due(11 * DAY));
        assert_eq!(state.news("0.0.5"), Some(&release("0.0.6")));
    }

    #[test]
    fn a_skipped_version_stays_quiet_until_the_next_one() {
        let mut state = UpdateState::default();
        assert_eq!(state.news("0.0.5"), None);
        state.checked(Some(release("0.0.6")), 0);
        assert_eq!(state.news("0.0.5"), Some(&release("0.0.6")));
        assert_eq!(state.news("0.0.6"), None);
        state.skip();
        assert_eq!(state.news("0.0.5"), None);
        state.checked(Some(release("0.0.7")), 0);
        assert_eq!(state.news("0.0.5"), Some(&release("0.0.7")));
    }

    #[test]
    fn reads_the_answer_and_rejects_foreign_links() {
        let answer = |tag: &str, url: &str| {
            parse_release(&format!(
                r#"{{"tag_name":"{tag}","html_url":"{url}","body":null}}"#
            ))
        };
        let url = format!("{RELEASE_PAGES}tag/v0.0.6");
        assert_eq!(answer("v0.0.6", &url).unwrap(), release("0.0.6"));
        assert!(answer("latest", &url).is_err());
        assert!(answer("v0.0.6", "https://example.com/v0.0.6").is_err());
        assert!(parse_release("not json").is_err());
    }

    #[tokio::test]
    async fn only_connection_errors_are_retried_soon() {
        let refused = reqwest::get("http://127.0.0.1:9/").await.unwrap_err();
        assert!(!was_answered(&refused.into()));
        assert!(was_answered(&parse_release("not json").unwrap_err()));
    }

    #[test]
    fn simplifies_release_notes() {
        let notes = "## New\n\n- **Fast**: run `it`\nBye\n**Full Changelog**: https://x";
        assert_eq!(
            note_lines(notes),
            [
                NoteLine::Heading("New".into()),
                NoteLine::Item("Fast: run it".into()),
                NoteLine::Text("Bye".into()),
            ]
        );
    }

    #[tokio::test]
    #[ignore = "asks GitHub"]
    async fn finds_the_latest_release() {
        let release = fetch_latest().await.unwrap();
        assert!(version_numbers(&release.version).is_some());
    }
}
