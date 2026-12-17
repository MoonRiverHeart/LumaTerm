//! One-shot checkpoints. Queue both operations on the existing writer so
//! a checkpoint cannot race a pending write, marker change, or deletion.
use super::{Action, Archive, Batch, Bucket, Id, Recording, decode_spans};
use crate::{
    config::Profile,
    rich::Kind,
    terminal::{LEVELS, Line},
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, Row, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        mpsc::{self, SyncSender},
    },
};

pub struct Resumed {
    pub recording: Recording,
    pub rows: Vec<Line>,
    pub last: u64,
    pub markers: BTreeMap<u64, (usize, String)>,
    pub screens: BTreeMap<u32, String>,
    pub query: String,
}

pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_snapshot(
            session INTEGER PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
            endpoint BLOB NOT NULL, search TEXT NOT NULL DEFAULT '');
        CREATE TABLE IF NOT EXISTS lane_snapshot(
            session INTEGER NOT NULL REFERENCES session_snapshot(session) ON DELETE CASCADE,
            lane INTEGER NOT NULL CHECK(lane>0), state TEXT NOT NULL,
            PRIMARY KEY(session,lane)) WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) type Job = Box<dyn FnOnce(&mut Connection) + Send>;

fn submit<T: Send + 'static>(
    tx: &SyncSender<Action>,
    task: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
) -> Result<T> {
    let (reply, rx) = mpsc::sync_channel(1);
    tx.send(Action::Snapshot(Box::new(move |db| {
        let _ = reply.send(task(db));
    })))
    .map_err(|_| anyhow::anyhow!("归档服务已关闭"))?;
    rx.recv()?
}

impl Recording {
    pub(super) fn new(id: Id, sender: SyncSender<Action>, profile: &Profile) -> Self {
        // Bind a snapshot to its original endpoint even when two connections
        // share a display name. No credential or private key path is needed.
        let mut endpoint = Sha256::new();
        endpoint.update(profile.endpoint());
        endpoint.update([0]);
        endpoint.update(&profile.username);
        Self {
            id,
            sender,
            endpoint: endpoint.finalize().into(),
            batch: Batch::default(),
            tails: BTreeMap::new(),
        }
    }

    pub fn save_screens(&mut self, query: String, screens: BTreeMap<u32, String>) -> Result<()> {
        self.flush();
        let (id, endpoint) = (self.id, self.endpoint);
        submit(&self.sender, move |db| {
            let tx = db.transaction()?;
            tx.execute("DELETE FROM session_snapshot WHERE session=?", [id])?;
            tx.execute(
                "INSERT INTO session_snapshot(session,endpoint,search) VALUES(?,?,?)",
                params![id, endpoint, query],
            )?;
            {
                let mut save =
                    tx.prepare("INSERT INTO lane_snapshot(session,lane,state) VALUES(?,?,?)")?;
                for (lane, state) in screens {
                    save.execute(params![id, lane, state])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }
}

impl Archive {
    pub fn resume(
        &self,
        id: Id,
        title: &str,
        profile: &Profile,
        min_seq: u64,
    ) -> Result<Option<Resumed>> {
        let Some(worker) = &self.worker else {
            return Ok(None);
        };
        let title = title.to_owned();
        let bucket = Bucket::from(profile);
        let recording = Recording::new(id, worker.tx.clone(), profile);
        submit(&worker.tx, move |db| {
            // Only a completed shutdown creates this row. Competing windows
            // cannot both consume a snapshot, and older archives stay read-only.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if !tx
                .prepare(
                    "SELECT 1 FROM session_snapshot p JOIN sessions s ON s.id=p.session
                WHERE s.id=? AND s.name=? AND s.profile_group=? AND s.profile_name=?
                AND s.protocol=? AND p.endpoint=?",
                )?
                .exists(params![
                    id,
                    title,
                    bucket.group,
                    bucket.name,
                    bucket.protocol,
                    recording.endpoint
                ])?
            {
                return Ok(None);
            }
            ensure!(min_seq < i64::MAX as u64, "无效的归档起始位置");
            let mut result = Resumed {
                query: tx.query_row(
                    "SELECT search FROM session_snapshot WHERE session=?",
                    [id],
                    |r| r.get(0),
                )?,
                recording,
                rows: Vec::new(),
                last: min_seq,
                markers: BTreeMap::new(),
                screens: BTreeMap::new(),
            };
            result.load_rows(&tx, min_seq)?;
            let mut stmt = tx.prepare("SELECT lane,state FROM lane_snapshot WHERE session=?")?;
            result.screens = stmt
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            drop(stmt);
            tx.execute("DELETE FROM session_snapshot WHERE session=?", [id])?;
            tx.commit()?;
            Ok(Some(result))
        })
    }
}

const FIELDS: &str = "seq,lane,time,heading,level,text,syntax,spans,flag,note,unit";

impl Resumed {
    fn load_rows(&mut self, db: &Connection, min_seq: u64) -> Result<()> {
        let id = self.recording.id;
        // Use session_rows, not an unbounded scan on seq. Sequence numbers
        // can have gaps when automatic archiving is temporarily disabled.
        let mut stmt = db.prepare(&format!(
            "SELECT {FIELDS} FROM output WHERE session=? ORDER BY id DESC LIMIT 5000"
        ))?;
        let mut rows = stmt.query([id])?;
        while let Some(row) = rows.next()? {
            let seq = u64::try_from(row.get::<_, i64>(0)?)?;
            if seq <= min_seq {
                break;
            }
            ensure!(
                seq < i64::MAX as u64 && self.rows.last().is_none_or(|r| seq < r.id),
                "归档行号异常"
            );
            self.last = self.last.max(seq);
            let line = self.line(row, seq)?;
            self.rows.push(line);
        }
        self.rows.reverse();
        // Journal pins the leading command while its output remains visible.
        // Reattach it across an eviction gap without exceeding the live cap.
        if self.rows.len() == 5000 {
            let unit = self.rows[1].unit;
            if unit > min_seq && unit < self.rows[0].id {
                // Check the partial command_seq index first. Only the
                // display-only group needs a fallback to an output row.
                let mut command = db.prepare(&format!(
                    "SELECT {FIELDS} FROM output
                    WHERE session=?1 AND seq=?2 AND heading=1
                    UNION ALL SELECT {FIELDS} FROM output
                    WHERE session=?1 AND seq=?2 AND heading=0 AND unit=seq LIMIT 1"
                ))?;
                let mut found = command.query(params![id, unit as i64])?;
                if let Some(row) = found.next()? {
                    self.markers.remove(&self.rows[0].id);
                    self.rows[0] = self.line(row, unit)?;
                }
            }
        }
        self.rows.shrink_to_fit();
        Ok(())
    }
    fn line(&mut self, row: &Row<'_>, id: u64) -> Result<Line> {
        let lane = row.get::<_, u32>(1)?;
        let time = row.get_ref(2)?.as_str()?;
        let heading = row.get::<_, bool>(3)?;
        let level = usize::try_from(row.get::<_, i64>(4)?)?;
        let text = row.get::<_, String>(5)?;
        let unit = u64::try_from(row.get::<_, i64>(10)?)?;
        ensure!(
            lane != 0 && level < LEVELS.len() && time.is_ascii() && time.len() == 19 && unit <= id,
            "归档行数据异常"
        );
        let timestamp = self
            .rows
            .last()
            .filter(|r| r.timestamp.as_ref() == time)
            .map_or_else(|| Arc::from(time), |r| r.timestamp.clone());
        if (heading || unit == id || unit == 0)
            && let Some(flag @ (1 | 2)) = row.get::<_, Option<u32>>(8)?
        {
            self.markers.insert(
                id,
                (
                    flag as usize,
                    row.get::<_, Option<String>>(9)?.unwrap_or_default(),
                ),
            );
        }
        let kind = if heading {
            Kind::Plain
        } else {
            match row.get_ref(6)?.as_str().ok() {
                Some("code") => Kind::Code,
                Some("add") => Kind::Add,
                Some("remove") => Kind::Remove,
                _ => crate::rich::detect(&text),
            }
        };
        Ok(Line {
            id,
            unit,
            timestamp,
            lane,
            level,
            heading,
            kind,
            spans: decode_spans(row.get_ref(7)?, &text),
            text,
        })
    }
}

#[cfg(test)]
mod tests;
