use crate::{
    ai::{self, Job, Marks},
    config::{Entry, Profile},
    files::{Browser, Reply, Request},
    session::{self, Event, Input, Link, Secret, Size},
};
use anyhow::{Result, ensure};
use chrono::Local;
use encoding_rs::Decoder;
use regex::{Regex, RegexBuilder};
use std::{
    collections::{HashSet, VecDeque},
    num::NonZeroU16,
    sync::mpsc::TryRecvError,
    time::Instant,
};
use winit::event_loop::EventLoopProxy;

pub const LEVELS: [&str; 5] = ["INFO", "WARN", "ERROR", "DEBUG", "TRACE"];
pub fn level(text: &str) -> usize {
    for word in text
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|s| !s.is_empty())
    {
        match word.to_ascii_lowercase().as_str() {
            "error" | "failed" | "failure" | "exception" | "fatal" | "panic" => return 2,
            "warn" | "warning" => return 1,
            "debug" => return 3,
            "trace" => return 4,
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
    pub time: String,
    pub text: String,
    pub level: usize,
    pub heading: bool,
}
#[derive(Default)]
pub struct Journal {
    pub recording: Option<crate::archive::Recording>,
    pub timeline: bool,
    pub peek: Option<u64>,
    pub jump: Option<u64>,
    pub reveal: bool,
    pub timeline_scroll: usize,
    pub rows: VecDeque<Line>,
    pub unit: u64,
    pub folded: HashSet<u64>,
    pub selected: Option<u64>,
    pub query: String,
    pub regex: bool,
    pub filter: usize,
    pub scroll: usize,
    pub ai: Option<Job>,
    pub marks: Marks,
    pub styled: bool,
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
        let level = level(&text);
        self.rows.push_back(Line {
            id: self.next,
            unit: self.unit,
            time: Local::now().format("%H:%M:%S").to_string(),
            text,
            level,
            heading,
        });
        if let Some(rec) = &mut self.recording {
            rec.batch.rows.push(self.rows.back().unwrap().clone());
            if rec.batch.rows.len() >= 2048 {
                rec.flush();
            }
        }
        if self.scroll > 0 {
            self.scroll += 1;
        }
        if self.rows.len() > 5000
            && let Some(old) = self.rows.pop_front()
        {
            self.marks.remove(&old.id);
            self.folded.remove(&old.id);
            if self.peek == Some(old.id) {
                self.peek = None;
            }
            if self.jump == Some(old.id) {
                self.jump = None;
            }
            if self.selected == Some(old.id) {
                self.selected = None;
            }
        }
    }
    pub fn command(&mut self, cmd: &str) {
        self.push(cmd.into(), true);
        self.awaiting_echo = true;
        self.raw_enter = false;
        self.selected = None;
        self.scroll = 0;
    }
    pub fn record(&mut self, text: String) {
        // The interactive shell can echo a submitted command, once. Never
        // suppress later output just because its suffix matches the command.
        if std::mem::take(&mut self.awaiting_echo)
            && let Some(prev) = self.rows.back()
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
    pub fn source(&self) -> Vec<(u64, String)> {
        let unit = self.selected.unwrap_or(self.unit);
        self.rows
            .iter()
            .filter(|r| r.unit == unit && !r.heading && !r.text.trim().is_empty())
            .map(|r| (r.id, r.text.clone()))
            .collect()
    }
    pub fn preview(&self, visible: &[usize]) -> Result<Vec<(u64, String)>> {
        let unit = self.selected.unwrap_or(self.unit);
        let mut lines = Vec::new();
        let mut bytes = 0;
        for &idx in visible {
            let r = &self.rows[idx];
            if r.unit != unit || r.heading || r.text.trim().is_empty() {
                continue;
            }
            bytes += r.text.len();
            ensure!(
                lines.len() < 500 && bytes <= 65536,
                "超过 500 行或 64 KiB，请筛选并开启仅匹配行"
            );
            lines.push((r.id, r.text.clone()));
        }
        ensure!(!lines.is_empty(), "请先展开命令并选择有输出的行");
        Ok(lines)
    }
    pub fn title(&self) -> String {
        self.rows
            .iter()
            .find(|r| r.id == self.selected.unwrap_or(self.unit))
            .map(|r| r.text.clone())
            .unwrap_or_else(|| "会话输出".into())
    }
    pub fn pattern(&self) -> Result<Option<Regex>> {
        if self.query.is_empty() {
            return Ok(None);
        }
        let needle = if self.regex {
            self.query.clone()
        } else {
            regex::escape(&self.query)
        };
        Ok(Some(
            RegexBuilder::new(&needle)
                .size_limit(1024 * 1024)
                .case_insensitive(true)
                .build()?,
        ))
    }
    pub fn visible(&self, only: bool, pattern: Option<&Regex>) -> Vec<usize> {
        let matched = |row: &Line| {
            (self.filter == 0 || (!row.heading && row.level + 1 == self.filter))
                && pattern.is_none_or(|re| re.is_match(&row.text))
        };
        let filtering = pattern.is_some() || self.filter > 0;
        let units: HashSet<_> = if filtering && !only {
            self.rows
                .iter()
                .filter(|r| matched(r))
                .map(|r| r.unit)
                .collect()
        } else {
            HashSet::new()
        };
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                if !filtering {
                    r.heading || !self.folded.contains(&r.unit)
                } else if only {
                    matched(r)
                } else {
                    units.contains(&r.unit)
                        && (r.heading || self.filter == 0 || r.level + 1 == self.filter)
                }
            })
            .map(|(i, _)| i)
            .collect()
    }
    pub fn reset(&mut self) {
        *self = Self {
            timeline: self.timeline,
            recording: self.recording.take(),
            next: self.next,
            ..Self::default()
        };
    }
    pub fn update_ai(&mut self) -> Option<String> {
        loop {
            let job = self.ai.as_ref()?;
            match job.rx.try_recv() {
                Ok(ai::Update::Insert(changes)) => {
                    for (k, v) in changes {
                        if self.rows.front().is_some_and(|r| k >= r.id) {
                            self.marks.insert(k, v);
                        }
                    }
                    self.styled = true;
                }
                Ok(ai::Update::Done(result)) => {
                    self.ai = None;
                    return Some(
                        result.map_or_else(|e| format!("{e:#}"), |_| "已应用 AI 排版".into()),
                    );
                }
                Err(TryRecvError::Disconnected) => {
                    self.ai = None;
                    return Some("美化进程已退出".into());
                }
                Err(_) => return None,
            }
        }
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
    pub profile: Profile,
    pub status: Status,
    pub mode: Mode,
    pub parser: vt100::Parser<ShellEvents>,
    pub log: Journal,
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
    let mut text = String::new();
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
    text
}
impl Tab {
    pub fn new(profile: Profile) -> Self {
        let decoder = profile
            .gbk
            .then(|| encoding_rs::GBK.new_decoder_without_bom_handling());
        Self {
            profile,
            status: Status::Connecting,
            mode: Mode::Screen,
            parser: vt100::Parser::new_with_callbacks(nz(26), nz(96), 3000, ShellEvents::default()),
            log: Journal {
                timeline: true,
                ..Journal::default()
            },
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
    pub fn disconnect(&mut self) {
        self.link = None;
        self.status = Status::Closed("已断开".into());
        self.files = Browser::default();
    }
    pub fn write(&mut self, data: Vec<u8>) -> Result<()> {
        self.parser.screen_mut().set_scrollback(0);
        self.selection = None;
        if data.is_empty() {
            return Ok(());
        }
        self.send(Input::Data(data))
    }
    pub fn interact(&mut self, data: Vec<u8>) -> Result<()> {
        if data == b"\r" && !self.parser.screen().alternate_screen() {
            self.log.raw_enter = true;
        }
        self.write(data)
    }
    pub fn encode(&self, text: &str) -> Vec<u8> {
        if self.profile.gbk {
            encoding_rs::GBK.encode(text).0.into_owned()
        } else {
            text.as_bytes().to_vec()
        }
    }
    pub fn execute(&mut self, cmd: &str) -> Result<Entry> {
        ensure!(
            !cmd.trim().is_empty() && !cmd.contains(['\r', '\n', '\0']),
            "请输入单行命令"
        );
        self.write(self.encode(&format!("{cmd}\r")))?;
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
    pub fn feed(&mut self, bytes: &[u8]) {
        if let Some(rec) = &mut self.log.recording {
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
                    self.log.record(text);
                }
                self.parser.process(b"\n");
            } else {
                self.parser.process(part);
            }
        }
        if let Some(rec) = &mut self.log.recording
            && !self.parser.screen().alternate_screen()
        {
            rec.batch.tail = cursor_text(self.parser.screen(), self.size.0);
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
    pub fn poll(&mut self) -> Option<String> {
        let mut notice = self.log.update_ai();
        for _ in 0..32 {
            let Some(link) = &self.link else {
                break;
            };
            match link.rx.try_recv() {
                Ok(Event::Ready) => {
                    self.status = Status::Live;
                    self.since = Instant::now();
                }
                Ok(Event::Verify(fp)) => self.status = Status::Verify(fp),
                Ok(Event::Output(data)) => self.feed(&data),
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
        if let Some(rec) = &mut self.log.recording {
            rec.flush();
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
        let re = j.pattern().unwrap();
        assert_eq!(j.visible(false, re.as_ref()), vec![0, 1, 2]);
        assert_eq!(j.visible(true, re.as_ref()), vec![2]);
        j.folded.insert(1);
        assert_eq!(j.visible(false, None), vec![0, 3]);
        j.query = "[".into();
        assert!(j.pattern().is_err());
    }

    #[test]
    fn ai_snapshot_is_bound_to_the_filtered_unit_and_is_immutable() {
        let mut log = Journal::default();
        log.command("first");
        log.record("WARN old".into());
        log.command("second");
        log.record("hidden".into());
        log.record("WARN matching".into());
        log.query = "warn".into();
        let ids = log.visible(true, log.pattern().unwrap().as_ref());
        let frozen = log.preview(&ids).unwrap();
        log.record("WARN arrived after confirmation".into());
        assert_eq!(frozen, vec![(5, "WARN matching".to_string())]);
        log.selected = Some(1);
        assert_eq!(
            log.preview(&ids).unwrap(),
            vec![(2, "WARN old".to_string())]
        );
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
        assert_eq!(j.source()[0].1, "echo hello");
        j.raw_enter = true;
        j.record("Password:".into());
        assert!(!j.rows.back().unwrap().heading);
    }
}
