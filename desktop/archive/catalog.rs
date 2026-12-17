//! Archive identity is a snapshot, distinct from the tab title. The catalog
//! never combines output rows and does not need to scan the stream table.
use super::{Id, Item, PAGE, Query};
use crate::config::{Profile, Protocol};
use anyhow::Result;
use rusqlite::{Connection, params};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bucket {
    pub group: String,
    pub name: String,
    pub protocol: String,
}

pub struct Summary {
    pub bucket: Bucket,
    pub sessions: usize,
    pub lines: u64,
}

fn group_of(profile: &Profile) -> &str {
    if profile.protocol == Protocol::Local {
        "本地"
    } else if profile.group.trim().is_empty() {
        ""
    } else {
        &profile.group
    }
}

impl From<&Profile> for Bucket {
    fn from(profile: &Profile) -> Self {
        Self {
            group: group_of(profile).to_owned(),
            name: profile.name.clone(),
            protocol: profile.protocol.label().to_owned(),
        }
    }
}

// Earlier builds only persisted the visible title. Don't strip a suffix that
// could be part of a real connection name, or guess between groups.
type Profiles<'a> = HashMap<(&'a str, &'a str), Option<&'a str>>;

fn concurrent_base(title: &str) -> Option<&str> {
    let (base, ordinal) = title.rsplit_once(" · ")?;
    (!base.is_empty()
        && !ordinal.starts_with('0')
        && ordinal.bytes().all(|c| c.is_ascii_digit())
        && ordinal.parse::<usize>().is_ok_and(|n| n >= 2))
    .then_some(base)
}

fn legacy_key<'a>(profiles: &Profiles<'a>, title: &'a str, protocol: &str) -> (&'a str, &'a str) {
    if protocol == Protocol::Local.label() {
        return (
            "本地",
            concurrent_base(title)
                .filter(|base| *base == "本地终端")
                .unwrap_or(title),
        );
    }
    let exact = profiles.get(&(protocol, title));
    let concurrent = concurrent_base(title)
        .and_then(|base| profiles.get(&(protocol, base)).map(|group| (base, group)));
    match (exact, concurrent) {
        (Some(Some(group)), None) => (group, title),
        (None, Some((base, Some(group)))) => (group, base),
        _ => ("", title),
    }
}

// Keep original protocol strings and tab names intact for older readers.
const PROTOCOL: &str = "CASE lower(protocol)
    WHEN 'local' THEN '本地' WHEN 'ssh' THEN 'SSH'
    WHEN 'ssh/sftp' THEN 'SSH' WHEN 'telnet' THEN 'Telnet' ELSE protocol END";
const KEY: &str = "profile_group, coalesce(profile_name, name)";

pub(super) fn migrate(db: &Connection, saved: &[Profile]) -> Result<()> {
    if !db.column_exists(None, "sessions", "profile_name")? {
        db.execute_batch("ALTER TABLE sessions ADD COLUMN profile_name TEXT")?;
    }
    if !db.column_exists(None, "sessions", "profile_group")? {
        db.execute_batch("ALTER TABLE sessions ADD COLUMN profile_group TEXT NOT NULL DEFAULT ''")?;
    }
    // The sparse index remains empty unless an older executable creates
    // more records. A normal startup avoids rereading archived sessions.
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS unmapped_sessions ON sessions(id) WHERE profile_name IS NULL",
    )?;
    backfill(db, saved)?;
    db.execute_batch(&format!(
        "CREATE INDEX IF NOT EXISTS session_buckets
        ON sessions({KEY}, {PROTOCOL}, id DESC)"
    ))?;
    Ok(())
}

fn backfill(db: &Connection, saved: &[Profile]) -> Result<()> {
    let mut rows = db.prepare(&format!(
        "SELECT id, name, {PROTOCOL} FROM sessions WHERE profile_name IS NULL LIMIT 256"
    ))?;
    if !rows.exists([])? {
        return Ok(());
    }
    let mut update =
        db.prepare("UPDATE sessions SET profile_group=?1,profile_name=?2 WHERE id=?3")?;
    let mut profiles = Profiles::new();
    for profile in saved {
        let group = group_of(profile);
        profiles
            .entry((profile.protocol.label(), &profile.name))
            .and_modify(|current| {
                if *current != Some(group) {
                    *current = None;
                }
            })
            .or_insert(Some(group));
    }
    loop {
        let batch = rows
            .query_map([], |row| {
                Ok((
                    row.get::<_, Id>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if batch.is_empty() {
            break;
        }
        for (id, title, protocol) in batch {
            let (group, name) = legacy_key(&profiles, &title, &protocol);
            update.execute(params![group, name, id])?;
        }
    }
    Ok(())
}

pub(super) fn page(db: &Connection, q: &Query) -> Result<Vec<Item>> {
    let mut filter = String::new();
    if !q.from.is_empty() || !q.to.is_empty() {
        filter.push_str(" AND in_range(started)");
    }
    if !q.text.is_empty() {
        filter.push_str(
            " AND (matches_text(coalesce(nullif(profile_group,''),'未分组'))
            OR matches_text(coalesce(profile_name,name)) OR matches_text(name)
            OR matches_text(protocol) OR matches_text(started)
            OR matches_text(profile_group||' '||coalesce(profile_name,name))
            OR matches_text(name||' '||protocol||' '||started))",
        );
    }
    let mut items = Vec::new();
    if let Some(bucket) = &q.bucket {
        let mut stmt = db.prepare(&format!(
            "SELECT id, started, name, coalesce(lines,0) FROM sessions
            WHERE profile_group=?1 AND coalesce(profile_name,name)=?2 AND {PROTOCOL}=?3
              AND id<=?4 {filter} ORDER BY id DESC LIMIT ?5"
        ))?;
        let mut rows = stmt.query(params![
            bucket.group,
            bucket.name,
            bucket.protocol,
            q.cursor.unwrap_or(Id::MAX),
            PAGE as i64 + 1
        ])?;
        while let Some(row) = rows.next()? {
            items.push(Item {
                id: row.get(0)?,
                time: row.get(1)?,
                title: row.get(2)?,
                tag: format!("{}  ·  {} 行", bucket.protocol, row.get::<_, i64>(3)?),
                summary: None,
                spans: Vec::new(),
                heading: false,
                kind: crate::rich::Kind::Plain,
            });
        }
    } else {
        // Aggregate before loading any rows into Rust. The two group keys in
        // ORDER BY keep case variants together but distinct in the UI.
        let mut stmt = db.prepare(&format!(
            "SELECT {KEY}, {PROTOCOL}, count(*), coalesce(sum(lines),0),
                max(started) AS latest, max(id) AS newest
            FROM sessions WHERE 1 {filter}
            GROUP BY {KEY}, {PROTOCOL}
            ORDER BY profile_group='', profile_group COLLATE NOCASE, profile_group,
                latest DESC, newest DESC"
        ))?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let bucket = Bucket {
                group: row.get(0)?,
                name: row.get(1)?,
                protocol: row.get(2)?,
            };
            let sessions = usize::try_from(row.get::<_, i64>(3)?)?;
            let lines = u64::try_from(row.get::<_, i64>(4)?)?;
            items.push(Item {
                id: row.get(6)?,
                time: row.get(5)?,
                title: bucket.name.clone(),
                tag: format!("{}  ·  {sessions} 次  ·  {lines} 行", bucket.protocol),
                summary: Some(Box::new(Summary {
                    bucket,
                    sessions,
                    lines,
                })),
                spans: Vec::new(),
                heading: false,
                kind: crate::rich::Kind::Plain,
            });
        }
    }
    Ok(items)
}

#[cfg(test)]
mod tests;
