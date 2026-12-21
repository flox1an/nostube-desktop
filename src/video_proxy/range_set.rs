use serde::{Deserialize, Serialize};

/// Next contiguous segment state inside a requested half-open byte range `[pos, end)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segment {
    Cached(u64),
    Missing(u64),
}

/// Sorted, non-overlapping half-open byte intervals `[(start, end), ...]` with `start < end`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct RangeSet {
    intervals: Vec<(u64, u64)>,
}

impl RangeSet {
    #[allow(dead_code)]
    pub fn new() -> Self {
        Self {
            intervals: Vec::new(),
        }
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.intervals.is_empty()
    }

    pub fn intervals(&self) -> &[(u64, u64)] {
        &self.intervals
    }

    pub fn clear(&mut self) {
        self.intervals.clear();
    }

    /// Inserts half-open interval `[start, end)`, merging overlapping or adjacent intervals.
    pub fn insert(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }

        let mut merged_start = start;
        let mut merged_end = end;
        let mut first_overlap = None;
        let mut last_overlap = None;

        for (i, &(s, e)) in self.intervals.iter().enumerate() {
            if e < start {
                continue;
            }
            if s > end {
                if first_overlap.is_none() {
                    first_overlap = Some(i);
                    last_overlap = Some(i);
                }
                break;
            }
            // Overlapping or adjacent: merge.
            merged_start = merged_start.min(s);
            merged_end = merged_end.max(e);
            if first_overlap.is_none() {
                first_overlap = Some(i);
            }
            last_overlap = Some(i + 1);
        }

        match (first_overlap, last_overlap) {
            (Some(lo), Some(hi)) => {
                self.intervals.splice(lo..hi, [(merged_start, merged_end)]);
            }
            _ => {
                self.intervals.push((merged_start, merged_end));
            }
        }
    }

    /// Returns true when `total_len > 0` and the entire `[0, total_len)` range is covered.
    pub fn is_complete(&self, total_len: u64) -> bool {
        total_len > 0 && self.intervals.len() == 1 && self.intervals[0] == (0, total_len)
    }

    /// Returns whether the bytes starting at `pos` (up to `end`) are cached or missing.
    ///
    /// Callers must pass `pos < end`. Returned `seg_end` satisfies `pos < seg_end <= end`.
    pub fn next_segment(&self, pos: u64, end: u64) -> Segment {
        debug_assert!(pos < end);
        for &(s, e) in &self.intervals {
            if e <= pos {
                continue;
            }
            if s <= pos {
                return Segment::Cached(e.min(end));
            }
            return Segment::Missing(s.min(end));
        }
        Segment::Missing(end)
    }

    #[allow(dead_code)]
    pub fn covered_bytes(&self) -> u64 {
        self.intervals
            .iter()
            .map(|&(s, e)| e.saturating_sub(s))
            .sum()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ByteRange {
    FromTo { start: u64, end: u64 },
    From { start: u64 },
    Suffix { len: u64 },
}

impl ByteRange {
    /// Resolves to half-open `(start, end)` with `start < end <= total_len`.
    pub(crate) fn resolve(self, total_len: u64) -> Option<(u64, u64)> {
        if total_len == 0 {
            return None;
        }
        match self {
            Self::FromTo { start, end } => {
                if start >= total_len || start > end {
                    return None;
                }
                let exclusive_end = end.saturating_add(1).min(total_len);
                (start < exclusive_end).then_some((start, exclusive_end))
            }
            Self::From { start } => {
                if start >= total_len {
                    return None;
                }
                Some((start, total_len))
            }
            Self::Suffix { len } => {
                if len == 0 {
                    return None;
                }
                let start = total_len.saturating_sub(len);
                Some((start, total_len))
            }
        }
    }
}

/// Parses a single HTTP `Range: bytes=...` header value.
/// Returns `None` for invalid syntax, unsupported units, or multi-range specs.
pub(crate) fn parse_range_header(header_value: &str) -> Option<ByteRange> {
    let spec = header_value.trim();
    let rest = spec
        .strip_prefix("bytes=")
        .or_else(|| spec.strip_prefix("BYTES="))?;
    if rest.contains(',') {
        return None;
    }
    let (start_str, end_str) = rest.split_once('-')?;
    let start_str = start_str.trim();
    let end_str = end_str.trim();

    if start_str.is_empty() && end_str.is_empty() {
        return None;
    }
    if start_str.is_empty() {
        let len = end_str.parse::<u64>().ok()?;
        return Some(ByteRange::Suffix { len });
    }
    let start = start_str.parse::<u64>().ok()?;
    if end_str.is_empty() {
        return Some(ByteRange::From { start });
    }
    let end = end_str.parse::<u64>().ok()?;
    if start > end {
        return None;
    }
    Some(ByteRange::FromTo { start, end })
}
