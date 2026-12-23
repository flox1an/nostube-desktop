//! Background writer for small state files (history, community state).
//!
//! Callers serialize on their own thread (cheap) and hand the bytes over; one worker
//! thread writes them atomically (temp file + rename) in submission order, so a
//! newer snapshot can never be overwritten by an older one. Pending writes for the
//! same path are coalesced: only the newest snapshot is written.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

#[derive(Default)]
struct Queue {
    pending: VecDeque<(PathBuf, Vec<u8>)>,
    busy: bool,
}

struct Writer {
    queue: Mutex<Queue>,
    wake: Condvar,
    idle: Condvar,
}

/// `None` if the system refuses another thread.
fn writer() -> Option<&'static Arc<Writer>> {
    static WRITER: OnceLock<Option<Arc<Writer>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let writer = Arc::new(Writer {
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            idle: Condvar::new(),
        });
        let worker = Arc::clone(&writer);
        std::thread::Builder::new()
            .name("persist-writer".into())
            .spawn(move || worker_loop(&worker))
            .inspect_err(|err| eprintln!("[persist] no writer thread: {err}"))
            .ok()?;
        Some(writer)
    });
    writer.as_ref()
}

fn worker_loop(writer: &Writer) {
    loop {
        let (path, bytes) = {
            let mut queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(job) = queue.pending.pop_front() {
                    queue.busy = true;
                    break job;
                }
                queue.busy = false;
                writer.idle.notify_all();
                queue = writer.wake.wait(queue).unwrap_or_else(|e| e.into_inner());
            }
        };
        write_or_log(&path, &bytes);
    }
}

fn write_or_log(path: &Path, bytes: &[u8]) {
    if let Err(err) = write_atomic(path, bytes) {
        eprintln!("[persist] failed writing {}: {err}", path.display());
    }
}

/// Queues `bytes` to be written atomically to `path` on the writer thread.
pub fn write_in_background(path: PathBuf, bytes: Vec<u8>) {
    let Some(writer) = writer() else {
        write_or_log(&path, &bytes);
        return;
    };
    let mut queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
    coalesce(&mut queue.pending, path, bytes);
    writer.wake.notify_one();
}

/// Blocks until every queued write has finished (call before the process exits).
pub fn flush() {
    let Some(writer) = writer() else {
        return;
    };
    let mut queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
    while queue.busy || !queue.pending.is_empty() {
        queue = writer.idle.wait(queue).unwrap_or_else(|e| e.into_inner());
    }
}

/// Replaces a queued snapshot for the same path in place (keeping its queue position),
/// otherwise appends.
fn coalesce(pending: &mut VecDeque<(PathBuf, Vec<u8>)>, path: PathBuf, bytes: Vec<u8>) {
    if let Some(slot) = pending.iter_mut().find(|(p, _)| *p == path) {
        slot.1 = bytes;
    } else {
        pending.push_back((path, bytes));
    }
}

/// Writes `bytes` to a unique temp file next to `path` and renames it into place.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state.json");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = path.with_file_name(format!(".{file_name}.{}.{nanos}.tmp", std::process::id()));
    if let Err(err) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesce_keeps_latest_snapshot_per_path_in_order() {
        let mut pending = VecDeque::new();
        coalesce(&mut pending, PathBuf::from("a"), b"1".to_vec());
        coalesce(&mut pending, PathBuf::from("b"), b"2".to_vec());
        coalesce(&mut pending, PathBuf::from("a"), b"3".to_vec());
        let flat: Vec<_> = pending
            .iter()
            .map(|(p, b)| (p.to_str().unwrap().to_string(), b.clone()))
            .collect();
        assert_eq!(
            flat,
            vec![("a".into(), b"3".to_vec()), ("b".into(), b"2".to_vec())]
        );
    }

    #[test]
    fn background_write_lands_after_flush() {
        let dir = std::env::temp_dir().join(format!(
            "nostube-persist-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("state.json");
        write_in_background(path.clone(), b"first".to_vec());
        write_in_background(path.clone(), b"second".to_vec());
        flush();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let _ = fs::remove_dir_all(&dir);
    }
}
