use super::*;
use crate::archive::{Archive, init, page};
use std::time::{Duration, Instant};

fn profile(name: &str, group: &str, protocol: Protocol) -> Profile {
    Profile {
        name: name.into(),
        group: group.into(),
        protocol,
        ..Profile::default()
    }
}

fn loaded(a: &mut Archive) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while a.busy {
        assert!(Instant::now() < deadline, "archive query timed out");
        assert_eq!(a.poll(), None);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(a.error.is_none(), "{:?}", a.error);
}

fn summary(row: &Item) -> &Summary {
    row.summary.as_deref().unwrap()
}

// More distinct connections than a page, and more sessions for one
// connection than a page. Neither may be truncated in the catalog.
fn seed(db: &mut Connection) {
    let tx = db.transaction().unwrap();
    {
        let mut add = tx
            .prepare(
                "INSERT INTO sessions
            (name,protocol,started,lines,profile_name,profile_group) VALUES(?1,?2,?3,?4,?5,?6)",
            )
            .unwrap();
        for i in 0..=PAGE {
            let name = format!("client {i}");
            add.execute(params![name, "SSH", "2026-12-17 13:00:00", 1, name, "Beta"])
                .unwrap();
        }
        for i in 0..=PAGE {
            let (title, time) = if i == 0 {
                ("gateway · 2", "2026-12-16 11:59:59")
            } else {
                ("gateway", "2026-12-17 12:00:00")
            };
            add.execute(params![title, "SSH", time, 3, "gateway", "Alpha"])
                .unwrap();
        }
        add.execute(params![
            "gateway",
            "Telnet",
            "2026-12-17 12:00:01",
            3,
            "gateway",
            "Alpha"
        ])
        .unwrap();
        add.execute(params![
            "gateway",
            "SSH",
            "2026-12-17 12:00:02",
            4,
            "gateway",
            ""
        ])
        .unwrap();
    }
    tx.commit().unwrap();
}

#[test]
fn summaries_use_every_page_and_filter_before_counting() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = init(&dir.path().join("index.sqlite3"), &[]).unwrap();
    seed(&mut db);
    let mut q = Query::default();
    let all = page(&db, &q).unwrap();
    assert_eq!(all.len(), PAGE + 4);
    assert_eq!(summary(&all[0]).bucket.protocol, "Telnet");
    let gateway = summary(&all[1]);
    assert_eq!(gateway.bucket.group, "Alpha");
    assert_eq!(gateway.bucket.protocol, "SSH");
    assert_eq!(gateway.sessions, PAGE + 1);
    assert_eq!(gateway.lines, 3 * (PAGE + 1) as u64);
    assert_eq!(all[1].time, "2026-12-17 12:00:00");
    assert_eq!(summary(&all[2]).bucket.group, "Beta");
    assert!(summary(all.last().unwrap()).bucket.group.is_empty());
    q.text = "未分组".into();
    assert_eq!(page(&db, &q).unwrap().len(), 1);
    q.text = "alpha gateway".into();
    q.from = "12:00".into();
    q.to = "12:00:00".into();
    let filtered = page(&db, &q).unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(summary(&filtered[0]).sessions, PAGE);
    q.from.clear();
    q.to.clear();
    q.text = "^gateway · [2-9]$".into();
    q.regex = true;
    let filtered = page(&db, &q).unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(summary(&filtered[0]).sessions, 1);
    assert_eq!(summary(&filtered[0]).lines, 3);
    assert_eq!(filtered[0].time, "2026-12-16 11:59:59");
    q.bucket = Some(gateway.bucket.clone());
    let filtered = page(&db, &q).unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].title, "gateway · 2");
    assert!(filtered[0].summary.is_none());
    q.text = "[".into();
    assert!(page(&db, &q).is_err());
}

#[test]
fn return_restores_filter_page_and_scroll_and_delete_stays_in_bucket() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nav.sqlite3");
    seed(&mut init(&path, &[]).unwrap());
    let mut a = Archive::open(path, None, &[]);
    a.list();
    loaded(&mut a);
    assert_eq!(a.rows.len(), PAGE + 4);
    assert_eq!(a.next, None);
    a.search = "^(gateway|client)".into();
    a.query.regex = true;
    a.from = "2026-12-16".into();
    a.expanded = true;
    a.reload();
    loaded(&mut a);
    a.scroll = 11;
    let bucket = summary(&a.rows[1]).bucket.clone();
    a.open_bucket(bucket.clone());
    loaded(&mut a);
    assert_eq!(a.rows.len(), PAGE);
    assert_eq!(a.query.from, "2026-12-16");
    a.scroll = 42;
    a.open_session(a.rows[0].id, a.rows[0].title.clone());
    loaded(&mut a);
    assert!(a.search.is_empty());
    a.up();
    loaded(&mut a);
    assert_eq!(a.scroll, 42);
    a.advance();
    loaded(&mut a);
    assert_eq!(a.rows.len(), 1);
    let id = a.rows[0].id;
    let title = a.rows[0].title.clone();
    a.open_session(id, title.clone());
    a.latest();
    loaded(&mut a);
    a.up();
    loaded(&mut a);
    assert_eq!(a.rows[0].id, id);
    assert_eq!(a.trail.len(), 1);
    a.open_session(id, title);
    a.remove(id);
    loaded(&mut a);
    assert_eq!(a.query.bucket.as_ref(), Some(&bucket));
    assert!(a.trail.is_empty());
    assert_eq!(a.rows.len(), PAGE);
    assert!(a.next.is_none());
    a.up();
    loaded(&mut a);
    assert!(a.expanded && a.query.regex);
    assert_eq!(a.from, "2026-12-16");
    assert_eq!(a.search, "^(gateway|client)");
    assert_eq!(a.scroll, 11);
    assert_eq!(summary(&a.rows[1]).sessions, PAGE);
    a.show(Some(a.rows[1].id), "direct".into(), false);
    a.up();
    loaded(&mut a);
    assert!(a.query.bucket.is_none() && a.query.session.is_none());
}

#[test]
fn migration_uses_only_unambiguous_profile_matches_and_keeps_original_titles() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE sessions (id INTEGER PRIMARY KEY, name TEXT, protocol TEXT,
            started TEXT, tail TEXT DEFAULT '', lines INTEGER DEFAULT 1);
        INSERT INTO sessions(name,protocol,started) VALUES
            ('node','SSH','10:00'), ('node · 2','SSH/SFTP','10:01'),
            ('node · 02','SSH','10:02'), ('node · 3','SSH','10:03'),
            ('shared','SSH','10:04'), ('shared','Telnet','10:05'),
            ('本地终端','本地','10:06'), ('本地终端 · 2','local','10:07'),
            ('本地终端','SSH','10:08'), ('unknown · 2','SSH','10:09');",
    )
    .unwrap();
    drop(db);
    let saved = [
        profile("node", "production", Protocol::Ssh),
        profile("node · 3", "test", Protocol::Ssh),
        profile("shared", "production", Protocol::Ssh),
        profile("shared", "test", Protocol::Ssh),
        profile("shared", "devices", Protocol::Telnet),
        profile("本地终端", "本地", Protocol::Ssh),
    ];
    drop(init(&path, &saved).unwrap());
    let db = init(&path, &[profile("node", "changed", Protocol::Ssh)]).unwrap();
    let rows = page(&db, &Query::default()).unwrap();
    assert_eq!(rows.len(), 8);
    for title in ["unknown · 2", "shared", "node · 3", "node · 02"] {
        assert!(
            rows.iter()
                .any(|r| summary(r).bucket.group.is_empty() && r.title == title)
        );
    }
    let find = |profile: &Profile| {
        rows.iter()
            .find(|r| summary(r).bucket == Bucket::from(profile))
            .unwrap()
    };
    assert_eq!(summary(find(&saved[0])).sessions, 2);
    assert_eq!(summary(find(&saved[4])).sessions, 1);
    assert_eq!(summary(find(&saved[5])).sessions, 1);
    assert_eq!(summary(find(&Profile::local())).sessions, 2);
    let q = Query {
        bucket: Some(Bucket::from(&saved[0])),
        ..Query::default()
    };
    let sessions = page(&db, &q).unwrap();
    assert_eq!(sessions[0].title, "node · 2");
    assert_eq!(sessions[1].title, "node");
}

#[test]
fn recorded_profile_survives_rename_and_does_not_merge_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.sqlite3");
    let p = profile("web", "生产", Protocol::Ssh);
    let mut a = Archive::open(path.clone(), None, &[]);
    let mut ids = vec![];
    for (title, value) in [("web", "first"), ("web · 2", "second")] {
        let mut t = crate::terminal::Tab::new(p.clone());
        t.log.recording = a.record_profile(title, &p);
        ids.push(t.log.recording.as_ref().unwrap().id);
        t.log.record(value.into());
    }
    a.list();
    loaded(&mut a);
    assert_eq!(a.rows.len(), 1);
    assert_eq!(summary(&a.rows[0]).sessions, 2);
    drop(a);
    let db = init(&path, &[profile("web", "新分组", Protocol::Ssh)]).unwrap();
    let rows = page(&db, &Query::default()).unwrap();
    assert_eq!(summary(&rows[0]).bucket, Bucket::from(&p));
    for (id, value) in ids.into_iter().zip(["first", "second"]) {
        let q = Query {
            session: Some(id),
            ..Query::default()
        };
        let lines = page(&db, &q).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].title, value);
    }
}
