use crate::{
    config::{Entry, Profile},
    files::{Browser, Reply, Request},
    session::{self, Event, Input, Link, Secret, Size},
};
use anyhow::{Result, ensure};
use chrono::Local;
use encoding_rs::Decoder;

use std::{
    collections::{HashSet, VecDeque},
    num::NonZeroU16,
    sync::{Arc, mpsc::TryRecvError},
    time::Instant,
};
use winit::event_loop::EventLoopProxy;

pub const LEVELS: [&str; 5] = ["INFO", "WARN", "ERROR", "DEBUG", "TRACE"];
pub fn level(text: &str) -> usize {
    for word in text
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|s| !s.is_empty())
    {
        if word.len() > 9 {
            continue;
        }
        let mut short = [0; 9];
        let token = &mut short[..word.len()];
        token.copy_from_slice(word.as_bytes());
        token.make_ascii_lowercase();
        match &*token {
            b"error" | b"failed" | b"failure" | b"exception" | b"fatal" | b"panic" => return 2,
            b"warn" | b"warning" => return 1,
            b"debug" => return 3,
            b"trace" => return 4,
            _ => (),
        }
    }
    0
}
fn echoed_command(s: &str) -> Option<&str> {
    let split = s.char_indices().find(|(i, ch)| {
        matches!(ch, '$' | '#' | '%' | '❯' | '>' | '➜') && s[*i + ch.len_utf8()..].starts_with(' ')
    })?;
    let (i, c) = split;
    let candidate = s[i + c.len_utf8()..].trim();
    (!candidate.is_empty()).then_some(candidate)
}

#[derive(Clone)]
pub struct Line {
    pub id: u64,
    pub unit: u64,
    pub timestamp: Arc<str>,
    pub lane: u32,
    pub text: String,
    pub level: usize,
    pub heading: bool,
    pub kind: crate::rich::Kind,
}
impl Line {
    pub fn time(&self) -> &str {
        &self.timestamp[11..]
    }
}
#[derive(Default)]
pub struct Journal {
    pub recording: Option<crate::archive::Recording>,
    pub timeline: bool,
    pub expanded: bool,
    pub full_scroll: usize,
    pub markers: std::collections::BTreeMap<u64, (usize, String)>,
    pub lane: u32,
    contexts: std::collections::HashMap<u32, (u64, bool, bool)>,
    pub truncated: bool,
    syntax: std::collections::HashMap<u32, crate::rich::Context>,
    pub peek: Option<u64>,
    pub jump: Option<u64>,
    pub reveal: bool,
    pub timeline_scroll: usize,
    pub hover: crate::timeline::Hover,
    pub rows: VecDeque<Line>,
    pub unit: u64,
    pub folded: HashSet<u64>,
    pub selected: Option<u64>,
    pub query: String,
    pub regex: bool,
    pub filter: usize,
    pub read: crate::reading::Reading,
    pub headings: VecDeque<u64>,
    pub counts: [usize; 5],
    pub more: bool,
    clock: Option<(i64, Arc<str>)>,
    next: u64,
    awaiting_echo: bool,
    raw_enter: bool,
}
impl Journal {
    fn push(&mut self, text: String, heading: bool) {
        self.next += 1;
        if heading {
            self.unit = self.next;
            self.reveal = true;
            self.peek = None;
        }
        let context = self.syntax.entry(self.lane).or_default();
        let kind = if heading {
            context.command(&text);
            crate::rich::Kind::Plain
        } else {
            context.classify(&text)
        };
        let level = level(&text);
        let now = chrono::Utc::now();
        let second = now.timestamp();
        if self.clock.as_ref().is_none_or(|(last, _)| *last != second) {
            self.clock = Some((
                second,
                now.with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
                    .into(),
            ));
        }
        if heading {
            self.headings.push_back(self.next);
        } else {
            self.counts[level] += 1;
        }

        // Avoid doubling the ring to 8192 allocations on busy sessions.
        if self.rows.len() == 4096 && self.rows.capacity() < 5001 {
            self.rows.reserve_exact(5001 - self.rows.len());
        }
        self.rows.push_back(Line {
            id: self.next,
            unit: self.unit,
            timestamp: self.clock.as_ref().unwrap().1.clone(),
            lane: self.lane.max(1),
            text,
            level,
            heading,
            kind,
        });
        if let Some(rec) = &mut self.recording {
            rec.batch.rows.push(self.rows.back().unwrap().clone());
            if rec.batch.rows.len() >= 2048 {
                rec.flush();
            }
        }
        // Keep the leading command while any of its output is in view. A
        // gap after the heading is allowed, but output IDs stay monotonic.
        if self.rows.len() > 5000 {
            self.truncated = true;
            let pinned = self.rows[0].heading && self.rows[0].id == self.rows[1].unit;
            self.evict(usize::from(pinned));
            if pinned && self.rows[0].id != self.rows[1].unit {
                self.evict(0);
            }
        }
    }
    fn evict(&mut self, index: usize) {
        let Some(old) = self.rows.remove(index) else {
            return;
        };
        if old.heading {
            self.headings.pop_front();
            self.markers.remove(&old.id);
            self.folded.remove(&old.id);
        } else {
            self.counts[old.level] -= 1;
        }
        if self.peek == Some(old.id) {
            self.peek = None;
        }
        if self.jump == Some(old.id) {
            self.jump = None;
        }
        if self.selected == Some(old.id) {
            self.selected = None;
        }
        if self.read.issue == Some(old.id) {
            self.read.issue = None;
        }
        if self.read.hit == Some(old.id) {
            self.read.hit = None;
        }
    }
    pub fn enter(&mut self, lane: u32) {
        if self.lane == lane {
            return;
        }
        self.contexts
            .insert(self.lane, (self.unit, self.awaiting_echo, self.raw_enter));
        (self.unit, self.awaiting_echo, self.raw_enter) =
            self.contexts.remove(&lane).unwrap_or_default();
        self.lane = lane;
    }
    pub fn contains(&self, id: u64) -> bool {
        self.rows.binary_search_by_key(&id, |row| row.id).is_ok()
    }
    pub fn command(&mut self, cmd: &str) {
        self.push(cmd.into(), true);
        self.awaiting_echo = true;
        self.raw_enter = false;
        self.selected = None;
        if self.read.paused.is_none() {
            self.follow();
        }
    }
    pub fn record(&mut self, text: String) {
        // The interactive shell can echo a submitted command, once. Never
        // suppress later output just because its suffix matches the command.
        if std::mem::take(&mut self.awaiting_echo)
            && let Ok(index) = self.rows.binary_search_by_key(&self.unit, |r| r.id)
            && let Some(prev) = self.rows.get(index)
            && prev.heading
            && text.trim_end().ends_with(prev.text.trim_end())
        {
            return;
        }
        // Group direct input only from the terminal's *visible* prompt echo.
        // No keystrokes or no-echo password answers are buffered for history.
        if std::mem::take(&mut self.raw_enter)
            && let Some(command) = echoed_command(&text)
        {
            self.push(command.into(), true);
            self.selected = None;
            return;
        }
        self.push(text, false);
    }
    pub fn group_text(&self, limit: usize) -> Result<String> {
        let unit = self.selected.unwrap_or(self.unit);
        let mut output = String::new();
        let mut first = true;
        for line in self.rows.iter().filter(|r| r.unit == unit && !r.heading) {
            if !first {
                output.push('\n');
            }
            first = false;
            ensure!(
                output.len() + line.text.len() <= limit,
                "内容过长，请到归档导出"
            );
            output.push_str(&line.text);
        }
        ensure!(!output.trim().is_empty(), "本组没有输出");
        Ok(output)
    }
    pub fn title(&self) -> String {
        self.rows
            .iter()
            .find(|r| r.id == self.selected.unwrap_or(self.unit))
            .map(|r| r.text.clone())
            .unwrap_or_else(|| "会话输出".into())
    }
    pub fn reset(&mut self) {
        *self = Self {
            timeline: self.timeline,
            recording: self.recording.take(),
            next: self.next,
            lane: self.lane,
            ..Self::default()
        };
    }
}

#[derive(Default)]
pub struct ShellEvents {
    pub reply: Vec<u8>,
    pub exit: Option<i32>,
}
impl vt100::Callbacks for ShellEvents {
    fn unhandled_csi(
        &mut self,
        s: &mut vt100::Screen,
        _: Option<u8>,
        _: Option<u8>,
        params: &[&[u16]],
        code: char,
    ) {
        match (code, params.first().and_then(|p| p.first())) {
            ('n', Some(6)) => {
                let (r, c) = s.cursor_position();
                self.reply
                    .extend(format!("\x1b[{};{}R", r + 1, c + 1).as_bytes());
            }
            ('n', Some(5)) => self.reply.extend(b"\x1b[0n"),
            ('c', _) => self.reply.extend(b"\x1b[?1;2c"),
            _ => {}
        }
    }
    fn unhandled_osc(&mut self, _: &mut vt100::Screen, params: &[&[u8]]) {
        if let [b"133" | b"633", b"D", status, ..] = params {
            self.exit = std::str::from_utf8(status)
                .ok()
                .and_then(|s| s.parse().ok());
        }
    }
}
#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Mode {
    Screen,
    Logs,
    Files,
}
#[derive(PartialEq, Eq)]
pub enum Status {
    Connecting,
    Verify(String),
    Live,
    Closed(String),
}
pub struct Tab {
    pub current: Terminal,
    pub others: Vec<Terminal>,
    pub next_lane: u32,
    pub log: Journal,
    pub mode: Mode,
    pub unread: u64,
    pub title: String,
}
impl std::ops::Deref for Tab {
    type Target = Terminal;
    fn deref(&self) -> &Self::Target {
        &self.current
    }
}
impl std::ops::DerefMut for Tab {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.current
    }
}
pub struct Terminal {
    pub lane: u32,
    pub draft_cursor: Option<(usize, bool)>,
    pub profile: Profile,
    pub status: Status,
    pub parser: vt100::Parser<ShellEvents>,
    pub files: Browser,
    pub draft: String,
    pub suggest: Option<usize>,
    pub draft_backup: Option<String>,
    pub size: Size,
    pub since: Instant,
    pub running: Option<(String, Instant)>,
    link: Option<Link>,
    decoder: Option<Decoder>,
    pub selection: Option<((u16, u16), (u16, u16))>,
}
fn nz(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).unwrap()
}
fn cursor_text(screen: &vt100::Screen, cols: u16) -> String {
    let (row, _) = screen.cursor_position();
    let mut start = row;
    while start > 0 && screen.row_wrapped(start - 1) {
        start -= 1;
    }
    let mut text = String::with_capacity(usize::from(cols));
    for r in start..=row {
        for c in 0..cols {
            if let Some(cell) = screen.cell(r, c) {
                if cell.is_wide_continuation() {
                    continue;
                }
                if cell.has_contents() {
                    text.push_str(cell.contents());
                } else {
                    text.push(' ');
                }
            }
        }
    }
    text.truncate(text.trim_end().len());
    text.shrink_to_fit();
    text
}
impl Tab {
    #[cfg(test)]
    pub fn new(profile: Profile) -> Self {
        Self::with_history(profile, false)
    }
    pub fn with_history(profile: Profile, long: bool) -> Self {
        Self {
            title: profile.name.clone(),
            current: Terminal::new(profile, 1, long),
            others: vec![],
            next_lane: 2,
            unread: 0,
            mode: Mode::Screen,
            log: Journal {
                timeline: true,
                lane: 1,
                ..Default::default()
            },
        }
    }
}
impl Terminal {
    pub fn new(profile: Profile, lane: u32, long: bool) -> Self {
        let decoder = profile
            .gbk
            .then(|| encoding_rs::GBK.new_decoder_without_bom_handling());
        Self {
            lane,
            draft_cursor: None,
            profile,
            status: Status::Connecting,
            parser: vt100::Parser::new_with_callbacks(
                nz(26),
                nz(96),
                if long { 3000 } else { 1000 },
                ShellEvents::default(),
            ),
            files: Browser::default(),
            draft: String::new(),
            suggest: None,
            draft_backup: None,
            size: (96, 26),
            since: Instant::now(),
            running: None,
            link: None,
            decoder,
            selection: None,
        }
    }
    pub fn start(
        &mut self,
        secret: Secret,
        known: Option<String>,
        wake: Option<EventLoopProxy<()>>,
    ) {
        self.link = Some(session::start(
            self.profile.clone(),
            secret,
            known,
            self.size,
            wake,
        ));
    }
    pub fn send(&self, input: Input) -> Result<()> {
        ensure!(
            self.status == Status::Live
                || matches!((&self.status, &input), (Status::Verify(_), Input::Trust)),
            "会话未连接"
        );
        ensure!(
            self.link
                .as_ref()
                .is_some_and(|l| l.tx.try_send(input).is_ok()),
            "发送队列已满或终端已关闭"
        );
        Ok(())
    }
    pub fn write(&mut self, data: Vec<u8>) -> Result<()> {
        self.parser.screen_mut().set_scrollback(0);
        self.selection = None;
        if data.is_empty() {
            return Ok(());
        }
        self.send(Input::Data(data))
    }
    pub fn encode(&self, text: &str) -> Vec<u8> {
        if self.profile.gbk {
            encoding_rs::GBK.encode(text).0.into_owned()
        } else {
            text.as_bytes().to_vec()
        }
    }
}
impl Tab {
    pub fn interact(&mut self, data: Vec<u8>) -> Result<()> {
        if data == b"\r" && !self.parser.screen().alternate_screen() {
            self.log.raw_enter = true;
        }
        self.write(data)
    }
    pub fn execute(&mut self, cmd: &str) -> Result<Entry> {
        ensure!(
            !cmd.trim().is_empty() && !cmd.contains(['\r', '\n', '\0']),
            "请输入单行命令"
        );
        self.current
            .write(self.current.encode(&format!("{cmd}\r")))?;
        let time = Local::now().format("%m-%d %H:%M:%S").to_string();
        self.log.command(cmd);
        self.running = Some((time.clone(), Instant::now()));
        self.draft.clear();
        self.suggest = None;
        self.draft_backup = None;
        Ok(Entry {
            host: self.profile.name.clone(),
            command: cmd.into(),
            time,
            ..Entry::default()
        })
    }
    #[cfg(test)]
    pub fn feed(&mut self, bytes: &[u8]) {
        self.current.feed(bytes, &mut self.log)
    }
    pub fn poll(&mut self) -> Option<String> {
        let before = self.log.next;
        let mut notice = None;
        for lane in self
            .others
            .iter_mut()
            .chain(std::iter::once(&mut self.current))
        {
            if let Some(msg) = lane.poll(&mut self.log) {
                notice = Some(msg);
            }
        }
        self.log.enter(self.current.lane);
        if let Some(rec) = &mut self.log.recording {
            rec.flush();
        }
        self.unread = self
            .unread
            .saturating_add(self.log.next.saturating_sub(before));
        notice
    }
}
impl Terminal {
    pub fn resize(&mut self, (cols, rows): Size) {
        if self.size != (cols, rows)
            && self.status == Status::Live
            && self.send(Input::Resize((cols, rows))).is_ok()
        {
            self.size = (cols, rows);
            self.parser.set_size(nz(rows), nz(cols));
            self.selection = None;
        }
    }
    fn feed(&mut self, bytes: &[u8], log: &mut Journal) {
        log.enter(self.lane);
        if let Some(rec) = &mut log.recording {
            rec.batch.raw.extend_from_slice(bytes);
        }
        let mut utf = String::new();
        let bytes = if let Some(decoder) = &mut self.decoder {
            utf.reserve(decoder.max_utf8_buffer_length(bytes.len()).unwrap());
            let _ = decoder.decode_to_string(bytes, &mut utf, false);
            utf.as_bytes()
        } else {
            bytes
        };
        let scroll = self.parser.screen().scrollback();
        let before = self.parser.screen().scrollback_len();
        if scroll > 0 {
            self.parser.screen_mut().set_scrollback(0);
        }
        for part in bytes.split_inclusive(|b| *b == 10) {
            if let Some(rest) = part.strip_suffix(b"\n") {
                self.parser.process(rest);
                let screen = self.parser.screen();
                if !screen.alternate_screen() {
                    let text = cursor_text(screen, self.size.0);
                    log.record(text);
                }
                self.parser.process(b"\n");
            } else {
                self.parser.process(part);
            }
        }
        if let Some(rec) = &mut log.recording
            && !self.parser.screen().alternate_screen()
        {
            rec.tail(self.lane, cursor_text(self.parser.screen(), self.size.0));
        }
        if scroll > 0 {
            let added = self.parser.screen().scrollback_len().saturating_sub(before);
            self.parser.screen_mut().set_scrollback(scroll + added);
        }
        let reply = std::mem::take(&mut self.parser.callbacks_mut().reply);
        if !reply.is_empty() {
            let _ = self.send(Input::Data(reply));
        }
    }
    pub fn request(&mut self, request: Request) -> Result<()> {
        self.send(Input::Files(request))?;
        self.files.pending += 1;
        self.files.status = "正在处理…".into();
        Ok(())
    }
    fn poll(&mut self, log: &mut Journal) -> Option<String> {
        let mut notice = None;
        self.link.as_ref()?.arm();
        let started = Instant::now();
        for _ in 0..session::CAPACITY {
            let Some(link) = &self.link else {
                break;
            };
            match link.rx.try_recv() {
                Ok(Event::Ready) => {
                    self.status = Status::Live;
                    self.since = Instant::now();
                }
                Ok(Event::Verify(fp)) => self.status = Status::Verify(fp),
                Ok(Event::Output(data)) => {
                    self.feed(&data, log);
                    if started.elapsed() >= std::time::Duration::from_millis(5)
                        && let Some(link) = &self.link
                    {
                        link.schedule();
                        break;
                    }
                }
                Ok(Event::Notice(msg)) => notice = Some(msg),
                Ok(Event::File(reply)) => {
                    if !matches!(reply, Reply::Progress(_)) {
                        self.files.pending = self.files.pending.saturating_sub(1);
                    }
                    match reply {
                        Reply::Listing(remote, path, items) => {
                            let pane = &mut self.files.panes[remote as usize];
                            pane.items = items;
                            pane.path = path;
                            pane.scroll = 0;
                            self.files.status.clear();
                        }
                        Reply::Progress(s) | Reply::Error(s) => self.files.status = s,
                        Reply::Done(remote, path) => {
                            notice = Some("文件传输完成".into());
                            if self.files.panes[remote as usize].path == path {
                                let _ = self.request(Request::List(remote, path));
                            }
                        }
                    }
                }
                Ok(Event::Closed(msg)) => {
                    self.status = Status::Closed(msg);
                    self.link = None;
                }
                Err(TryRecvError::Empty) => break,
                Err(_) => {
                    self.status = Status::Closed("连接进程已退出".into());
                    self.link = None;
                }
            }
        }
        notice
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_utf8_redraw_and_fullscreen() {
        let mut t = Tab::new(Profile::local());
        for byte in
            "进度 12%\r完成\x1b[K\r\n\x1b[?1049hvim\n\x1b[?1049l\x1b[31mERROR\x1b[0m\r\n".as_bytes()
        {
            t.feed(&[*byte]);
        }
        assert_eq!(t.log.rows.len(), 2);
        assert_eq!(t.log.rows[0].text, "完成");
        assert_eq!(t.log.rows[1].level, 2);
        t.feed(b"\x1b]133;D;42\x07");
        assert_eq!(t.parser.callbacks().exit, Some(42));
    }
    #[test]
    fn filter_preserves_context_and_folding() {
        let mut j = Journal::default();
        j.command("build");
        j.record("start".into());
        j.record("ERRor 93".into());
        j.command("next");
        j.regex = true;
        j.query = "error [0-9]+".into();

        assert_eq!(j.results(false).unwrap().rows, vec![0, 1, 2]);
        assert_eq!(j.results(true).unwrap().rows, vec![2]);
        j.query.clear();
        j.folded.insert(1);
        assert_eq!(j.results(false).unwrap().rows, vec![0, 3]);
        j.query = "[".into();
        assert!(j.results(false).is_err());
    }

    #[test]
    fn copy_group_keeps_indentation_and_blank_lines() {
        let mut log = Journal::default();
        log.command("cat sample");
        log.record("    first".into());
        log.record(String::new());
        log.record("last".into());
        log.command("next");
        log.selected = Some(1);
        assert_eq!(log.group_text(32).unwrap(), "    first\n\nlast");
        assert!(log.group_text(8).is_err());
    }
    #[test]
    fn direct_commands_use_visible_echo_and_never_hide_next_line() {
        let mut j = Journal {
            raw_enter: true,
            ..Journal::default()
        };
        j.record("dev@host:~$ cat report".into());
        assert!(j.rows[0].heading);
        j.command("echo hello");
        j.record("shell$ echo hello".into());
        j.record("echo hello".into());
        assert_eq!(j.group_text(1024).unwrap(), "echo hello");
        j.raw_enter = true;
        j.record("Password:".into());
        assert!(!j.rows.back().unwrap().heading);
    }
}
