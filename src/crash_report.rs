//! Writes a text file for every panic, for the user to attach to a bug report. Nothing is sent.
//!
//! Crashes inside native libraries (signals such as SIGSEGV) are not covered.

use std::backtrace::Backtrace;
use std::fmt::Write as _;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use jiff::Timestamp;

use crate::*;

const MAX_REPORTS: usize = 5;
const MAX_MESSAGE_CHARS: usize = 4000;
/// Holds the name of the newest report the user was told about.
const SEEN_FILE: &str = "last-seen";
const NOTICE_TIME: Duration = Duration::from_secs(15);
const REDACTED: &str = "[redacted]";

/// Installs the panic hook. The previous hook runs afterwards.
pub(crate) fn install() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write_report(info);
        previous(info);
        let message = panic_message(info);
        if !is_follow_up(message) {
            crate::startup::report_panic(&redact(message));
        }
    }));
}

/// Must not panic itself: that would abort the process without any output.
fn write_report(info: &PanicHookInfo<'_>) {
    static WRITTEN: AtomicBool = AtomicBool::new(false);
    let message = panic_message(info);
    if WRITTEN.swap(true, Ordering::Relaxed) && is_follow_up(message) {
        return;
    }
    let Some(dir) = reports_dir() else {
        return;
    };
    let now = Timestamp::now();
    let thread = std::thread::current();
    let report = format_report(&Report {
        time: now,
        thread: thread.name().unwrap_or("unnamed"),
        message,
        location: info.location().map(ToString::to_string),
        backtrace: Backtrace::force_capture().to_string(),
    });
    let report = shorten_home(&redact(&report), paths::home_dir().as_deref());
    let path = dir.join(report_name(now, std::process::id()));
    let written = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, report));
    match written {
        Ok(()) => prune(&dir),
        Err(err) => eprintln!("[crash_report] cannot write {}: {err}", path.display()),
    }
}

fn reports_dir() -> Option<PathBuf> {
    paths::data_dir().map(|dir| dir.join("crashes"))
}

fn panic_message<'a>(info: &'a PanicHookInfo<'_>) -> &'a str {
    let payload = info.payload();
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("(no text)")
}

/// Rust panics a second time when a panic reaches code that cannot unwind, such as an event
/// handler called by the system. Only the first one tells what happened.
fn is_follow_up(message: &str) -> bool {
    message.starts_with("panic in a function that cannot unwind")
        || message.starts_with("panic in a destructor during cleanup")
}

struct Report<'a> {
    time: Timestamp,
    thread: &'a str,
    message: &'a str,
    location: Option<String>,
    backtrace: String,
}

fn format_report(report: &Report) -> String {
    let mut message: String = report.message.chars().take(MAX_MESSAGE_CHARS).collect();
    if message.len() < report.message.len() {
        message.push('…');
    }
    let mut text = String::new();
    let _ = write!(
        text,
        "nostube crash report\n\n\
         Time:     {:.0}\n\
         Version:  {}\n\
         System:   {} {}\n\
         Thread:   {}\n\
         Location: {}\n\n\
         Message:\n{message}\n\n\
         Backtrace:\n{}\n",
        report.time,
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        report.thread,
        report.location.as_deref().unwrap_or("unknown"),
        report.backtrace,
    );
    text
}

/// Names sort by time.
fn report_name(time: Timestamp, pid: u32) -> String {
    format!("crash-{}-{pid}.txt", time.strftime("%Y%m%d-%H%M%S-%3f"))
}

fn is_report_name(name: &str) -> bool {
    name.starts_with("crash-") && name.ends_with(".txt")
}

/// All but the newest `keep` reports.
fn outdated_reports(mut names: Vec<String>, keep: usize) -> Vec<String> {
    names.sort_unstable();
    names.truncate(names.len().saturating_sub(keep));
    names
}

/// The newest report, unless the user knows about it.
fn unseen_report(names: Vec<String>, last_seen: &str) -> Option<String> {
    names
        .into_iter()
        .max()
        .filter(|name| name.as_str() > last_seen.trim())
}

fn report_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_report_name(name))
        .collect()
}

fn prune(dir: &Path) {
    for name in outdated_reports(report_names(dir), MAX_REPORTS) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

/// Removes everything that could be a credential, rather too much than too little.
fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (line, end) = match line.strip_suffix('\n') {
            Some(line) => (line, "\n"),
            None => (line, ""),
        };
        let secret_at = secret_value_start(line);
        redact_words(&line[..secret_at.unwrap_or(line.len())], &mut out);
        if secret_at.is_some() {
            out.push_str(REDACTED);
        }
        out.push_str(end);
    }
    out
}

/// Where the value of an assignment such as `secret=…` or `"password": …` starts.
fn secret_value_start(line: &str) -> Option<usize> {
    const NAMES: [&str; 8] = [
        "secret",
        "secret_key",
        "private_key",
        "password",
        "token",
        "api_key",
        "authorization",
        "bearer",
    ];
    // Keeps all byte positions.
    let lower = line.to_ascii_lowercase();
    NAMES
        .iter()
        .flat_map(|name| {
            lower
                .match_indices(name)
                .map(move |(at, _)| (name, at + name.len()))
        })
        .filter_map(|(name, end)| {
            let rest = &lower[end..];
            let value = rest.trim_start_matches(['"', '\'', '\\', ' ']);
            let start = end + rest.len() - value.len();
            // `token::parse` is a path in the code.
            let assigned = value.starts_with("%3d")
                || value.starts_with('=')
                || (value.starts_with(':') && !value.starts_with("::"));
            if assigned {
                Some(start + 1)
            } else {
                (*name == "bearer" && rest.starts_with(' ')).then_some(start)
            }
        })
        .min()
}

/// Shortens links and removes keys.
fn redact_words(line: &str, out: &mut String) {
    let is_delimiter =
        |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '(' | ')' | ',');
    for part in line.split_inclusive(is_delimiter) {
        let word = part.trim_end_matches(is_delimiter);
        let delimiter = &part[word.len()..];
        match word.split_once("://") {
            Some((scheme, rest)) => redact_link(scheme, rest, out),
            None => redact_keys(word, out),
        }
        out.push_str(delimiter);
    }
}

/// Keeps host and path only. Signer links consist of secrets.
fn redact_link(scheme: &str, rest: &str, out: &mut String) {
    let scheme_name = scheme.to_ascii_lowercase();
    redact_keys(scheme, out);
    out.push_str("://");
    if scheme_name.ends_with("bunker") || scheme_name.ends_with("nostrconnect") {
        out.push_str(REDACTED);
        return;
    }
    let link = rest.split(['?', '#']).next().unwrap_or_default();
    let (host, path) = link.split_at(link.find('/').unwrap_or(link.len()));
    if let Some((_, host)) = host.rsplit_once('@') {
        out.push_str(REDACTED);
        out.push('@');
        redact_keys(host, out);
    } else {
        redact_keys(host, out);
    }
    redact_keys(path, out);
    if link.len() < rest.len() {
        out.push('?');
        out.push_str(REDACTED);
    }
}

/// Replaces private keys. In hex they look like public keys and event IDs, so those go, too.
fn redact_keys(word: &str, out: &mut String) {
    for part in word.split_inclusive(|c: char| !c.is_ascii_alphanumeric()) {
        let run = part.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
        let lower = run.to_ascii_lowercase();
        let is_key = lower.contains("nsec1")
            || lower.contains("ncryptsec1")
            || (run.len() >= 64 && run.bytes().all(|b| b.is_ascii_hexdigit()));
        out.push_str(if is_key { REDACTED } else { run });
        out.push_str(&part[run.len()..]);
    }
}

/// Writes `~` for the home directory, which usually contains the user's name.
fn shorten_home(text: &str, home: Option<&Path>) -> String {
    let home = home.map(|home| home.to_string_lossy().into_owned());
    let home = home.unwrap_or_default();
    let home = home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return text.to_string();
    }
    let mut text = replace_dir(text, home);
    if home.contains('\\') {
        // As printed by `{:?}`, and as in file URLs.
        text = replace_dir(&text, &home.replace('\\', "\\\\"));
        text = replace_dir(&text, &home.replace('\\', "/"));
    }
    text
}

/// Leaves other directories alone whose names merely start the same.
fn replace_dir(text: &str, dir: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(dir) {
        let (before, after) = (&rest[..at], &rest[at + dir.len()..]);
        out.push_str(before);
        let name_goes_on = after
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
        out.push_str(if name_goes_on { dir } else { "~" });
        rest = after;
    }
    out.push_str(rest);
    out
}

impl NosTubeApp {
    /// Tells the user once about a report from an earlier run.
    pub(crate) fn announce_crash_report(&self, cx: &mut Context<Self>) {
        let Some(dir) = reports_dir() else {
            return;
        };
        let last_seen = std::fs::read_to_string(dir.join(SEEN_FILE)).unwrap_or_default();
        let Some(name) = unseen_report(report_names(&dir), &last_seen) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            // Leaves the first seconds to other notices, such as the one about signing in.
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let shown = this.update(cx, |this, cx| {
                    if this.notice.is_some() || !this.chrome_visible {
                        return false;
                    }
                    let path = shorten_home(&dir.to_string_lossy(), paths::home_dir().as_deref());
                    let text = tf(this.settings.language, "notice.crash_report", &[&path]);
                    this.notice = Some((text, Instant::now() + NOTICE_TIME));
                    cx.notify();
                    true
                });
                match shown {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(_) => return,
                }
            }
            if let Err(err) = std::fs::write(dir.join(SEEN_FILE), &name) {
                eprintln!("[crash_report] cannot remember the notice: {err}");
            }
        })
        .detach();
    }
}

#[cfg(test)]
#[path = "crash_report_tests.rs"]
mod tests;
