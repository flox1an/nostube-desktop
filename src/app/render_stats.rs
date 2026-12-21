//! Opt-in render counter for profiling: `NOSTUBE_RENDER_STATS=1` prints how often
//! each instrumented view rendered during the last second.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("NOSTUBE_RENDER_STATS").is_some())
}

thread_local! {
    static COUNTS: RefCell<(Instant, BTreeMap<&'static str, u32>)> =
        RefCell::new((Instant::now(), BTreeMap::new()));
}

/// Counts one render of `view`; prints and resets the counts once per second.
pub(crate) fn tick(view: &'static str) {
    if !enabled() {
        return;
    }
    COUNTS.with(|cell| {
        let mut guard = cell.borrow_mut();
        let (started, counts) = &mut *guard;
        *counts.entry(view).or_default() += 1;
        if started.elapsed() >= Duration::from_secs(1) {
            let line: Vec<String> = counts.iter().map(|(k, v)| format!("{k}={v}")).collect();
            eprintln!("[render_stats] renders/s: {}", line.join(" "));
            counts.clear();
            *started = Instant::now();
        }
    });
}
