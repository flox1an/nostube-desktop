use nostr_database::{
    DatabaseEventStatus, Features, NostrDatabase, RejectedReason as Reason,
    SaveEventStatus as Status, error::Error,
};
use nostr_sdk::prelude::{Event, EventId, Filter, Timestamp};
use rusqlite::{Connection, params, params_from_iter, types::Value};
use std::{collections::BTreeSet, future::Future, path::Path, pin::Pin, sync::Arc};
use tokio::sync::{Mutex, broadcast};

type Job<'a, T> = Pin<Box<dyn Future<Output = Result<T, Error>> + Send + 'a>>;
type Pool = Arc<Mutex<Connection>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelayStats {
    pub path: String,
    pub db_bytes: u64,
    pub total_events: u64,
    pub video_events: u64,
    pub short_events: u64,
    pub live_events: u64,
    pub audio_events: u64,
    pub profile_events: u64,
    pub comment_events: u64,
    pub reaction_events: u64,
    pub other_events: u64,
}

pub fn classify_kind_stats(counts: &[(u16, u64)]) -> RelayStats {
    let mut stats = RelayStats::default();
    for &(kind, count) in counts {
        stats.total_events = stats.total_events.saturating_add(count);
        match kind {
            21 | 34235 => stats.video_events = stats.video_events.saturating_add(count),
            22 | 34236 => stats.short_events = stats.short_events.saturating_add(count),
            30311 => stats.live_events = stats.live_events.saturating_add(count),
            31337 | 34139 | 36787 => stats.audio_events = stats.audio_events.saturating_add(count),
            0 => stats.profile_events = stats.profile_events.saturating_add(count),
            1 | 1111 | 1311 => stats.comment_events = stats.comment_events.saturating_add(count),
            7 => stats.reaction_events = stats.reaction_events.saturating_add(count),
            _ => stats.other_events = stats.other_events.saturating_add(count),
        }
    }
    stats
}

fn sqlite_total_bytes(path: &Path) -> u64 {
    let base = path.as_os_str().to_string_lossy();
    let mut total = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    for suffix in ["-wal", "-shm"] {
        let sidecar = format!("{base}{suffix}");
        total = total.saturating_add(std::fs::metadata(sidecar).map(|m| m.len()).unwrap_or(0));
    }
    total
}

#[derive(Debug)]
pub struct Store {
    writer: Pool,
    reader: Pool,
    pub changes: broadcast::Sender<Arc<Event>>,
}

pub fn allowed(e: &Event) -> bool {
    matches!(
        e.kind.as_u16(),
        0 | 1
            | 3
            | 5
            | 7
            | 21
            | 22
            | 1111
            | 1311
            | 10002
            | 10020
            | 30005
            | 30311
            | 31337
            | 34139
            | 34235
            | 34236
            | 36787
    ) && !e.is_protected()
        && e.created_at.as_secs() <= i64::MAX as u64
}

// Acquire asynchronously before entering the blocking pool to avoid parking Tokio workers.
async fn run<T: Send + 'static>(
    pool: Pool,
    job: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
) -> Result<T, Error> {
    let mut conn = pool.lock_owned().await;
    tokio::task::spawn_blocking(move || job(&mut conn))
        .await
        .map_err(Error::other)?
        .map_err(Error::storage)
}

impl Store {
    pub async fn stats(&self, path: &Path) -> Result<RelayStats, Error> {
        let counts: Vec<(u16, u64)> = run(self.reader.clone(), |conn| {
            let mut stmt = conn.prepare("SELECT kind, COUNT(*) FROM events GROUP BY kind")?;
            let rows = stmt.query_map([], |row| {
                let kind: i64 = row.get(0)?;
                let count: i64 = row.get(1)?;
                Ok((kind.max(0) as u16, count.max(0) as u64))
            })?;
            rows.collect()
        })
        .await?;
        let mut stats = classify_kind_stats(&counts);
        stats.path = path.to_string_lossy().into_owned();
        stats.db_bytes = sqlite_total_bytes(path);
        Ok(stats)
    }
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(path)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;
          PRAGMA busy_timeout=5000; PRAGMA temp_store=MEMORY;
          BEGIN;
          CREATE TABLE IF NOT EXISTS events (
            row INTEGER PRIMARY KEY,id BLOB UNIQUE NOT NULL,author BLOB NOT NULL,
            kind INTEGER NOT NULL,ts INTEGER NOT NULL,expires INTEGER,addr TEXT UNIQUE,json TEXT NOT NULL);
          CREATE INDEX IF NOT EXISTS by_author ON events(author,kind,ts DESC,id);
          CREATE INDEX IF NOT EXISTS by_kind ON events(kind,ts DESC,id);
          CREATE INDEX IF NOT EXISTS latest ON events(ts DESC,id);
          CREATE TABLE IF NOT EXISTS tags (
            tag TEXT,value TEXT,event_row INTEGER REFERENCES events(row) ON DELETE CASCADE,
            PRIMARY KEY(tag,value,event_row)) WITHOUT ROWID;
          CREATE INDEX IF NOT EXISTS by_event ON tags(event_row);
          CREATE TABLE IF NOT EXISTS deleted (author BLOB,target TEXT,ts INTEGER,PRIMARY KEY(author,target)) WITHOUT ROWID;
          CREATE VIRTUAL TABLE IF NOT EXISTS search USING fts5(body);
          CREATE TRIGGER IF NOT EXISTS remove_search AFTER DELETE ON events BEGIN
            DELETE FROM search WHERE rowid=old.row;
          END;
          COMMIT;")?;
        // Refresh planner statistics (sampled, so a few ms even for large stores) before
        // the reader opens: an open connection keeps the statistics it loaded.
        if let Err(err) = conn.execute_batch("PRAGMA analysis_limit=400; PRAGMA optimize=0x10002;")
        {
            eprintln!("[relay] PRAGMA optimize failed: {err}");
        }
        let reader = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        reader.execute_batch("PRAGMA busy_timeout=5000; PRAGMA temp_store=MEMORY;")?;
        Ok(Self {
            writer: Arc::new(Mutex::new(conn)),
            reader: Arc::new(Mutex::new(reader)),
            changes: broadcast::channel(1024).0,
        })
    }

    pub async fn insert(&self, events: Vec<Event>) -> Result<Vec<Status>, Error> {
        if events.is_empty() {
            return Ok(vec![]);
        }
        let changes = self.changes.clone();
        run(self.writer.clone(), move |conn| {
            let tx = conn.transaction()?;
            let statuses = events
                .iter()
                .map(|event| save(&tx, event))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            // A later event in the same transaction may replace or delete an earlier one.
            let mut visible = Vec::new();
            {
                let mut exists = tx.prepare_cached("SELECT 1 FROM events WHERE id=?")?;
                for (event, status) in events.into_iter().zip(&statuses) {
                    if status.is_success() && exists.exists([event.id.as_bytes()])? {
                        visible.push(event);
                    }
                }
            }
            tx.commit()?;
            for event in visible {
                let _ = changes.send(Arc::new(event));
            }
            Ok(statuses)
        })
        .await
    }
}

fn save(c: &Connection, e: &Event) -> rusqlite::Result<Status> {
    if !allowed(e) {
        return Ok(Status::Rejected(Reason::Other));
    }
    if e.tags.expiration().is_some_and(|t| t <= Timestamp::now()) {
        return Ok(Status::Rejected(Reason::Expired));
    }
    let id = e.id.as_bytes();
    let author = e.pubkey.as_bytes();
    let kind = e.kind.as_u16();
    let ts = e.created_at.as_secs() as i64;
    if c.prepare_cached("SELECT 1 FROM events WHERE id=?")?
        .exists([id])?
    {
        return Ok(Status::Rejected(Reason::Duplicate));
    }
    // Internal source is the SDK (verified), but imports and WS must also verify.
    if e.verify().is_err() {
        return Ok(Status::Rejected(Reason::Other));
    }
    let addr = if e.kind.is_addressable() || e.kind.is_replaceable() {
        let d = if e.kind.is_addressable() {
            e.tags.identifier().unwrap_or_default()
        } else {
            String::new()
        };
        Some(format!("{kind}:{}:{d}", e.pubkey.to_hex()))
    } else {
        None
    };
    if kind != 5
        && c.prepare_cached(
            "SELECT 1 FROM deleted WHERE author=? AND (target=? OR (target=? AND ts>=?))",
        )?
        .exists(params![author, e.id.to_hex(), addr, ts])?
    {
        return Ok(Status::Rejected(Reason::Deleted));
    }
    if let Some(addr) = &addr {
        if c.prepare_cached("SELECT 1 FROM events WHERE addr=? AND (ts>? OR (ts=? AND id<?))")?
            .exists(params![addr, ts, ts, id])?
        {
            return Ok(Status::Rejected(Reason::Replaced));
        }
        c.prepare_cached("DELETE FROM events WHERE addr=?")?
            .execute([addr])?;
    }
    if kind == 5 {
        for tag in e.tags.iter() {
            let [name, target, ..] = tag.as_slice() else {
                continue;
            };
            match name.as_str() {
                "e" => {
                    let Ok(target_id) = EventId::from_hex(target) else {
                        continue;
                    };
                    c.prepare_cached("DELETE FROM events WHERE author=? AND id=? AND kind!=5")?
                        .execute(params![author, target_id.as_bytes()])?;
                }
                "a" if target.split(':').nth(1) == Some(&e.pubkey.to_hex()) => {
                    c.prepare_cached("DELETE FROM events WHERE author=? AND addr=? AND ts<=?")?
                        .execute(params![author, target, ts])?;
                }
                _ => continue,
            }
            c.prepare_cached("INSERT INTO deleted VALUES(?,?,?) ON CONFLICT(author,target) DO UPDATE SET ts=max(ts,excluded.ts)")?.execute(params![author,target,ts])?;
        }
    }
    let expires = e
        .tags
        .expiration()
        .map(|t| t.as_secs().min(i64::MAX as u64) as i64);
    let raw = serde_json::to_string(e).expect("serializable Nostr event");
    c.prepare_cached(
        "INSERT INTO events(id,author,kind,ts,expires,addr,json) VALUES(?,?,?,?,?,?,?)",
    )?
    .execute(params![id, author, kind, ts, expires, addr, raw])?;
    let row = c.last_insert_rowid();
    let mut add = c.prepare_cached("INSERT OR IGNORE INTO tags VALUES(?,?,?)")?;
    // Full-text search only serves videos, shorts, live streams and profiles; indexing
    // reactions, comments and lists only bloated the FTS table.
    let searchable = is_searchable_kind(kind);
    let mut text = if searchable {
        e.content.clone()
    } else {
        String::new()
    };
    for tag in e.tags.iter() {
        let [name, value, ..] = tag.as_slice() else {
            continue;
        };
        if name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic() {
            add.execute(params![name, value, row])?;
        }
        if searchable
            && matches!(
                name.as_str(),
                "title" | "summary" | "description" | "t" | "alt"
            )
        {
            text.push(' ');
            text.push_str(value);
        }
    }
    if searchable {
        c.prepare_cached("INSERT INTO search(rowid,body) VALUES(?,?)")?
            .execute(params![row, text])?;
    }
    Ok(Status::Success)
}

/// Kinds whose text goes into the FTS index (profiles, videos, shorts, live streams).
pub(crate) fn is_searchable_kind(kind: u16) -> bool {
    matches!(kind, 0 | 21 | 22 | 30311 | 34235 | 34236)
}

// All values are bound. Column names come exclusively from constants below.
fn select(f: &Filter) -> (String, Vec<Value>) {
    let mut sql = String::from(" FROM events WHERE (expires IS NULL OR expires>?)");
    let mut args = vec![Value::Integer(Timestamp::now().as_secs() as i64)];
    let mut list = |col: &str, values: Vec<Value>| {
        if values.is_empty() {
            sql.push_str(" AND 0");
            return;
        }
        sql.push_str(&format!(
            " AND {col} IN ({})",
            vec!["?"; values.len()].join(",")
        ));
        args.extend(values);
    };
    if let Some(ids) = &f.ids {
        list(
            "id",
            ids.iter()
                .map(|x| Value::Blob(x.as_bytes().to_vec()))
                .collect(),
        );
    }
    if let Some(authors) = &f.authors {
        list(
            "author",
            authors
                .iter()
                .map(|x| Value::Blob(x.as_bytes().to_vec()))
                .collect(),
        );
    }
    if let Some(kinds) = &f.kinds {
        list(
            "kind",
            kinds
                .iter()
                .map(|x| Value::Integer(x.as_u16().into()))
                .collect(),
        );
    }
    for (name, values) in &f.generic_tags {
        if values.is_empty() {
            sql.push_str(" AND 0");
            continue;
        }
        sql.push_str(&format!(
            " AND row IN (SELECT event_row FROM tags WHERE tag=? AND value IN ({}))",
            vec!["?"; values.len()].join(",")
        ));
        args.push(Value::Text(name.to_string()));
        args.extend(values.iter().cloned().map(Value::Text));
    }
    if f.since.is_some_and(|t| t.as_secs() > i64::MAX as u64) {
        sql.push_str(" AND 0");
    }
    for (op, t) in [(">=", f.since), ("<=", f.until)] {
        if let Some(t) = t {
            sql.push_str(&format!(" AND ts{op}?"));
            args.push(Value::Integer(t.as_secs().min(i64::MAX as u64) as i64));
        }
    }
    if let Some(q) = &f.search {
        let tokens: Vec<_> = q
            .split_whitespace()
            .take(32)
            .map(|s| format!("\"{}\"*", s.replace('"', "\"\"")))
            .collect();
        if !tokens.is_empty() {
            sql.push_str(" AND row IN (SELECT rowid FROM search WHERE search MATCH ?)");
            args.push(Value::Text(tokens.join(" AND ")));
        }
    }
    sql.push_str(" ORDER BY ts DESC,id ASC");
    if let Some(limit) = f.limit {
        sql.push_str(" LIMIT ?");
        args.push(Value::Integer(limit.min(i64::MAX as usize) as i64));
    }
    (sql, args)
}

impl NostrDatabase for Store {
    fn backend(&self) -> &'static str {
        "nostube-sqlite"
    }
    fn features(&self) -> Features {
        Features {
            persistent: true,
            event_expiration: true,
            full_text_search: true,
            request_to_vanish: false,
        }
    }
    fn save_event<'a>(&'a self, event: &'a Event) -> Job<'a, Status> {
        Box::pin(async move { Ok(self.insert(vec![event.clone()]).await?[0]) })
    }
    fn check_id<'a>(&'a self, id: &'a EventId) -> Job<'a, DatabaseEventStatus> {
        let id = *id;
        Box::pin(run(self.reader.clone(), move |c| {
            Ok(
                if c.prepare_cached(
                    "SELECT 1 FROM events WHERE id=? AND (expires IS NULL OR expires>unixepoch())",
                )?
                .exists([id.as_bytes()])?
                {
                    DatabaseEventStatus::Saved
                } else {
                    DatabaseEventStatus::NotExistent
                },
            )
        }))
    }
    fn event_by_id<'a>(&'a self, id: &'a EventId) -> Job<'a, Option<Event>> {
        Box::pin(async move { Ok(self.query(Filter::new().id(*id)).await?.pop_first()) })
    }
    fn count(&self, f: Filter) -> Job<'_, usize> {
        Box::pin(run(self.reader.clone(), move |c| {
            let (sql, args) = select(&f);
            c.query_row(
                &format!("SELECT count(*) FROM (SELECT row{sql})"),
                params_from_iter(args),
                |r| Ok(r.get::<_, i64>(0)? as usize),
            )
        }))
    }
    fn query(&self, f: Filter) -> Job<'_, BTreeSet<Event>> {
        Box::pin(run(self.reader.clone(), move |c| {
            let (sql, args) = select(&f);
            c.prepare_cached(&format!("SELECT json{sql}"))?
                .query_map(params_from_iter(args), |r| {
                    serde_json::from_str(&r.get::<_, String>(0)?).map_err(|e| {
                        rusqlite::Error::FromSqlConversionFailure(
                            0,
                            rusqlite::types::Type::Text,
                            Box::new(e),
                        )
                    })
                })?
                .collect()
        }))
    }
    fn negentropy_items(&self, f: Filter) -> Job<'_, Vec<(EventId, Timestamp)>> {
        Box::pin(run(self.reader.clone(), move |c| {
            let (sql, args) = select(&f);
            c.prepare_cached(&format!("SELECT id,ts{sql}"))?
                .query_map(params_from_iter(args), |r| {
                    Ok((
                        EventId::from_byte_array(r.get(0)?),
                        Timestamp::from(r.get::<_, i64>(1)? as u64),
                    ))
                })?
                .collect()
        }))
    }
    fn delete(&self, f: Filter) -> Job<'_, ()> {
        Box::pin(run(self.writer.clone(), move |c| {
            let (sql, args) = select(&f);
            c.execute(
                &format!("DELETE FROM events WHERE row IN (SELECT row{sql})"),
                params_from_iter(args),
            )?;
            Ok(())
        }))
    }
    fn wipe(&self) -> Job<'_, ()> {
        Box::pin(run(self.writer.clone(), |c| {
            c.execute_batch("BEGIN; DELETE FROM events; DELETE FROM deleted; COMMIT;")
        }))
    }
}

#[cfg(test)]
mod stats_tests {
    use super::*;

    #[test]
    fn only_discoverable_kinds_are_full_text_indexed() {
        for kind in [0, 21, 22, 30311, 34235, 34236] {
            assert!(is_searchable_kind(kind), "{kind}");
        }
        for kind in [1, 3, 5, 7, 1111, 1311, 10002, 30005] {
            assert!(!is_searchable_kind(kind), "{kind}");
        }
    }

    #[test]
    fn classify_kind_stats_groups_event_kinds() {
        let counts = [
            (21, 3),
            (34235, 10),
            (22, 4),
            (34236, 6),
            (30311, 2),
            (31337, 4),
            (34139, 3),
            (36787, 9),
            (0, 15),
            (1, 5),
            (1111, 8),
            (1311, 12),
            (7, 20),
            (3, 1),
            (10002, 4),
            (10020, 2),
        ];
        let s = classify_kind_stats(&counts);
        assert_eq!(s.video_events, 13);
        assert_eq!(s.short_events, 10);
        assert_eq!(s.live_events, 2);
        assert_eq!(s.audio_events, 16);
        assert_eq!(s.profile_events, 15);
        assert_eq!(s.comment_events, 25);
        assert_eq!(s.reaction_events, 20);
        assert_eq!(s.other_events, 7);
        assert_eq!(s.total_events, 108);
    }
}
