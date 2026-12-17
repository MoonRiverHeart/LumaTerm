// The live VT grid is bounded; persistence never depends on its scrollback.
// A single writer batches each frame. Independent SQLite readers use WAL
// snapshots so a full-text scan or export cannot hold up the writer.
mod catalog;
mod resume;
use crate::{
    config::Profile,
    terminal::{Line, Span},
};
use anyhow::{Context, Result};
pub use catalog::{Bucket, Summary};
use chrono::Local;
pub use resume::Resumed;
use rusqlite::{Connection, OpenFlags, params};
use std::{
    fs::{self, OpenOptions},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use winit::event_loop::EventLoopProxy;

pub const PAGE: usize = 200;
pub type Id = i64;
#[derive(Clone, Default)]
pub struct Query {
    pub session: Option<Id>,
    pub bucket: Option<Bucket>,
    pub text: String,
    pub levels: usize,
    pub regex: bool,
    pub from: String,
    pub to: String,
    pub headings: bool,
    pub cursor: Option<Id>,
    pub start: Option<Id>,
}
pub struct Item {
    pub id: Id,
    pub time: String,
    pub title: String,
    pub spans: Vec<Span>,
    pub tag: String,
    pub summary: Option<Box<Summary>>,
    pub heading: bool,
    pub kind: crate::rich::Kind,
}
#[derive(Default)]
pub struct Batch {
    pub raw: Vec<u8>,
    pub rows: Vec<Line>,
    pub tail: String,
    tail_spans: Vec<Span>,
}
enum Action {
    Add(Id, String, Bucket, String),
    Write(Id, Batch),
    Read(u64, Query),
    Export(Id, PathBuf, Destination, Option<Query>),
    Mark(Id, u64, usize, String),
    Clean(Vec<Id>, bool),
    Remove(Id),
    Snapshot(resume::Job),
    Stop,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Destination {
    Text,
    Raw,
    Filtered,
    Folder,
    Default,
    Code,
}
enum Response {
    Page(u64, Result<Vec<Item>>),
    Message(String),
    Error(String),
}
pub struct Recording {
    pub id: Id,
    sender: SyncSender<Action>,
    endpoint: [u8; 32],
    pub batch: Batch,
    tails: std::collections::BTreeMap<u32, (String, Vec<Span>)>,
}
impl Recording {
    pub fn tail(&mut self, lane: u32, text: String, spans: Vec<Span>) {
        self.tails.insert(lane, (text, spans));
        self.batch.tail.clear();
        self.batch.tail_spans.clear();
        for (&lane, (text, spans)) in &self.tails {
            if text.is_empty() {
                continue;
            }
            if !self.batch.tail.is_empty() {
                self.batch.tail.push('\n');
            }
            if lane != 1 {
                self.batch.tail.push_str(&format!("[T{lane}] "));
            }
            let offset = self.batch.tail.len();
            self.batch.tail.push_str(text);
            self.batch.tail_spans.extend(spans.iter().map(|s| Span {
                start: s.start + offset,
                end: s.end + offset,
                ..*s
            }));
        }
    }
    pub fn mark(&mut self, line: u64, flag: usize, note: String) {
        self.flush();
        let _ = self.sender.send(Action::Mark(self.id, line, flag, note));
    }
    pub fn flush(&mut self) {
        if self.batch.raw.is_empty() && self.batch.rows.is_empty() {
            return;
        }
        let data = std::mem::take(&mut self.batch);
        let _ = self.sender.send(Action::Write(self.id, data));
    }
}
impl Drop for Recording {
    fn drop(&mut self) {
        self.flush();
    }
}

// Keep navigation state only. Returning to a parent re-reads its current
// page, including sessions recorded or deleted while a detail was open.
struct Parent {
    query: Query,
    title: String,
    trail: Vec<Id>,
    scroll: usize,
    expanded: bool,
}

#[derive(Default)]
pub struct Archive {
    pub collapsed: std::collections::HashSet<String>,
    parents: Vec<Parent>,
    resume_scroll: Option<usize>,
    pub query: Query,
    pub rows: Vec<Item>,
    pub layout: crate::wrapping::Layout,
    pub scroll: usize,
    pub title: String,
    pub error: Option<String>,
    pub busy: bool,
    pub search: String,
    pub from: String,
    pub to: String,
    pub path: PathBuf,
    pub expanded: bool,
    pub actions: bool,
    usage_cache: Option<(std::time::Instant, u64)>,
    pub pattern: Option<regex::Regex>,
    pub next: Option<Id>,
    pub trail: Vec<Id>,
    pub detail: Option<usize>,
    pub detail_scroll: usize,
    generation: Arc<AtomicU64>,
    worker: Option<Worker>,
}
struct Worker {
    tx: SyncSender<Action>,
    rx: Receiver<Response>,
    handle: Option<JoinHandle<()>>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(Action::Stop);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
fn init(path: &Path, profiles: &[Profile]) -> Result<Connection> {
    let dir = path.parent().context("无法定位归档目录")?;
    fs::create_dir_all(dir)?;
    let mut open = OpenOptions::new();
    open.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    open.open(path)?;
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(3))?;
    db.execute_batch("PRAGMA journal_mode=WAL;
        PRAGMA foreign_keys=ON;
        PRAGMA synchronous=NORMAL;
        PRAGMA cache_size=-512;
        CREATE TABLE IF NOT EXISTS sessions(
            id INTEGER PRIMARY KEY, name TEXT NOT NULL, protocol TEXT NOT NULL,
            started TEXT NOT NULL, tail TEXT NOT NULL DEFAULT '', lines INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS output(
            id INTEGER PRIMARY KEY, session INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            time TEXT NOT NULL, heading INTEGER NOT NULL, level INTEGER NOT NULL, text TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS session_rows ON output(session,id);
        CREATE INDEX IF NOT EXISTS timeline ON output(session,id) WHERE heading=1;
        CREATE TABLE IF NOT EXISTS stream(
            id INTEGER PRIMARY KEY, session INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            bytes BLOB NOT NULL);
        CREATE INDEX IF NOT EXISTS session_chunks ON stream(session,id);")?;
    let mut db = db;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

    for (name, kind) in [
        ("seq", "INTEGER"),
        ("unit", "INTEGER"),
        ("lane", "INTEGER"),
        ("flag", "INTEGER"),
        ("note", "TEXT"),
        ("syntax", "TEXT"),
        ("spans", "BLOB"),
    ] {
        if !tx.column_exists(None, "output", name)? {
            tx.execute_batch(&format!("ALTER TABLE output ADD COLUMN {name} {kind}"))?;
        }
    }
    if !tx.column_exists(None, "sessions", "tail_spans")? {
        tx.execute_batch("ALTER TABLE sessions ADD COLUMN tail_spans BLOB")?;
    }
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS command_seq ON output(session,seq) WHERE heading=1",
    )?;
    catalog::migrate(&tx, profiles)?;
    resume::init(&tx)?;
    tx.commit()?;
    Ok(db)
}
// No payload for unstyled rows. Each sparse run is four little-endian
// u32s (start, end, foreground, background) and a bit field. Keep palette
// indices distinct from RGB so theme changes still apply on replay.
const RUN_BYTES: usize = 17;
fn color_code(color: vt100::Color) -> u32 {
    match color {
        vt100::Color::Default => 0,
        vt100::Color::Idx(i) => u32::from(i) + 1,
        vt100::Color::Rgb(r, g, b) => u32::from_be_bytes([1, r, g, b]),
    }
}
fn decode_color(code: u32) -> vt100::Color {
    match code.to_be_bytes() {
        [1, r, g, b] => vt100::Color::Rgb(r, g, b),
        _ if (1..=256).contains(&code) => vt100::Color::Idx((code - 1) as u8),
        _ => vt100::Color::Default,
    }
}
fn encode_spans(spans: &[Span]) -> Option<Vec<u8>> {
    if spans.is_empty() {
        return None;
    }
    let mut bytes = Vec::with_capacity(spans.len() * RUN_BYTES);
    for span in spans {
        for word in [
            span.start as u32,
            span.end as u32,
            color_code(span.fg),
            color_code(span.bg),
        ] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.push(
            span.bold as u8
                | (span.dim as u8) << 1
                | (span.italic as u8) << 2
                | (span.inverse as u8) << 3
                | (span.underline as u8) << 4,
        );
    }
    Some(bytes)
}
fn decode_spans(value: rusqlite::types::ValueRef<'_>, text: &str) -> Vec<Span> {
    let Ok(bytes) = value.as_blob() else {
        return Vec::new();
    };
    let (runs, remainder) = bytes.as_chunks::<RUN_BYTES>();
    if !remainder.is_empty() || runs.len() > text.len() {
        return Vec::new();
    }
    let mut spans = Vec::with_capacity(runs.len());
    let mut previous_end = 0;
    for run in runs {
        let word = |i: usize| u32::from_le_bytes(run[i..i + 4].try_into().unwrap());
        let (start, end) = (word(0) as usize, word(4) as usize);
        // A legacy or malformed style payload must never hide its plain text.
        if start < previous_end || start >= end || text.get(start..end).is_none() {
            return Vec::new();
        }
        let flags = run[16];
        spans.push(Span {
            start,
            end,
            fg: decode_color(word(8)),
            bg: decode_color(word(12)),
            bold: flags & 1 != 0,
            dim: flags & 2 != 0,
            italic: flags & 4 != 0,
            inverse: flags & 8 != 0,
            underline: flags & 16 != 0,
        });
        previous_end = end;
    }
    spans
}
fn store(db: &mut Connection, id: Id, batch: Batch) -> Result<()> {
    let tx = db.transaction()?;
    let mut insert = tx.prepare_cached(
        "INSERT INTO output(session,time,heading,level,text,seq,lane,syntax,spans,unit) VALUES(?,?,?,?,?,?,?,?,?,?)",
    )?;
    let count = batch.rows.len() as i64;
    for line in batch.rows {
        insert.execute(params![
            id,
            line.timestamp.as_ref(),
            line.heading,
            line.level as i64,
            line.text,
            line.id as i64,
            line.lane,
            match line.kind {
                crate::rich::Kind::Code => Some("code"),
                crate::rich::Kind::Add => Some("add"),
                crate::rich::Kind::Remove => Some("remove"),
                _ => None,
            },
            encode_spans(&line.spans),
            line.unit as i64,
        ])?;
    }
    drop(insert);
    if !batch.raw.is_empty() {
        tx.execute(
            "INSERT INTO stream(session,bytes) VALUES(?,?)",
            params![id, batch.raw],
        )?;
    }
    tx.execute(
        "UPDATE sessions SET tail=?,tail_spans=?,lines=lines+? WHERE id=?",
        params![batch.tail, encode_spans(&batch.tail_spans), count, id],
    )?;
    tx.commit()?;
    Ok(())
}
fn reader(path: &Path) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}
// Compile the expression once per cursor, on its own read connection.
// Legacy rows only stored HH:MM:SS, so use the session date for those.
fn install(db: &Connection, q: &Query) -> Result<()> {
    use rusqlite::functions::FunctionFlags;
    let time = crate::filters::Range::new(&q.from, &q.to)?;
    let regex = crate::filters::pattern(&q.text, q.regex)?;
    db.create_scalar_function(
        "matches_text",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        move |ctx| {
            Ok(regex
                .as_ref()
                .is_none_or(|re| ctx.get_raw(0).as_str().is_ok_and(|v| re.is_match(v))))
        },
    )?;
    db.create_scalar_function(
        "in_range",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        move |ctx| Ok(ctx.get_raw(0).as_str().is_ok_and(|v| time.accepts(v))),
    )?;
    Ok(())
}
fn predicate(q: &Query) -> String {
    let mut filter = String::new();
    if q.headings {
        filter += " AND heading=1";
    }
    if q.levels != 0 {
        filter += &format!(" AND heading=0 AND ({} & (1 << level)) != 0", q.levels);
    }
    if !q.from.is_empty() || !q.to.is_empty() {
        filter += " AND in_range(CASE WHEN length(time)=8 THEN (SELECT substr(started,1,10) FROM sessions WHERE id=?1)||' '||time ELSE time END)";
    }
    if !q.text.is_empty() {
        filter += " AND (matches_text(text) OR (note IS NOT NULL AND matches_text(note)))";
    }
    filter
}
fn page(db: &Connection, q: &Query) -> Result<Vec<Item>> {
    install(db, q)?;
    let limit = PAGE as i64 + 1;
    let mut items = Vec::new();
    if let Some(id) = q.session {
        let forward = q.start.is_some();
        let direction = if forward { "ASC" } else { "DESC" };
        let filter = predicate(q);
        // Seek to the extra row of the previous result. New writes cannot
        // shift a later page, and large page numbers cost no extra scans.
        let (low, high) = if forward {
            (q.cursor.or(q.start).unwrap_or(0), Id::MAX)
        } else {
            (0, q.cursor.unwrap_or(Id::MAX))
        };
        let sql = format!(
            "SELECT id,time,text,heading,level,lane,flag,note,syntax,spans FROM output
            WHERE session=?1 AND id BETWEEN ?2 AND ?3 {filter}
            ORDER BY id {direction} LIMIT ?4"
        );
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query(params![id, low, high, limit])?;
        while let Some(row) = rows.next()? {
            let heading = row.get::<_, bool>(3)?;
            let level = row.get::<_, i64>(4)? as usize;
            let time: String = row.get(1)?;
            let mut title: String = row.get(2)?;
            use crate::rich::Kind;
            let kind = match row.get::<_, Option<String>>(8)?.as_deref() {
                Some("code") => Kind::Code,
                Some("add") => Kind::Add,
                Some("remove") => Kind::Remove,
                _ => crate::rich::detect(&title),
            };
            let mut spans = decode_spans(row.get_ref(9)?, &title);
            if let Some(flag) = row.get::<_, Option<u32>>(6)?
                && flag != 0
            {
                let prefix = format!(
                    "{} {}  ·  ",
                    crate::timeline::symbol(flag as usize),
                    row.get::<_, String>(7)?
                );
                for span in &mut spans {
                    span.start += prefix.len();
                    span.end += prefix.len();
                }
                title.insert_str(0, &prefix);
            }
            let lane = row.get::<_, Option<u32>>(5)?.unwrap_or(1);
            let label = if heading {
                "命令"
            } else {
                crate::terminal::LEVELS.get(level).unwrap_or(&"INFO")
            };
            items.push(Item {
                kind,
                id: row.get(0)?,
                time: time
                    .get(5..)
                    .filter(|_| time.len() == 19)
                    .unwrap_or(&time)
                    .into(),
                title,
                summary: None,
                spans,
                heading,
                tag: if lane > 1 || heading {
                    format!("T{lane} {label}")
                } else {
                    label.to_string()
                },
            });
        }
        // Newest-first SQL lets a fresh view seek directly to the last page.
        // Keep the extra lookahead row at the end across the reversal.
        if !forward {
            let n = items.len().min(PAGE);
            items[..n].reverse();
            if q.cursor.is_none() && !q.headings && q.from.is_empty() && q.to.is_empty() {
                let (tail, spans) = db.query_row(
                    "SELECT tail,tail_spans FROM sessions WHERE id=?",
                    [id],
                    |row| {
                        let text = row.get::<_, String>(0)?;
                        let spans = decode_spans(row.get_ref(1)?, &text);
                        Ok((text, spans))
                    },
                )?;
                if !tail.is_empty()
                    && (q.levels == 0 || q.levels & (1 << crate::terminal::level(&tail)) != 0)
                    && crate::filters::pattern(&q.text, q.regex)?
                        .is_none_or(|re| re.is_match(&tail))
                {
                    items.insert(
                        n,
                        Item {
                            id: 0,
                            time: String::new(),
                            kind: crate::rich::detect(&tail),
                            title: tail,
                            summary: None,
                            spans,
                            tag: "末行".into(),
                            heading: false,
                        },
                    );
                }
            }
        }
    } else {
        return catalog::page(db, q);
    }
    Ok(items)
}
fn export(db: &Connection, id: Id, path: &Path, raw: bool, filter: Option<&Query>) -> Result<()> {
    let mut sql = String::from("SELECT text FROM output WHERE session=?1");
    if let Some(q) = filter {
        install(db, q)?;
        sql += &predicate(q);
    }
    sql += " ORDER BY id";
    let tx = db.unchecked_transaction()?;
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("无效导出路径")?)?;
    {
        let mut writer = BufWriter::new(tmp.as_file_mut());
        let sql = if raw {
            "SELECT bytes FROM stream WHERE session=? ORDER BY id"
        } else {
            &sql
        };
        let mut stmt = tx.prepare(sql)?;
        let mut rows = stmt.query([id])?;
        while let Some(row) = rows.next()? {
            if raw {
                writer.write_all(row.get_ref(0)?.as_blob()?)?;
            } else {
                writeln!(writer, "{}", row.get_ref(0)?.as_str()?)?;
            }
        }
        if !raw {
            let tail: String =
                tx.query_row("SELECT tail FROM sessions WHERE id=?", [id], |r| r.get(0))?;
            let include = match filter {
                None => true,
                Some(q) => {
                    !q.headings
                        && q.from.is_empty()
                        && q.to.is_empty()
                        && (q.levels == 0 || q.levels & (1 << crate::terminal::level(&tail)) != 0)
                        && crate::filters::pattern(&q.text, q.regex)?
                            .is_none_or(|re| re.is_match(&tail))
                }
            };
            if include {
                writer.write_all(tail.as_bytes())?;
            }
        }
        writer.flush()?;
    }
    tx.commit()?;
    tmp.persist(path)?;
    Ok(())
}
impl Archive {
    pub fn open(path: PathBuf, wake: Option<EventLoopProxy<()>>, profiles: &[Profile]) -> Self {
        let mut db = match init(&path, profiles) {
            Ok(db) => db,
            Err(e) => {
                return Self {
                    error: Some(format!("归档不可用 · {e}")),
                    ..Self::default()
                };
            }
        };
        let (tx, actions) = mpsc::sync_channel(8);
        let (responses, rx) = mpsc::channel();
        let send = move |result| {
            let _ = responses.send(result);
            if let Some(w) = &wake {
                let _ = w.send_event(());
            }
        };
        let generation = Arc::new(AtomicU64::new(0));
        let latest = generation.clone();
        let location = path.clone();
        let writer = move || {
            for action in actions {
                let result = match action {
                    Action::Stop => break,
                    Action::Snapshot(job) => {
                        job(&mut db);
                        Ok(())
                    }
                    Action::Add(id, title, bucket, time) => db
                        .execute(
                            "INSERT INTO sessions(id,name,protocol,started,profile_name,profile_group) VALUES(?,?,?,?,?,?)",
                            params![id, title, bucket.protocol, time, bucket.name, bucket.group],
                        )
                        .map(|_| ())
                        .map_err(Into::into),
                    Action::Write(id, batch) => store(&mut db, id, batch),
                    Action::Mark(id, seq, flag, note) => {
                        db.execute(
                            "UPDATE output SET flag=?1,note=?2 WHERE id=(
                                SELECT id FROM output WHERE session=?3 AND seq=?4 AND heading=1
                                UNION ALL SELECT id FROM output
                                WHERE session=?3 AND seq=?4 AND heading=0 AND (unit=seq OR unit=0) LIMIT 1
                            )",
                            params![flag as i64, note, id, seq as i64],
                        ).map(|_| ()).map_err(Into::into)
                    }
                    Action::Remove(id) => prune(&mut db, &path, Some(id), &[], true).map(|_| ()),
                    Action::Clean(keep, all) => {
                        prune(&mut db, &path, None, &keep, all)
                            .map(|n| send(Response::Message(format!("已清理 {n} 份归档"))))
                    }
                    Action::Read(g, q) => {
                        if latest.load(Ordering::Relaxed) != g {
                            continue;
                        }
                        let live = latest.clone();
                        let send = send.clone();
                        let path = path.clone();
                        thread::spawn(move || {
                            send(Response::Page(
                                g,
                                reader(&path).and_then(|mut db| {
                                    db.progress_handler(
                                        4096,
                                        Some(move || live.load(Ordering::Relaxed) != g),
                                    )?;
                                    page(&db, &q)
                                }),
                            ))
                        });
                        Ok(())
                    }
                    Action::Export(id, to, dest, filter) => {
                        let send = send.clone();
                        let path = path.clone();
                        if to == path
                            || to == path.with_extension("sqlite3-wal")
                            || to == path.with_extension("sqlite3-shm")
                        {
                            send(Response::Message("请选择其他位置".into()));
                            continue;
                        }
                        thread::spawn(move || {
                            let result = (|| -> Result<()> {
                                if matches!(dest, Destination::Default | Destination::Code | Destination::Folder) {
                                    fs::create_dir_all(to.parent().context("无效路径")?)?;
                                }
                                export(&reader(&path)?, id, &to, dest == Destination::Raw, filter.as_ref())?;
                                open_file(&to, dest)
                            })();
                            send(Response::Message(result.map_or_else(
                                |e| format!("导出失败 · {e}"),
                                |_| "已生成文件".into(),
                            )));
                        });
                        Ok(())
                    }
                };
                if let Err(e) = result {
                    send(Response::Error(format!("归档写入失败 · {e}")));
                }
            }
        };
        let handle = thread::spawn(writer);
        Self {
            generation,
            path: location,
            worker: Some(Worker {
                tx,
                rx,
                handle: Some(handle),
            }),
            ..Self::default()
        }
    }
    pub fn record_profile(&self, title: &str, profile: &Profile) -> Option<Recording> {
        let sender = self.worker.as_ref()?.tx.clone();
        let now = Local::now();
        let id = now.timestamp_nanos_opt()?;
        sender
            .send(Action::Add(
                id,
                title.to_owned(),
                Bucket::from(profile),
                now.format("%Y-%m-%d %H:%M:%S").to_string(),
            ))
            .ok()?;
        Some(Recording::new(id, sender, profile))
    }
    pub fn list(&mut self) {
        self.show(None, String::new(), false);
    }
    // The sidebar and direct links from a terminal start a fresh path.
    pub fn show(&mut self, id: Option<Id>, title: String, headings: bool) {
        self.parents.clear();
        self.enter(
            title,
            Query {
                session: id,
                headings,
                ..Query::default()
            },
        );
    }
    fn remember(&mut self) {
        self.parents.push(Parent {
            query: self.query.clone(),
            title: std::mem::take(&mut self.title),
            trail: std::mem::take(&mut self.trail),
            scroll: self.scroll,
            expanded: self.expanded,
        });
    }
    fn enter(&mut self, title: String, query: Query) {
        self.title = title;
        self.search = query.text.clone();
        self.from = query.from.clone();
        self.to = query.to.clone();
        self.expanded = false;
        self.actions = false;
        self.usage_cache = None;
        self.query = query;
        self.trail.clear();
        self.fetch();
    }
    pub fn open_bucket(&mut self, bucket: Bucket) {
        self.remember();
        let title = bucket.name.clone();
        let query = Query {
            bucket: Some(bucket),
            cursor: None,
            ..self.query.clone()
        };
        self.enter(title, query);
    }
    pub fn open_session(&mut self, id: Id, title: String) {
        self.remember();
        self.enter(
            title,
            Query {
                session: Some(id),
                ..Query::default()
            },
        );
    }
    pub fn up(&mut self) {
        if let Some(parent) = self.parents.pop() {
            self.enter(parent.title, parent.query);
            self.trail = parent.trail;
            self.expanded = parent.expanded;
            self.resume_scroll = Some(parent.scroll);
        } else {
            self.list();
        }
    }
    pub fn latest(&mut self) {
        let title = std::mem::take(&mut self.title);
        let query = Query {
            session: self.query.session,
            bucket: self.query.bucket.take(),
            ..Query::default()
        };
        self.enter(title, query);
    }
    pub fn reload(&mut self) {
        self.query.text = self.search.trim().into();
        self.query.from = self.from.trim().into();
        self.query.to = self.to.trim().into();
        self.query.cursor = None;
        self.trail.clear();
        self.fetch();
    }
    pub fn advance(&mut self) {
        if self.pending() {
            self.query.start = None;
            self.reload();
            return;
        }
        let Some(next) = self.next else {
            return;
        };
        let first = if self.query.session.is_some() && self.query.start.is_none() {
            self.rows.iter().rev().find(|r| r.id != 0)
        } else {
            self.rows.first()
        };
        if let Some(first) = first {
            self.trail.push(first.id);
            self.query.cursor = Some(next);
            self.fetch();
        }
    }
    pub fn back(&mut self) {
        if self.pending() {
            self.query.start = None;
            self.reload();
            return;
        }
        if !self.busy
            && let Some(previous) = self.trail.pop()
        {
            self.query.cursor = Some(previous);
            self.fetch();
        }
    }
    fn fetch(&mut self) {
        self.pattern =
            crate::filters::pattern(&self.query.text, self.query.regex).unwrap_or_default();
        self.detail = None;
        self.resume_scroll = None;
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.rows.clear();
        self.layout = Default::default();
        self.scroll = 0;
        self.next = None;
        self.busy = self.worker.as_ref().is_some_and(|w| {
            w.tx.send(Action::Read(generation, self.query.clone()))
                .is_ok()
        });
    }
    pub fn remove(&mut self, id: Id) {
        if let Some(w) = &self.worker {
            let _ = w.tx.send(Action::Remove(id));
        }
        if self.query.session == Some(id) {
            self.up();
        } else {
            self.list();
        }
    }
    pub fn pending(&self) -> bool {
        self.search.trim() != self.query.text
            || self.from.trim() != self.query.from
            || self.to.trim() != self.query.to
    }
    pub fn clean(&mut self, keep: Vec<Id>, all: bool) {
        if let Some(w) = &self.worker {
            let _ = w.tx.send(Action::Clean(keep, all));
        }
        self.list();
    }
    pub fn usage(&mut self) -> u64 {
        if let Some((at, size)) = self.usage_cache
            && at.elapsed() < Duration::from_secs(1)
        {
            return size;
        }
        let bytes = self.measure_usage();
        self.usage_cache = Some((std::time::Instant::now(), bytes));
        bytes
    }
    fn measure_usage(&self) -> u64 {
        if self.path.as_os_str().is_empty() {
            return 0;
        }
        let size = |p: &Path| p.metadata().map_or(0, |m| m.len());
        size(&self.path)
            + size(&self.path.with_extension("sqlite3-wal"))
            + size(&self.path.with_extension("sqlite3-shm"))
            + fs::read_dir(self.path.with_file_name("opened"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|f| size(&f.path()))
                .sum::<u64>()
    }
    pub fn export(&mut self, dest: Destination) {
        let Some(id) = self.query.session else {
            return;
        };
        if dest == Destination::Filtered && self.pending() {
            self.query.start = None;
            self.reload();
        }
        let path = if matches!(
            dest,
            Destination::Code | Destination::Default | Destination::Folder
        ) {
            opened(&self.path, id)
        } else {
            let Some(p) = rfd::FileDialog::new()
                .set_file_name(if dest == Destination::Raw {
                    "output.bin"
                } else {
                    "session.log"
                })
                .save_file()
            else {
                return;
            };
            p
        };
        if let Some(w) = &self.worker {
            let _ = w.tx.send(Action::Export(
                id,
                path,
                dest,
                (dest == Destination::Filtered).then(|| self.query.clone()),
            ));
        }
    }
    pub fn poll(&mut self) -> Option<String> {
        let w = self.worker.as_ref()?;
        while let Ok(response) = w.rx.try_recv() {
            match response {
                Response::Message(m) => return Some(m),
                Response::Error(e) => {
                    self.error = Some(e.clone());
                    return Some(e);
                }
                Response::Page(g, result) if g == self.generation.load(Ordering::Relaxed) => {
                    self.busy = false;
                    self.usage_cache = None;
                    match result {
                        Err(e) => return Some(e.to_string()),
                        Ok(mut rows) => {
                            if self.query.bucket.is_some()
                                && rows.is_empty()
                                && !self.trail.is_empty()
                            {
                                // Deleting the last session on an older page.
                                self.back();
                                return None;
                            }
                            if (self.query.session.is_some() || self.query.bucket.is_some())
                                && rows.len() > PAGE
                                && rows.last().is_some_and(|r| r.id != 0)
                            {
                                self.next = rows.pop().map(|row| row.id);
                            }
                            self.rows = rows;
                            self.layout = Default::default();
                            if let Some(scroll) = self.resume_scroll.take() {
                                self.scroll = scroll;
                            } else if self.query.session.is_some() && self.query.start.is_none() {
                                self.scroll = usize::MAX;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }
}

fn opened(path: &Path, id: Id) -> PathBuf {
    path.with_file_name("opened")
        .join(format!("LumaTerm-{id}.log"))
}
fn prune(
    db: &mut Connection,
    path: &Path,
    only: Option<Id>,
    keep: &[Id],
    all: bool,
) -> Result<usize> {
    let limit = if all {
        Id::MAX
    } else {
        (Local::now() - chrono::Duration::days(30))
            .timestamp_nanos_opt()
            .context("无效时间")?
    };
    let tx = db.transaction()?;
    let ids = tx
        .prepare("SELECT id FROM sessions WHERE id<?1 AND (?2 IS NULL OR id=?2)")?
        .query_map(params![limit, only], |row| row.get::<_, Id>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut count = 0;
    for id in ids {
        if keep.contains(&id) {
            continue;
        }
        match fs::remove_file(opened(path, id)) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        count += tx.execute("DELETE FROM sessions WHERE id=?", [id])?;
    }
    tx.commit()?;
    if count > 0 {
        db.execute_batch("VACUUM;PRAGMA wal_checkpoint(TRUNCATE);")?;
    }
    Ok(count)
}
fn open_file(path: &Path, dest: Destination) -> Result<()> {
    use std::process::{Command, Stdio};
    let mut cmd = match dest {
        Destination::Default | Destination::Folder => {
            #[cfg(target_os = "macos")]
            let op = "open";
            #[cfg(windows)]
            let op = "explorer.exe";
            #[cfg(not(any(target_os = "macos", windows)))]
            let op = "xdg-open";
            Command::new(op)
        }
        Destination::Code => {
            #[cfg(target_os = "macos")]
            let c = {
                let mut c = Command::new("open");
                c.args(["-a", "Visual Studio Code"]);
                c
            };
            #[cfg(windows)]
            let c = {
                let p = ["LOCALAPPDATA", "ProgramFiles"]
                    .into_iter()
                    .filter_map(std::env::var_os)
                    .flat_map(|dir| [PathBuf::from(&dir).join("Programs"), PathBuf::from(dir)])
                    .map(|dir| dir.join("Microsoft VS Code").join("Code.exe"))
                    .find(|p| p.is_file())
                    .unwrap_or_else(|| "Code.exe".into());
                Command::new(p)
            };
            #[cfg(not(any(windows, target_os = "macos")))]
            let c = Command::new("code");
            c
        }
        _ => return Ok(()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let arg = if dest == Destination::Folder {
        path.parent().context("路径无效")?
    } else {
        path
    };
    let mut child = cmd
        .arg(arg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("未找到可用的外部程序")?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Profile, terminal::Tab};
    #[test]
    fn styled_archive_and_multilane_tail_keep_offsets_and_plain_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("styles.sqlite3");
        let source = "\x1b[1;31m考试\x1b[0m OK\r\nplain\r\n\x1b[2;38;2;9;8;7m末";
        let id;
        {
            let store = Archive::open(path.clone(), None, &[]);
            let mut t = Tab::new(Profile::local());
            t.log.recording = store.record_profile(&t.title, &t.profile);
            id = t.log.recording.as_ref().unwrap().id;
            t.feed(source.as_bytes());
            t.log.recording.as_mut().unwrap().tail(
                2,
                "B".into(),
                vec![Span {
                    start: 0,
                    end: 1,
                    fg: vt100::Color::Idx(255),
                    ..Span::default()
                }],
            );
        }
        let db = init(&path, &[]).unwrap();
        let query = Query {
            session: Some(id),
            ..Query::default()
        };
        let rows = page(&db, &query).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].title, "考试 OK");
        assert_eq!(
            rows[0].spans,
            [Span {
                start: 0,
                end: 6,
                bold: true,
                fg: vt100::Color::Idx(1),
                ..Span::default()
            }]
        );
        assert!(rows[1].spans.is_empty());
        assert_eq!(rows[2].title, "末\n[T2] B");
        assert_eq!(
            rows[2].spans,
            [
                Span {
                    start: 0,
                    end: 3,
                    dim: true,
                    fg: vt100::Color::Rgb(9, 8, 7),
                    ..Span::default()
                },
                Span {
                    start: 9,
                    end: 10,
                    fg: vt100::Color::Idx(255),
                    ..Span::default()
                }
            ]
        );
        let raw = dir.path().join("raw.bin");
        export(&db, id, &raw, true, None).unwrap();
        assert_eq!(fs::read(&raw).unwrap(), source.as_bytes());
        let text = dir.path().join("out.txt");
        export(&db, id, &text, false, None).unwrap();
        assert_eq!(
            fs::read_to_string(text).unwrap(),
            "考试 OK\nplain\n末\n[T2] B"
        );
        db.execute("UPDATE output SET spans=x'0000' WHERE session=?", [id])
            .unwrap();
        assert!(page(&db, &query).unwrap()[0].spans.is_empty());
    }
    #[test]
    fn reopen_after_eviction_clear_and_disconnect() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.sqlite3");
        let id;
        let mut bytes: Vec<u8> = vec![];
        {
            let store = Archive::open(path.clone(), None, &[]);
            let mut tab = Tab::new(Profile::local());
            tab.log.recording = store.record_profile(&tab.title, &tab.profile);
            id = tab.log.recording.as_ref().unwrap().id;
            tab.log.command("first");
            for n in 0..6200 {
                let data = format!("line-{n:05}  中文\r\n");
                tab.feed(data.as_bytes());
                bytes.extend(data.as_bytes());
                if n % 500 == 0 {
                    tab.poll();
                }
            }
            assert_eq!(tab.log.rows.len(), 5000);
            tab.log.reset();
            tab.log.command("second");
            tab.feed(b"partial");
            bytes.extend(b"partial");
            drop(tab);
        }
        let db = reader(&path).unwrap();
        let mut query = Query {
            session: Some(id),
            text: "line-00005".into(),
            ..Default::default()
        };
        let found = page(&db, &query).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "line-00005  中文");
        query.text.clear();
        query.headings = true;
        let headings = page(&db, &query).unwrap();
        assert_eq!(headings.len(), 2);
        query.headings = false;
        query.start = Some(headings[0].id);
        let oldest = page(&db, &query).unwrap();
        assert_eq!(oldest[0].title, "first");
        assert_eq!(oldest.len(), PAGE + 1);
        query.start = None;
        let latest = page(&db, &query).unwrap();
        query.cursor = Some(latest.last().unwrap().id);
        let older = page(&db, &query).unwrap();
        assert_eq!(older[0].title, "line-05801  中文");
        let raw = dir.path().join("out.bin");
        export(&db, id, &raw, true, None).unwrap();
        assert_eq!(fs::read(&raw).unwrap(), bytes);
        let text = dir.path().join("out.txt");
        export(&db, id, &text, false, None).unwrap();
        let text = fs::read_to_string(text).unwrap();
        assert!(text.starts_with("first\nline-00000"));
        assert!(text.ends_with("second\npartial"));
    }

    #[test]
    fn seek_pages_do_not_shift_during_live_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sqlite3");
        let db = init(&path, &[]).unwrap();
        db.execute(
            "INSERT INTO sessions(id,name,protocol,started) VALUES(1,'test','local','')",
            [],
        )
        .unwrap();
        let append = |n: i64| {
            db.execute(
                "INSERT INTO output(session,time,heading,level,text) VALUES(1,'',0,0,?)",
                [format!("test {n}")],
            )
            .unwrap()
        };
        for n in 1..=500 {
            append(n);
        }
        let mut q = Query {
            session: Some(1),
            ..Query::default()
        };
        let first = page(&db, &q).unwrap();
        assert_eq!(first[0].id, 301);
        for n in 501..=545 {
            append(n);
        }
        q.cursor = Some(first[PAGE].id);
        let next = page(&db, &q).unwrap();
        assert_eq!(next[0].id, 101);
        assert_eq!(next[PAGE - 1].id, 300);
        q.cursor = Some(first[PAGE - 1].id);
        assert_eq!(page(&db, &q).unwrap()[0].id, 301);
        q.start = Some(40);
        q.cursor = None;
        let older = page(&db, &q).unwrap();
        assert_eq!(older[0].id, 40);
        q.cursor = Some(older[PAGE].id);
        assert_eq!(page(&db, &q).unwrap()[0].id, 240);
    }

    #[test]
    fn filters_export_marks_and_safe_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.sqlite3");
        let mut db = init(&path, &[]).unwrap();
        for id in [1, 2] {
            db.execute("INSERT INTO sessions(id,name,protocol,started) VALUES(?,'abc','local','2026-12-17 10:00:00')",[id]).unwrap();
        }
        let mut t = Tab::new(Profile::local());
        t.log.command("cat status");
        for row in ["WARN trying", "ERROR failure", "INFO ready", "ERROR late"] {
            t.log.record(row.into());
        }
        let mut batch = Batch::default();
        for (idx, mut line) in t.log.rows.into_iter().enumerate() {
            line.timestamp = format!("2026-12-17 10:0{idx}:00").into();
            batch.rows.push(line);
        }
        store(&mut db, 1, batch).unwrap();
        db.execute(
            "UPDATE output SET flag=1,note='启动' WHERE session=1 AND seq=1",
            [],
        )
        .unwrap();
        let mut q = Query {
            session: Some(1),
            levels: 6,
            regex: true,
            text: "^(warn|error|info)".into(),
            from: "2026-12-17 10:00".into(),
            to: "2026-12-17 10:03".into(),
            ..Default::default()
        };
        let rows = page(&db, &q).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "WARN trying");
        let result = dir.path().join("result.log");
        export(&db, 1, &result, false, Some(&q)).unwrap();
        assert_eq!(
            fs::read_to_string(result).unwrap(),
            "WARN trying\nERROR failure\n"
        );
        q.text = "[".into();
        assert!(page(&db, &q).is_err());
        q.levels = 0;
        q.text = "启动".into();
        assert!(page(&db, &q).unwrap()[0].title.contains("起点"));
        fs::create_dir_all(dir.path().join("opened")).unwrap();
        fs::write(opened(&path, 1), "sample").unwrap();
        assert_eq!(prune(&mut db, &path, None, &[2], true).unwrap(), 1);
        assert!(!opened(&path, 1).exists());
        assert_eq!(page(&db, &Query::default()).unwrap()[0].id, 2);
    }
    #[test]
    fn migration_does_not_rewrite_legacy_output() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.sqlite3");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE sessions(id INTEGER PRIMARY KEY,name TEXT,protocol TEXT,started TEXT,lines INTEGER,tail TEXT);
        CREATE TABLE output(id INTEGER PRIMARY KEY,session INTEGER,time TEXT,heading INTEGER,level INTEGER,text TEXT);
        INSERT INTO sessions VALUES(1,'system','local','2026-12-16 00:00:00',1,'');
        INSERT INTO output VALUES(23,1,'09:42:16',0,0,'host: kept');").unwrap();
        drop(db);
        drop(init(&path, &[]).unwrap());
        let db = init(&path, &[]).unwrap();
        let result = page(
            &db,
            &Query {
                session: Some(1),
                from: "2026-12-16".into(),
                to: "2026-12-16".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(result[0].id, 23);
        assert_eq!(result[0].title, "host: kept");
        assert!(result[0].spans.is_empty());
    }
}
