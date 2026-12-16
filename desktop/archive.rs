// The live VT grid is bounded; persistence never depends on its scrollback.
// A single writer batches each frame. Independent SQLite readers use WAL
// snapshots so a full-text scan or export cannot hold up the writer.
use crate::{config::Protocol, terminal::Line};
use anyhow::{Context, Result};
use chrono::Local;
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
    pub text: String,
    pub headings: bool,
    pub cursor: Option<Id>,
    pub start: Option<Id>,
}
pub struct Item {
    pub id: Id,
    pub time: String,
    pub title: String,
    pub tag: String,
    pub heading: bool,
}
#[derive(Default)]
pub struct Batch {
    pub raw: Vec<u8>,
    pub rows: Vec<Line>,
    pub tail: String,
}
enum Action {
    Add(Id, String, String, String),
    Write(Id, Batch),
    Read(u64, Query),
    Export(Id, PathBuf, bool),
    Remove(Id),
    Stop,
}
enum Response {
    Page(u64, Result<Vec<Item>>),
    Message(String),
    Error(String),
}
pub struct Recording {
    pub id: Id,
    sender: SyncSender<Action>,
    pub batch: Batch,
}
impl Recording {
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

#[derive(Default)]
pub struct Archive {
    pub query: Query,
    pub rows: Vec<Item>,
    pub scroll: usize,
    pub title: String,
    pub error: Option<String>,
    pub busy: bool,
    pub search: String,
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
fn init(path: &Path) -> Result<Connection> {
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
    Ok(db)
}
fn store(db: &mut Connection, id: Id, batch: Batch) -> Result<()> {
    let tx = db.transaction()?;
    let mut insert =
        tx.prepare_cached("INSERT INTO output(session,time,heading,level,text) VALUES(?,?,?,?,?)")?;
    let count = batch.rows.len() as i64;
    for line in batch.rows {
        insert.execute(params![
            id,
            line.time,
            line.heading,
            line.level as i64,
            line.text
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
        "UPDATE sessions SET tail=?,lines=lines+? WHERE id=?",
        params![batch.tail, count, id],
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
fn page(db: &Connection, q: &Query) -> Result<Vec<Item>> {
    let limit = PAGE as i64 + 1;
    let mut items = Vec::new();
    if let Some(id) = q.session {
        let forward = q.start.is_some();
        let direction = if forward { "ASC" } else { "DESC" };
        let filter = if q.headings { "AND heading=1" } else { "" };
        // Seek to the extra row of the previous result. New writes cannot
        // shift a later page, and large page numbers cost no extra scans.
        let (low, high) = if forward {
            (q.cursor.or(q.start).unwrap_or(0), Id::MAX)
        } else {
            (0, q.cursor.unwrap_or(Id::MAX))
        };
        let sql = format!(
            "SELECT id,time,text,heading,level FROM output
            WHERE session=?1 AND id BETWEEN ?2 AND ?3 {filter}
            AND (?4='' OR instr(lower(text),lower(?4))>0) ORDER BY id {direction} LIMIT ?5"
        );
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query(params![id, low, high, q.text, limit])?;
        while let Some(row) = rows.next()? {
            let heading = row.get::<_, bool>(3)?;
            let level = row.get::<_, i64>(4)? as usize;
            items.push(Item {
                id: row.get(0)?,
                time: row.get(1)?,
                title: row.get(2)?,
                heading,
                tag: if heading {
                    "命令"
                } else {
                    crate::terminal::LEVELS.get(level).unwrap_or(&"INFO")
                }
                .to_string(),
            });
        }
        // Newest-first SQL lets a fresh view seek directly to the last page.
        // Keep the extra lookahead row at the end across the reversal.
        if !forward {
            let n = items.len().min(PAGE);
            items[..n].reverse();
            if q.cursor.is_none() && !q.headings {
                let tail = db.query_row("SELECT tail FROM sessions WHERE id=?", [id], |row| {
                    row.get::<_, String>(0)
                })?;
                if !tail.is_empty() && tail.to_lowercase().contains(&q.text.to_lowercase()) {
                    items.insert(
                        n,
                        Item {
                            id: 0,
                            time: String::new(),
                            title: tail,
                            tag: "末行".into(),
                            heading: false,
                        },
                    );
                }
            }
        }
    } else {
        let mut stmt = db.prepare(
            "SELECT id,started,name,protocol,lines FROM sessions
            WHERE id<=?3 AND (?1='' OR instr(lower(name||' '||protocol||' '||started),lower(?1))>0)
            ORDER BY id DESC LIMIT ?2",
        )?;
        let mut rows = stmt.query(params![q.text, limit, q.cursor.unwrap_or(Id::MAX)])?;
        while let Some(r) = rows.next()? {
            items.push(Item {
                id: r.get(0)?,
                time: r.get(1)?,
                title: r.get(2)?,
                heading: false,
                tag: format!("{}  ·  {} 行", r.get::<_, String>(3)?, r.get::<_, i64>(4)?),
            });
        }
    }
    Ok(items)
}
fn export(db: &Connection, id: Id, path: &Path, raw: bool) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("无效导出路径")?)?;
    {
        let mut writer = BufWriter::new(tmp.as_file_mut());
        let sql = if raw {
            "SELECT bytes FROM stream WHERE session=? ORDER BY id"
        } else {
            "SELECT text FROM output WHERE session=? ORDER BY id"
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
            writer.write_all(tail.as_bytes())?;
        }
        writer.flush()?;
    }
    tx.commit()?;
    tmp.persist(path)?;
    Ok(())
}
impl Archive {
    pub fn open(path: PathBuf, wake: Option<EventLoopProxy<()>>) -> Self {
        let mut db = match init(&path) {
            Ok(db) => db,
            Err(e) => {
                return Self {
                    error: Some(format!("归档不可用 · {e}")),
                    ..Self::default()
                };
            }
        };
        let (tx, actions) = mpsc::sync_channel(16);
        let (responses, rx) = mpsc::channel();
        let send = move |result| {
            let _ = responses.send(result);
            if let Some(w) = &wake {
                let _ = w.send_event(());
            }
        };
        let generation = Arc::new(AtomicU64::new(0));
        let latest = generation.clone();
        let handle = thread::spawn(move || {
            for action in actions {
                let result = match action {
                    Action::Stop => break,
                    Action::Add(id, name, protocol, time) => db
                        .execute(
                            "INSERT INTO sessions(id,name,protocol,started) VALUES(?,?,?,?)",
                            params![id, name, protocol, time],
                        )
                        .map(|_| ())
                        .map_err(Into::into),
                    Action::Write(id, batch) => store(&mut db, id, batch),
                    Action::Remove(id) => db
                        .execute("DELETE FROM sessions WHERE id=?", [id])
                        .map(|_| ())
                        .map_err(Into::into),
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
                    Action::Export(id, to, raw) => {
                        let send = send.clone();
                        let path = path.clone();
                        if to == path {
                            send(Response::Message("请选择其他位置".into()));
                            continue;
                        }
                        thread::spawn(move || {
                            let result = reader(&path).and_then(|db| export(&db, id, &to, raw));
                            send(Response::Message(result.map_or_else(
                                |e| format!("导出失败 · {e}"),
                                |_| "已导出完整会话".into(),
                            )));
                        });
                        Ok(())
                    }
                };
                if let Err(e) = result {
                    send(Response::Error(format!("归档写入失败 · {e}")));
                }
            }
        });
        Self {
            generation,
            worker: Some(Worker {
                tx,
                rx,
                handle: Some(handle),
            }),
            ..Self::default()
        }
    }
    pub fn record(&self, title: &str, protocol: Protocol) -> Option<Recording> {
        let sender = self.worker.as_ref()?.tx.clone();
        let now = Local::now();
        let id = now.timestamp_nanos_opt()?;
        sender
            .send(Action::Add(
                id,
                title.to_owned(),
                protocol.label().into(),
                now.format("%Y-%m-%d %H:%M:%S").to_string(),
            ))
            .ok()?;
        Some(Recording {
            id,
            sender,
            batch: Batch::default(),
        })
    }
    pub fn list(&mut self) {
        self.show(None, String::new(), false);
    }
    pub fn show(&mut self, id: Option<Id>, title: String, headings: bool) {
        self.title = title;
        self.search.clear();
        self.query = Query {
            session: id,
            headings,
            ..Query::default()
        };
        self.reload();
    }
    pub fn reload(&mut self) {
        self.query.text = self.search.trim().into();
        self.query.cursor = None;
        self.trail.clear();
        self.fetch();
    }
    pub fn advance(&mut self) {
        if self.search.trim() != self.query.text {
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
        if self.search.trim() != self.query.text {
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
        self.detail = None;
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.rows.clear();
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
        self.list();
    }
    pub fn export(&self, raw: bool) {
        if let (Some(id), Some(w)) = (self.query.session, &self.worker)
            && let Some(path) = rfd::FileDialog::new()
                .set_file_name(if raw { "output.bin" } else { "session.txt" })
                .save_file()
        {
            let _ = w.tx.send(Action::Export(id, path, raw));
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
                    match result {
                        Err(e) => return Some(e.to_string()),
                        Ok(mut rows) => {
                            if rows.last().is_some_and(|r| r.id != 0) && rows.len() > PAGE {
                                self.next = rows.pop().map(|row| row.id);
                            }
                            self.rows = rows;
                            if self.query.session.is_some() && self.query.start.is_none() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Profile, terminal::Tab};
    #[test]
    fn reopen_after_eviction_clear_and_disconnect() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.sqlite3");
        let id;
        let mut bytes: Vec<u8> = vec![];
        {
            let store = Archive::open(path.clone(), None);
            let mut tab = Tab::new(Profile::local());
            tab.log.recording = store.record(&tab.title, tab.profile.protocol);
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
            tab.disconnect();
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
        export(&db, id, &raw, true).unwrap();
        assert_eq!(fs::read(&raw).unwrap(), bytes);
        let text = dir.path().join("out.txt");
        export(&db, id, &text, false).unwrap();
        let text = fs::read_to_string(text).unwrap();
        assert!(text.starts_with("first\nline-00000"));
        assert!(text.ends_with("second\npartial"));
    }

    #[test]
    fn seek_pages_do_not_shift_during_live_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sqlite3");
        let db = init(&path).unwrap();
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
}
