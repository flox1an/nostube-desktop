//! Prints problems reported by libraries through the `log` crate. Without a logger, a failure
//! to open the window or to draw in it would leave no trace at all.

use log::{Level, LevelFilter, Log, Metadata, Record};

struct StderrLog;

/// Errors from everywhere, warnings only from the UI and its renderer.
fn is_relevant(level: Level, target: &str) -> bool {
    level == Level::Error || (level == Level::Warn && target.starts_with("gpui"))
}

impl Log for StderrLog {
    fn enabled(&self, metadata: &Metadata) -> bool {
        is_relevant(metadata.level(), metadata.target())
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}", record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

pub(crate) fn init() {
    if log::set_logger(&StderrLog).is_ok() {
        log::set_max_level(LevelFilter::Warn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_errors_and_ui_warnings() {
        assert!(is_relevant(Level::Error, "wgpu_core"));
        assert!(is_relevant(
            Level::Warn,
            "gpui_renderer_wgpu::wgpu_renderer"
        ));
        assert!(!is_relevant(Level::Warn, "wgpu_core"));
        assert!(!is_relevant(Level::Info, "gpui"));
    }
}
