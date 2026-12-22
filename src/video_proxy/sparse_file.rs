#[cfg(not(unix))]
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
#[cfg(not(unix))]
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::media_cache::CacheTarget;

use super::range_set::RangeSet;

pub(super) static SIDECAR_TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(super) struct PartSidecar {
    pub(super) total_len: u64,
    pub(super) content_type: Option<String>,
    pub(super) etag: Option<String>,
    pub(super) last_modified: Option<String>,
    pub(super) ranges: RangeSet,
    pub(super) source_url: String,
}

/// Positional file handle allowing concurrent offset reads/writes without clobbering file offset.
pub(super) struct SparseFile {
    #[cfg(unix)]
    file: std::fs::File,
    #[cfg(not(unix))]
    file: Mutex<std::fs::File>,
}

impl SparseFile {
    pub(super) fn open_read_write(path: &Path, create_truncate: bool) -> std::io::Result<Self> {
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true).write(true).create(true);
        if create_truncate {
            opts.truncate(true);
        }
        let file = opts.open(path)?;
        Ok(Self {
            #[cfg(unix)]
            file,
            #[cfg(not(unix))]
            file: Mutex::new(file),
        })
    }

    pub(super) fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            let mut offset = offset;
            let mut filled = 0;
            while filled < buf.len() {
                let n = self.file.read_at(&mut buf[filled..], offset)?;
                if n == 0 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "unexpected EOF reading sparse cache file",
                    ));
                }
                filled += n;
                offset += n as u64;
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(buf)
        }
    }

    pub(super) fn write_all_at(&self, buf: &[u8], offset: u64) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            let mut offset = offset;
            let mut written = 0;
            while written < buf.len() {
                let n = self.file.write_at(&buf[written..], offset)?;
                if n == 0 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::WriteZero,
                        "failed writing sparse cache file",
                    ));
                }
                written += n;
                offset += n as u64;
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
            file.seek(SeekFrom::Start(offset))?;
            file.write_all(buf)
        }
    }
}

pub(super) fn open_or_resume_part_file(
    part_path: &Path,
    sidecar_path: &Path,
    target: &CacheTarget,
    total_len: u64,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> (std::io::Result<SparseFile>, RangeSet) {
    if part_path.is_file()
        && sidecar_path.is_file()
        && let Ok(part_meta) = std::fs::metadata(part_path)
        && let Ok(json_bytes) = std::fs::read(sidecar_path)
        && let Ok(sidecar) = serde_json::from_slice::<PartSidecar>(&json_bytes)
        && sidecar.total_len == total_len
    {
        let validators_match = match target {
            CacheTarget::Blossom { .. } => true,
            CacheTarget::External { .. } => {
                sidecar.etag.as_deref() == etag && sidecar.last_modified.as_deref() == last_modified
            }
        };
        let ranges_valid = sidecar
            .ranges
            .intervals()
            .iter()
            .all(|&(s, e)| s < e && e <= total_len && e <= part_meta.len());

        if validators_match
            && ranges_valid
            && let Ok(file) = SparseFile::open_read_write(part_path, false)
        {
            return (Ok(file), sidecar.ranges);
        }
    }

    let _ = std::fs::remove_file(sidecar_path);
    let file = SparseFile::open_read_write(part_path, true);
    (file, RangeSet::new())
}

pub(super) fn write_sidecar_atomic(sidecar_path: &Path, sidecar: &PartSidecar) -> Result<()> {
    let data = serde_json::to_vec(sidecar).context("failed to serialize sidecar")?;
    let seq = SIDECAR_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let parent = sidecar_path
        .parent()
        .context("sidecar path has no parent")?;
    let name = sidecar_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("part.json");
    let tmp_path = parent.join(format!("{name}.tmp.{pid}.{seq}"));

    if let Err(err) = std::fs::write(&tmp_path, &data) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).context("failed writing temp sidecar");
    }
    if let Err(err) = std::fs::rename(&tmp_path, sidecar_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).context("failed renaming sidecar");
    }
    Ok(())
}
