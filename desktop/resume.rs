//! Private, single-use layout for a normal quit. It is deliberately separate
//! from the exportable configuration. Text lives only in the opt-in archive.
use crate::{
    app::{App, Page},
    config::{Auth, Profile, Protocol},
    session::{Secret, Size},
    terminal::{Mode, Status, Tab, Terminal},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{BufReader, BufWriter, ErrorKind, Write},
};
use tempfile::NamedTempFile;

#[derive(Serialize, Deserialize)]
struct Workspace {
    active: usize,
    tabs: Vec<SavedTab>,
}

#[derive(Serialize, Deserialize)]
struct SavedTab {
    title: String,
    connection: String,
    lanes: Vec<Lane>, // current first, then the original lane order
    next_lane: u32,
    logs: bool,
    timeline: bool,
    history: Option<History>,
}

#[derive(Serialize, Deserialize)]
struct History {
    id: i64,
    floor: u64,
    top: Option<u64>,
    offset: usize,
    paused: Option<u64>,
    selected: Option<u64>,
    folded: HashSet<u64>,
    expanded: bool,
    timeline_scroll: usize,
    full_scroll: usize,
    regex: bool,
    filter: usize,
}

#[derive(Serialize, Deserialize)]
struct Lane {
    id: u32,
    size: Size,
    scroll: usize,
    running: bool,
}

fn identity(p: &Profile) -> String {
    // Only an unchanged, still-saved connection is eligible. Authentication
    // comes from the current profile, never from saved session metadata.
    let key = serde_json::to_vec(&(
        p.protocol,
        &p.name,
        &p.group,
        &p.host,
        p.port,
        &p.username,
        p.auth,
        &p.key_path,
        p.remember,
        p.gbk,
    ))
    .expect("profile identity is a tuple of scalar values");
    format!("{:x}", Sha256::digest(key))
}

impl SavedTab {
    fn capture(tab: &mut Tab, save_text: bool) -> Self {
        let mut screens = BTreeMap::new();
        let mut lanes = Vec::new();
        let mut private = false;
        for term in std::iter::once(&tab.current).chain(&tab.others) {
            private |= !term.allow_snapshot;
            if save_text && tab.log.recording.is_some() {
                let screen = term.capture();
                if !screen.is_empty() {
                    screens.insert(term.lane, screen);
                }
            }
            lanes.push(Lane {
                id: term.lane,
                size: term.size,
                scroll: term.parser.screen().scrollback(),
                running: matches!(term.status, Status::Live | Status::Connecting),
            });
        }
        let log = &mut tab.log;
        // Losing one recording (e.g. removed from another window) should
        // still leave a usable layout and all other recordings.
        let history = if save_text
            && let Some(rec) = &mut log.recording
            && rec
                .save_screens(
                    if private {
                        String::new()
                    } else {
                        log.query.clone()
                    },
                    screens,
                )
                .is_ok()
        {
            Some(History {
                id: rec.id,
                floor: log.restore_floor(),
                top: log.read.top,
                offset: log.read.offset,
                paused: log.read.paused,
                selected: log.selected,
                folded: log.folded.clone(),
                expanded: log.expanded,
                timeline_scroll: log.timeline_scroll,
                full_scroll: log.full_scroll,
                regex: log.regex,
                filter: log.filter,
            })
        } else {
            None
        };
        Self {
            connection: identity(&tab.current.profile),
            title: tab.title.clone(),
            lanes,
            next_lane: tab.next_lane,
            logs: tab.mode == Mode::Logs,
            timeline: log.timeline,
            history,
        }
    }

    fn restore(self, app: &App, profile: Profile) -> Result<Tab> {
        let mut tab = Tab::with_history(profile.clone(), app.config.long_scrollback);
        let first = self.lanes.first().context("缺少终端")?.id;
        let ids: HashSet<_> = self.lanes.iter().map(|l| l.id).collect();
        ensure!(
            ids.len() == self.lanes.len()
                && ids.len() <= 12
                && !ids.contains(&0)
                && ids.iter().all(|&i| i < self.next_lane)
                && self.next_lane < u32::MAX - 12,
            "无效的终端编号"
        );
        tab.title = self.title;
        tab.lane = first;
        tab.next_lane = self.next_lane;
        tab.log.lane = first;
        tab.log.timeline = self.timeline;
        tab.mode = if self.logs { Mode::Logs } else { Mode::Screen };
        let mut screens = BTreeMap::new();
        if app.config.record_output {
            if let Some(h) = self.history
                && let Some(mut previous) =
                    app.archive.resume(h.id, &tab.title, &profile, h.floor)?
            {
                screens = std::mem::take(&mut previous.screens);
                let log = &mut tab.log;
                log.load_history(previous);
                log.read.top = h.top;
                log.read.offset = h.offset;
                log.read.paused = h.paused;
                log.selected = h.selected;
                log.folded = h
                    .folded
                    .into_iter()
                    .filter(|id| log.headings.binary_search(id).is_ok())
                    .collect();
                log.expanded = h.expanded && self.logs;
                log.timeline_scroll = h.timeline_scroll;
                log.full_scroll = h.full_scroll;
                log.regex = h.regex;
                log.filter = h.filter & 31;
            } else {
                tab.log.recording = app.archive.record_profile(&tab.title, &profile);
            }
        }
        let fingerprint = app.config.fingerprints.get(&profile.endpoint());
        let automatic = match profile.protocol {
            Protocol::Local => true,
            Protocol::Telnet => app.config.reconnect_remote,
            Protocol::Ssh => {
                app.config.reconnect_remote
                    && fingerprint.is_some()
                    && (profile.auth != Auth::Password || profile.remember)
            }
        };
        for lane in self.lanes {
            let term = if lane.id == first {
                &mut tab.current
            } else {
                tab.others.push(Terminal::new(
                    profile.clone(),
                    lane.id,
                    app.config.long_scrollback,
                ));
                tab.others.last_mut().unwrap()
            };
            let screen = screens.remove(&lane.id).unwrap_or_default();
            let restarting = automatic && lane.running;
            term.restore_screen(lane.size, lane.scroll, &screen, restarting);
            if restarting {
                tab.log.begin_shell(lane.id);
                term.start(Secret::default(), fingerprint.cloned(), app.wake.clone());
            } else {
                term.status = Status::Closed("已恢复上次会话，重新连接后可继续操作".into());
            }
        }
        tab.log.enter(first);
        Ok(tab)
    }
}

impl App {
    pub fn save_workspace(&mut self) -> Result<()> {
        let Some(path) = self
            .path
            .as_ref()
            .map(|p| p.with_file_name("last-session.json"))
        else {
            return Ok(());
        };
        if !self.config.restore_sessions || self.tabs.is_empty() {
            return match fs::remove_file(path) {
                Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        self.poll();
        let dir = path.parent().context("无法定位会话目录")?;
        fs::create_dir_all(dir)?;
        let mut tmp = NamedTempFile::new_in(dir)?;
        let tabs = self
            .tabs
            .iter_mut()
            .map(|tab| SavedTab::capture(tab, self.config.record_output))
            .collect();
        let mut writer = BufWriter::new(tmp.as_file_mut());
        serde_json::to_writer(
            &mut writer,
            &Workspace {
                active: self.active,
                tabs,
            },
        )?;
        writer.flush()?;
        drop(writer);
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    }

    pub fn restore_workspace(&mut self) -> Result<()> {
        let Some(path) = self
            .path
            .as_ref()
            .map(|p| p.with_file_name("last-session.json"))
        else {
            return Ok(());
        };
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        if !self.config.restore_sessions {
            drop(file);
            fs::remove_file(path)?;
            return Ok(());
        }
        let workspace: Workspace = serde_json::from_reader(BufReader::new(file))?;
        // Claim the file before starting any new processes. Two simultaneous
        // launches must not both resume the same shell or archive.
        fs::remove_file(path)?;
        let mut profiles: std::collections::HashMap<_, _> = self
            .config
            .connections
            .iter()
            .map(|p| (identity(p), p.clone()))
            .collect();
        let local = Profile::local();
        profiles.insert(identity(&local), local);
        let mut skipped = 0;
        for (i, saved) in workspace.tabs.into_iter().enumerate() {
            let Some(profile) = profiles.get(&saved.connection) else {
                skipped += 1;
                continue;
            };
            match saved.restore(self, profile.clone()) {
                Ok(tab) => {
                    if i == workspace.active {
                        self.active = self.tabs.len();
                    }
                    self.tabs.push(tab);
                }
                Err(_) => skipped += 1,
            }
        }
        if !self.tabs.is_empty() {
            self.chrome.welcome = false;
            self.page(Page::Session);
        }
        if skipped > 0 {
            self.notice(format!("有 {skipped} 个会话未恢复，请检查连接和归档"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use tempfile::TempDir;

    fn app(dir: &TempDir, cfg: Config) -> App {
        App::new(cfg, Some(dir.path().join("workspace.json")), None)
    }

    fn closed(p: Profile) -> Tab {
        let mut tab = Tab::new(p);
        tab.status = Status::Closed(String::new());
        tab
    }

    #[test]
    fn restart_recovers_shared_log_and_both_screens_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut before = app(&dir, Config::default());
        before.tabs.push(closed(Profile::local()));
        let mut tab = closed(Profile::local());
        tab.title.push_str(" · 2");
        tab.log.recording = before.archive.record_profile(&tab.title, &tab.profile);
        let id = tab.log.recording.as_ref().unwrap().id;
        tab.log.command("first");
        tab.feed("$ first\r\n\x1b[31;1m错误\x1b[0m\r\n$ ".as_bytes());
        tab.log
            .recording
            .as_mut()
            .unwrap()
            .mark(1, 1, "开始".into());
        let mut lane = Terminal::new(Profile::local(), 4, false);
        lane.status = Status::Closed(String::new());
        tab.others.push(lane);
        tab.next_lane = 5;
        tab.switch_lane(4);
        tab.log.command("second");
        tab.feed(b"$ second\r\nWARN two\r\n$ ");
        tab.mode = Mode::Logs;
        tab.log.query = "two".into();
        tab.log.regex = true;
        tab.log.filter = 6;
        tab.log.folded.insert(1);
        tab.log.read.top = Some(3);
        tab.log.read.paused = Some(4);
        tab.log.selected = Some(3);
        tab.draft = "SECRET_DRAFT".into();
        before.tabs.push(tab);
        before.active = 1;
        before.save_workspace()?;
        drop(before);

        let path = dir.path().join("last-session.json");
        let layout = fs::read_to_string(&path)?;
        assert!(!layout.contains("SECRET_DRAFT") && !layout.contains("two"));
        let mut after = app(&dir, Config::default());
        after.restore_workspace()?;
        after.restore_workspace()?;
        assert!(!path.exists());
        assert!(after.page == Page::Session);
        assert_eq!((after.active, after.tabs.len()), (1, 2));
        let tab = &mut after.tabs[1];
        assert_eq!(tab.title, "本地终端 · 2");
        assert!(tab.draft.is_empty());
        assert!(tab.mode == Mode::Logs);
        assert_eq!((tab.lane, tab.next_lane, tab.others[0].lane), (4, 5, 1));
        assert_eq!(tab.log.recording.as_ref().unwrap().id, id);
        assert_eq!(tab.log.query, "two");
        assert!(tab.log.regex && tab.log.folded.contains(&1));
        assert_eq!(tab.log.filter, 6);
        assert_eq!(tab.log.read.top, Some(3));
        assert_eq!(tab.log.read.paused, Some(4));
        assert_eq!(tab.log.selected, Some(3));
        assert_eq!(tab.log.markers[&1].1, "开始");
        assert_eq!(tab.log.headings, [1, 3]);
        assert_eq!(tab.log.unit, 3);
        assert_eq!(tab.log.counts, [1, 1, 0, 0, 0]);
        assert!(tab.log.rows[1].spans[0].bold);
        assert!(tab.parser.screen().contents().contains("WARN two"));
        tab.switch_lane(1);
        assert!(tab.parser.screen().contents().contains("错误"));
        assert!(tab.parser.screen().cell(1, 0).unwrap().bold());
        tab.feed(b"\r\nnext\r\n");
        assert_eq!(tab.log.rows.back().unwrap().unit, 1);
        assert!(tab.log.rows.back().unwrap().id > 4);
        Ok(())
    }

    #[test]
    fn default_output_recovers_label_marker_and_fold_without_fabricating_a_command() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut a = app(&dir, Config::default());
        let mut t = closed(Profile::local());
        t.log.recording = a.archive.record_profile(&t.title, &t.profile);
        t.feed(b"booting\r\nready\r\n");
        t.log
            .recording
            .as_mut()
            .unwrap()
            .mark(1, 1, "startup".into());
        t.log.toggle_groups();
        a.tabs.push(t);
        a.save_workspace()?;
        drop(a);
        let mut b = app(&dir, Config::default());
        b.restore_workspace()?;
        let log = &mut b.tabs[0].log;
        assert_eq!(log.title(), crate::terminal::DEFAULT_OUTPUT);
        assert_eq!(log.group_text(64)?, "booting\nready");
        assert_eq!(log.markers[&1].1, "startup");
        assert!(log.all_folded());
        assert_eq!(log.results(false)?.rows, [0]);
        assert!(log.rows.iter().all(|r| !r.heading));
        Ok(())
    }

    #[test]
    fn private_intervals_and_disabled_restore_leave_no_screen_copy() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut a = app(&dir, Config::default());
        a.tabs.push(closed(Profile::local()));
        a.recording_toggle();
        a.tabs[0].feed(b"PRIVATE_TEXT\r\n");
        a.tabs[0].log.query = "PRIVATE_QUERY".into();
        a.save_workspace()?;
        let path = dir.path().join("last-session.json");
        assert!(!fs::read_to_string(&path)?.contains("PRIVATE"));
        a.recording_toggle();
        a.tabs[0].feed(b"PUBLIC\r\n");
        a.save_workspace()?;
        drop(a);
        let mut b = app(&dir, Config::default());
        b.restore_workspace()?;
        assert!(b.tabs[0].log.query.is_empty());
        assert_eq!(b.tabs[0].log.rows.len(), 1);
        assert_eq!(b.tabs[0].log.rows[0].text, "PUBLIC");
        assert!(!b.tabs[0].parser.screen().contents().contains("PRIVATE"));
        b.save_workspace()?;
        b.config.restore_sessions = false;
        b.save_workspace()?;
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn remote_stays_offline_and_changed_hosts_are_skipped() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = Profile {
            name: "demo".into(),
            host: "server.invalid".into(),
            protocol: Protocol::Telnet,
            port: 23,
            ..Default::default()
        };
        let cfg = || Config {
            connections: vec![profile.clone()],
            ..Default::default()
        };
        let mut a = app(&dir, cfg());
        a.tabs.push(Tab::new(profile.clone()));
        a.save_workspace()?;
        drop(a);
        let mut b = app(&dir, cfg());
        b.restore_workspace()?;
        assert!(matches!(b.tabs[0].status, Status::Closed(_)));
        b.save_workspace()?;
        drop(b);
        let mut cfg = cfg();
        cfg.connections[0].host = "different.invalid".into();
        let mut c = app(&dir, cfg);
        c.restore_workspace()?;
        assert!(c.tabs.is_empty());
        assert!(c.toast.is_some());
        Ok(())
    }
}
