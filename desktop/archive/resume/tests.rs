use super::*;
use crate::{
    archive::{export, reader},
    terminal::Tab,
};
use std::fs;

#[test]
fn shutdown_saves_an_atomic_one_shot_checkpoint_for_the_original_profile() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.sqlite3");
    let profile = Profile {
        name: "test".into(),
        group: "office".into(),
        host: "a.example.org".into(),
        username: "dev".into(),
        port: 22,
        ..Profile::default()
    };
    let title = "test · 2";
    let screens = BTreeMap::from([
        (1, "\x1b[31m存档\x1b[m".to_owned()),
        (2, "shell 2".to_owned()),
    ]);
    let raw = "\x1b[1;31m考试\x1b[0m\r\n";
    let id;
    let expected;
    {
        let archive = Archive::open(path.clone(), None, &[]);
        let mut tab = Tab::new(profile.clone());
        tab.log.recording = archive.record_profile(title, &profile);
        id = tab.log.recording.as_ref().unwrap().id;
        assert!(archive.resume(id, title, &profile, 0).unwrap().is_none());
        tab.log.command("cat main.rs");
        tab.feed(raw.as_bytes());
        tab.log.enter(2);
        tab.log.command("echo test");
        tab.log.record("test".into());
        tab.log.record("result".into());
        tab.log.enter(1);
        tab.log.record("return Ok(())".into());
        expected = tab.log.rows.clone();
        let rec = tab.log.recording.as_mut().unwrap();
        rec.mark(1, 1, "开始".into());
        rec.mark(3, 2, "结束".into());
        rec.save_screens(String::new(), BTreeMap::from([(7, "old".into())]))
            .unwrap();
        rec.save_screens(String::new(), screens.clone()).unwrap();
        assert!(
            rec.save_screens(String::new(), BTreeMap::from([(0, "invalid".into())]))
                .is_err()
        );
    }
    let a = Archive::open(path.clone(), None, &[]);
    for wrong in [
        Profile {
            group: "other".into(),
            ..profile.clone()
        },
        Profile {
            name: "other".into(),
            ..profile.clone()
        },
        Profile {
            host: "b.example.org".into(),
            ..profile.clone()
        },
        Profile {
            username: "root".into(),
            ..profile.clone()
        },
        Profile {
            port: 2222,
            ..profile.clone()
        },
        Profile {
            protocol: crate::config::Protocol::Telnet,
            ..profile.clone()
        },
    ] {
        assert!(a.resume(id, title, &wrong, 0).unwrap().is_none());
    }
    assert!(a.resume(id, "test", &profile, 0).unwrap().is_none());
    assert!(a.resume(id + 1, title, &profile, 0).unwrap().is_none());
    let mut history = a.resume(id, title, &profile, 0).unwrap().unwrap();
    assert_eq!(history.recording.id, id);
    assert_eq!(history.screens, screens);
    assert_eq!(
        history.markers,
        BTreeMap::from([(1, (1, "开始".into())), (3, (2, "结束".into()))])
    );
    assert_eq!(history.last, expected.back().unwrap().id);
    assert_eq!(history.rows.len(), expected.len());
    for (line, original) in history.rows.iter().zip(expected) {
        assert_eq!(
            (line.id, line.lane, line.unit, line.heading),
            (original.id, original.lane, original.unit, original.heading)
        );
        assert_eq!(line.text, original.text);
        assert_eq!(line.timestamp, original.timestamp);
        assert_eq!(line.spans, original.spans);
        assert_eq!(line.kind, original.kind);
        assert_eq!(line.level, original.level);
    }
    assert!(a.resume(id, title, &profile, 0).unwrap().is_none());
    let db = reader(&path).unwrap();
    assert!(
        !db.prepare("SELECT 1 FROM lane_snapshot")
            .unwrap()
            .exists([])
            .unwrap()
    );
    let mut next = history.rows.last().unwrap().clone();
    next.id = history.last + 1;
    next.text = "continued".into();
    history.recording.batch.rows.push(next);
    history
        .recording
        .batch
        .raw
        .extend_from_slice(b"continued\r\n");
    history
        .recording
        .save_screens(String::new(), BTreeMap::new())
        .unwrap();
    drop(history.recording);
    let resumed = a
        .resume(id, title, &profile, history.last)
        .unwrap()
        .unwrap();
    assert_eq!(resumed.last, history.last + 1);
    assert_eq!(resumed.rows.len(), 1);
    assert_eq!(resumed.rows[0].text, "continued");
    assert!(resumed.markers.is_empty() && resumed.screens.is_empty());
    let out = dir.path().join("raw.bin");
    export(&db, id, &out, true, None).unwrap();
    assert_eq!(
        fs::read(out).unwrap(),
        format!("{raw}continued\r\n").as_bytes()
    );
}

#[test]
fn evicted_gap_keeps_the_pinned_command_and_clearing_never_reuses_sequence_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.sqlite3");
    let a = Archive::open(path.clone(), None, &[]);
    let profile = Profile::local();
    let mut tab = Tab::new(profile.clone());
    tab.log.recording = a.record_profile(&tab.title, &profile);
    tab.log.command("old");
    tab.log.record("old row".into());
    tab.log.command("run");
    for i in 0..5200 {
        tab.log.record(format!("line {i}"));
    }
    let mut rec = tab.log.recording.take().unwrap();
    let id = rec.id;
    rec.mark(3, 1, "begin".into());
    rec.save_screens(String::new(), BTreeMap::new()).unwrap();
    drop(rec);
    let mut history = a.resume(id, &tab.title, &profile, 2).unwrap().unwrap();
    assert_eq!(history.rows.len(), 5000);
    assert_eq!(history.last, 5203);
    assert_eq!(history.markers.get(&3), Some(&(1, "begin".into())));
    assert!(
        history
            .rows
            .iter()
            .zip(&tab.log.rows)
            .all(|(a, b)| a.id == b.id && a.text == b.text && a.unit == b.unit)
    );
    history
        .recording
        .save_screens(String::new(), BTreeMap::new())
        .unwrap();
    drop(history);
    let cleared = a.resume(id, &tab.title, &profile, 5203).unwrap().unwrap();
    assert_eq!(cleared.last, 5203);
    assert!(cleared.rows.is_empty() && cleared.markers.is_empty());
}

#[test]
fn deleting_a_saved_session_cascades_to_all_checkpoints() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.sqlite3");
    let mut a = Archive::open(path.clone(), None, &[]);
    let profile = Profile::local();
    let mut rec = a.record_profile(&profile.name, &profile).unwrap();
    let id = rec.id;
    rec.save_screens(String::new(), BTreeMap::from([(1, "secret".to_owned())]))
        .unwrap();
    drop(rec);
    a.remove(id);
    assert!(a.resume(id, &profile.name, &profile, 0).unwrap().is_none());
    let db = reader(&path).unwrap();
    for table in ["sessions", "session_snapshot", "lane_snapshot"] {
        assert!(
            !db.prepare(&format!("SELECT 1 FROM {table}"))
                .unwrap()
                .exists([])
                .unwrap()
        );
    }
}
