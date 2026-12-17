use crate::{
    config::{Entry, Profile, Protocol},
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
mod prompt;

// GNU ls in a C locale prints e.g. 考试 as $'\350\200\203\350\257\225'.
// Detect an octal-escaped three-byte UTF-8 character only in shell quoting.
// The text itself must remain literal in the screen, clipboard and archive.
fn quoted_utf8(line: &str) -> bool {
    static OCTAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\$'\\3[45][0-7](?:\\2[0-7]{2}){2}").unwrap()
    });
    line.contains("$'\\") && OCTAL.is_match(line)
}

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
/// A non-default run in the final VT row, indexed by UTF-8 byte offsets.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub fg: vt100::Color,
    pub bg: vt100::Color,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub inverse: bool,
    pub underline: bool,
}
impl Span {
    fn append(spans: &mut Vec<Self>, cell: &vt100::Cell, start: usize, end: usize) {
        let style = Self {
            fg: cell.fgcolor(),
            bg: cell.bgcolor(),
            bold: cell.bold(),
            dim: cell.dim(),
            italic: cell.italic(),
            inverse: cell.inverse(),
            underline: cell.underline(),
            ..Self::default()
        };
        if style == Self::default() {
            return;
        }
        if let Some(prev) = spans.last_mut()
            && prev.end == start
            && *prev
                == (Self {
                    start: prev.start,
                    end: prev.end,
                    ..style
                })
        {
            prev.end = end;
            return;
        }
        spans.push(Self {
            start,
            end,
            ..style
        });
    }
}

#[derive(Clone)]
pub struct Line {
    pub id: u64,
    pub unit: u64,
    pub timestamp: Arc<str>,
    pub lane: u32,
    pub text: String,
    pub spans: Vec<Span>,
    pub level: usize,
    pub heading: bool,
    pub kind: crate::rich::Kind,
}
pub const DEFAULT_OUTPUT: &str = "默认输出";
impl Line {
    // For output without a command the first real line anchors a display-only
    // label. Copy, raw capture, exports and sequence numbers stay untouched.
    pub fn starts_group(&self) -> bool {
        self.heading || self.unit == self.id
    }
    pub fn label(&self) -> &str {
        if self.heading {
            &self.text
        } else {
            DEFAULT_OUTPUT
        }
    }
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
    contexts: std::collections::HashMap<u32, (u64, Option<prompt::Echo>)>,
    pub truncated: bool,
    syntax: std::collections::HashMap<u32, crate::rich::Context>,
    pub peek: Option<u64>,
    pub jump: Option<u64>,
    pub reveal: bool,
    pub timeline_scroll: usize,
    pub hover: luma_ui::HoverDelay,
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
    awaiting_echo: Option<prompt::Echo>,
}
impl Journal {
    fn push(&mut self, text: String, spans: Vec<Span>, heading: bool) {
        self.next += 1;
        if heading || self.unit == 0 {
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
        if self.unit == self.next {
            self.headings.push_back(self.next);
        }
        if !heading {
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
            spans,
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
            let pinned = self.rows[0].starts_group() && self.rows[0].id == self.rows[1].unit;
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
        if old.starts_group() {
            self.headings.pop_front();
            self.markers.remove(&old.id);
            self.folded.remove(&old.id);
        }
        if !old.heading {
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
        self.read.breaks.evict(old.id);
        if self.read.hit == Some(old.id) {
            self.read.hit = None;
        }
    }
    pub fn enter(&mut self, lane: u32) {
        if self.lane == lane {
            return;
        }
        self.contexts
            .insert(self.lane, (self.unit, self.awaiting_echo));
        (self.unit, self.awaiting_echo) = self.contexts.remove(&lane).unwrap_or_default();
        self.lane = lane;
    }
    pub fn contains(&self, id: u64) -> bool {
        self.rows.binary_search_by_key(&id, |row| row.id).is_ok()
    }
    pub fn command(&mut self, cmd: &str) {
        self.direct_command(cmd.into());
        self.awaiting_echo = Some(prompt::Echo::default());
    }
    fn direct_command(&mut self, command: String) {
        self.awaiting_echo = None;
        self.push(command, Vec::new(), true);
        self.selected = None;
        if self.read.paused.is_none() {
            self.follow();
        }
    }
    pub fn record(&mut self, text: String) {
        self.record_output(text, Vec::new());
    }
    fn record_output(&mut self, text: String, spans: Vec<Span>) {
        // Only discard a contiguous echo of the submitted command.
        if let Some(mut echo) = self.awaiting_echo.take()
            && let Ok(index) = self.rows.binary_search_by_key(&self.unit, |r| r.id)
            && let Some(prev) = self.rows.get(index)
            && prev.heading
            && echo.consume(&text, &prev.text)
        {
            self.awaiting_echo = echo.more();
            return;
        }
        self.push(text, spans, false);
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
            .map(|r| r.label().to_owned())
            .unwrap_or_else(|| DEFAULT_OUTPUT.into())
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
    discarded: usize,
    command_start: Option<(usize, u16)>,
}
impl vt100::Callbacks for ShellEvents {
    fn on_scroll(&mut self, _: vt100::capture::RowContents<'_>, alternate: bool) {
        if !alternate {
            self.discarded = self.discarded.saturating_add(1);
        }
    }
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
    fn unhandled_osc(&mut self, screen: &mut vt100::Screen, params: &[&[u8]]) {
        if let [b"133" | b"633", marker, ..] = params {
            match *marker {
                b"B" if !screen.alternate_screen() => {
                    let (row, col) = screen.cursor_position();
                    self.command_start = Some((
                        self.discarded + screen.scrollback_len() + usize::from(row),
                        col,
                    ));
                }
                b"A" | b"C" | b"D" => self.command_start = None,
                _ => {}
            }
        }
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
    pub allow_snapshot: bool,
    pub parser: vt100::Parser<ShellEvents>,
    pub files: Browser,
    pub draft: String,
    pub locale_hint: bool,
    pub suggest: Option<usize>,
    pub draft_backup: Option<String>,
    pub size: Size,
    pub since: Instant,
    pub running: Option<(String, Instant)>,
    link: Option<Link>,
    pub reconnecting: bool,
    pub retry_input: Option<Secret>,
    retry: Option<(String, Secret)>,
    decoder: Option<Decoder>,
    direct: prompt::Direct,
    // Absolute row numbers include the rows which already left scrollback.
    line_start: usize,
    blanks: std::ops::Range<usize>,
    pub selection: Option<((u16, u16), (u16, u16))>,
}
fn nz(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).unwrap()
}
impl Terminal {
    fn viewport_top(&self) -> usize {
        self.parser.callbacks().discarded + self.parser.screen().scrollback_len()
    }
    fn cursor_row(&self) -> usize {
        self.viewport_top() + usize::from(self.parser.screen().cursor_position().0)
    }

    fn cursor_line(&mut self) -> (usize, String, Vec<Span>) {
        self.cursor_line_until(self.size.0)
    }

    fn cursor_line_until(&mut self, end_col: u16) -> (usize, String, Vec<Span>) {
        let top = self.viewport_top();
        let cols = self.size.0;
        let end = self.cursor_row();
        let mut start = end;
        let screen = self.parser.screen_mut();
        let first = if self.blanks.is_empty() {
            self.line_start
        } else {
            // A wrapped repaint can start inside the pending blank rows.
            self.blanks.start
        };
        let lower = first.max(top - screen.scrollback_len());
        let mut r = screen.cursor_position().0;
        while start > lower {
            let wide = screen.cell(r, 0).is_some_and(vt100::Cell::is_wide);
            if r == 0 {
                screen.set_scrollback(top - start + 1);
            } else {
                r -= 1;
            }
            // A wide glyph can wrap with one cell left over. vt100 doesn't
            // flag that row, or rows scrolling off a one-line viewport.
            if !screen.row_wrapped(r) {
                let filled = |c| {
                    screen
                        .cell(r, c)
                        .is_some_and(|v| v.has_contents() || v.is_wide_continuation())
                };
                let wrapped = if filled(cols - 1) {
                    self.size.1 == 1
                } else {
                    wide && cols > 1 && filled(cols - 2)
                };
                if !wrapped {
                    break;
                }
            }
            start -= 1;
        }
        let mut text = String::with_capacity(usize::from(cols));
        let mut spans = Vec::new();
        for absolute in start..=end {
            // On the usual path the cursor row is already visible. Only
            // very long rows need to move the VT viewport into history.
            if absolute <= top && screen.scrollback() != top - absolute {
                screen.set_scrollback(top - absolute);
            }
            let r = absolute.saturating_sub(top) as u16;
            let limit = if absolute == end {
                cols.min(end_col)
            } else {
                cols
            };
            for c in 0..limit {
                if let Some(cell) = screen.cell(r, c) {
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    let pos = text.len();
                    if cell.has_contents() {
                        text.push_str(cell.contents());
                        Span::append(&mut spans, cell, pos, text.len());
                    } else if absolute == end || c != cols - 1 {
                        text.push(' ');
                    }
                }
            }
        }
        text.truncate(text.trim_end().len());
        text.shrink_to_fit();
        spans.truncate(spans.partition_point(|span| span.start < text.len()));
        if let Some(last) = spans.last_mut() {
            last.end = last.end.min(text.len());
            spans.shrink_to_fit();
        }
        (start, text, spans)
    }

    fn flush_blanks(&mut self, log: &mut Journal, until: usize) {
        if self.blanks.is_empty() {
            return;
        }
        log.enter(self.lane);
        for _ in self.blanks.start..self.blanks.end.min(until) {
            log.record(String::new());
        }
        self.blanks = 0..0;
    }
    fn newline(&mut self, log: &mut Journal) {
        let before = self.cursor_row();
        let (start, text, spans) = self.cursor_line();
        self.finish_moved_prompt(log, start);
        self.parser.process(b"\n");
        let after = self.cursor_row();
        // An LF in e.g. an OSC payload isn't a line feed on the screen.
        if before == after && (text.is_empty() || self.cursor_line().1 == text) {
            return;
        }
        self.line_start = after;
        if self.direct.newline(log, start, &text) {
            return;
        }
        if text.is_empty() {
            // A terminal can move back up and paint over an empty row.
            // Hold at most one screen of pending blanks, even across reads.
            if !self.blanks.is_empty() && before < self.blanks.end {
                self.blanks.end = before;
            }
            if self.blanks.end != before || self.blanks.len() >= usize::from(self.size.1) {
                self.flush_blanks(log, before);
            }
            if self.blanks.is_empty() {
                self.blanks.start = before;
            }
            self.blanks.end = after;
            return;
        }
        self.flush_blanks(log, start);
        if !self.locale_hint
            && self.profile.protocol == Protocol::Ssh
            && !self.profile.gbk
            && quoted_utf8(&text)
        {
            self.locale_hint = true;
        }
        log.record_output(text, spans);
    }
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
            allow_snapshot: true,
            parser: vt100::Parser::new_with_callbacks(
                nz(26),
                nz(96),
                if long { 3000 } else { 1000 },
                ShellEvents::default(),
            ),
            files: Browser::default(),
            draft: String::new(),
            locale_hint: false,
            suggest: None,
            draft_backup: None,
            size: (96, 26),
            since: Instant::now(),
            running: None,
            link: None,
            reconnecting: false,
            retry_input: None,
            retry: None,
            decoder,
            direct: prompt::Direct::default(),
            line_start: 0,
            blanks: 0..0,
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
fn command_input(cmd: &str, bracketed: bool) -> String {
    let body = cmd.strip_suffix('\n').unwrap_or(cmd);
    if bracketed && cmd.contains(['\n', '\t']) {
        format!("\x1b[200~{body}\x1b[201~\r")
    } else {
        let mut data = body.replace('\n', "\r");
        data.push('\r');
        data
    }
}

impl Tab {
    pub fn interact(&mut self, data: Vec<u8>) -> Result<()> {
        let action = prompt::Action::from_bytes(&data);
        self.write(data)?;
        self.current.observe(action, &mut self.log);
        Ok(())
    }
    pub fn execute(&mut self, cmd: &str) -> Result<Entry> {
        let normalized = crate::command::normalize(cmd);
        let cmd = normalized.as_ref();
        ensure!(!cmd.trim().is_empty(), "请输入命令");
        crate::command::validate(cmd)?;
        // One queued write keeps the block intact. A final clipboard newline
        // already supplies the submit key. Telnet adds LF to each CR later.
        let bracketed = self.parser.screen().bracketed_paste();
        let data = command_input(cmd, bracketed);
        self.current.write(self.current.encode(&data))?;
        let time = Local::now().format("%m-%d %H:%M:%S").to_string();
        self.current.flush_blanks(&mut self.log, usize::MAX);
        self.current.direct = prompt::Direct::default();
        self.current.parser.callbacks_mut().command_start = None;
        self.log.command(cmd);
        if bracketed {
            self.log.awaiting_echo = Some(prompt::Echo::block());
        }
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
        let before = self.viewport_top();
        if scroll > 0 {
            self.parser.screen_mut().set_scrollback(0);
        }
        for part in bytes.split_inclusive(|b| *b == 10) {
            if let Some(rest) = part.strip_suffix(b"\n") {
                self.parser.process(rest);
                if self.parser.screen().alternate_screen() {
                    self.parser.process(b"\n");
                } else {
                    self.newline(log);
                }
            } else {
                self.parser.process(part);
            }
        }
        self.finish_repaint(log);
        if !self.parser.screen().alternate_screen()
            && (log.recording.is_some() || !self.blanks.is_empty())
        {
            let (start, text, spans) = self.cursor_line();
            if !text.is_empty() {
                self.flush_blanks(log, start);
            }
            if let Some(rec) = &mut log.recording {
                rec.tail(self.lane, text, spans);
            }
        }
        if scroll > 0 {
            let added = self.viewport_top().saturating_sub(before);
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
                Ok(Event::Ready(retry)) => {
                    self.retry = retry;
                    self.status = Status::Live;
                    self.since = Instant::now();
                    if std::mem::take(&mut self.reconnecting) {
                        self.begin_reconnected_shell(log);
                    }
                }
                Ok(Event::NeedSecret(msg)) => {
                    self.reconnecting = false;
                    self.retry = None;
                    self.retry_input = Some(Secret::default());
                    self.status = Status::Closed(msg);
                    self.link = None;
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
                    log.enter(self.lane);
                    self.direct.finish(log);
                    self.flush_blanks(log, usize::MAX);
                    self.reconnecting = false;
                    self.status = Status::Closed(msg);
                    self.link = None;
                }
                Err(TryRecvError::Empty) => break,
                Err(_) => {
                    log.enter(self.lane);
                    self.direct.finish(log);
                    self.flush_blanks(log, usize::MAX);
                    self.reconnecting = false;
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
    fn ssh_locale_hint_keeps_the_original_and_ignores_local_and_gbk() {
        let line = r"''$'\350\200\203\350\257\225'";
        for (profile, expected) in [
            (Profile::default(), true),
            (Profile::local(), false),
            (
                Profile {
                    gbk: true,
                    ..Profile::default()
                },
                false,
            ),
        ] {
            let mut t = Tab::new(profile);
            for byte in format!("\x1b[32m{line}\x1b[0m\r\n").bytes() {
                t.feed(&[byte]);
            }
            assert_eq!(t.locale_hint, expected);
            assert_eq!(t.log.rows[0].text, line);
            assert!(t.parser.screen().contents().contains(line));
        }
        for ordinary in [r"\350\200\203", r"$'\033[32m'", r"$'\350\200'"] {
            assert!(!quoted_utf8(ordinary));
        }
    }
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
    fn styled_line_tracks_final_cells_and_utf8_ranges() {
        let mut t = Tab::new(Profile::local());
        let source =
            "进度 12%\r\x1b[2KOK \x1b[1;31m考试\x1b[0m: \x1b[3;4;7;48;2;1;2;3mX \x1b[0m\r\n";
        for byte in source.as_bytes() {
            t.feed(&[*byte]);
        }
        let row = t.log.rows.back().unwrap();
        assert_eq!(row.text, "OK 考试: X");
        assert_eq!(
            row.spans,
            vec![
                Span {
                    start: 3,
                    end: 9,
                    bold: true,
                    fg: vt100::Color::Idx(1),
                    ..Span::default()
                },
                Span {
                    start: 11,
                    end: 12,
                    italic: true,
                    underline: true,
                    inverse: true,
                    bg: vt100::Color::Rgb(1, 2, 3),
                    ..Span::default()
                },
            ]
        );
        t.feed(b"plain\r\n");
        assert!(t.log.rows.back().unwrap().spans.is_empty());
    }

    #[test]
    fn cursor_repaint_and_osc_keep_real_blanks_only() {
        let bytes = b"A\r\n\r\n\x1b[1A\rB\r\n\r\nC\x1b]0;title\ntext\x07\r\nD\r\n";
        for chunk in [1, 5, bytes.len()] {
            let mut t = Tab::new(Profile::local());
            for part in bytes.chunks(chunk) {
                t.feed(part);
            }
            assert_eq!(t.log.group_text(128).unwrap(), "A\nB\n\nC\nD");
            assert_eq!(t.parser.screen().contents(), "A\nB\n\nC\nD");
        }
    }

    #[test]
    fn wrapped_wide_glyphs_and_scrolling_regions_keep_lines() {
        for height in [1, 2, 3] {
            let mut t = Tab::new(Profile::local());
            t.size = (5, height);
            t.parser.set_size(nz(height), nz(5));
            t.feed(b"01234567890123456789\r\n");
            assert_eq!(t.log.rows.back().unwrap().text, "01234567890123456789");
            t.log.reset();
            for _ in 0..3 {
                t.feed("abcd\r\n\x1b[31m考试中\x1b[0m\r\n".as_bytes());
            }
            assert_eq!(t.log.rows.len(), 6);
            for (i, row) in t.log.rows.iter().enumerate() {
                if i % 2 == 0 {
                    assert_eq!(row.text, "abcd");
                } else {
                    assert_eq!(row.text, "考试中");
                    assert_eq!(row.spans.len(), 1);
                    assert_eq!(row.spans[0].end, row.text.len());
                }
            }
        }
        let mut t = Tab::new(Profile::local());
        t.size = (5, 3);
        t.parser.set_size(nz(3), nz(5));
        t.feed(b"A\r\n\r\n");
        t.feed(b"\x1b[1Aabcdefghi\r\n");
        assert_eq!(t.log.group_text(128).unwrap(), "A\nabcdefghi");
        let mut t = Tab::new(Profile::local());
        t.feed(b"\x1b[2;4r\x1b[4;1Hone\r\ntwo\r\ntwo\r\nthree\r\n");
        assert_eq!(t.log.group_text(128).unwrap(), "one\ntwo\ntwo\nthree");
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
    fn block_submission_uses_the_negotiated_protocol() {
        assert_eq!(command_input("ls", true), "ls\r");
        assert_eq!(command_input("a\nb\n", false), "a\rb\r");
        assert_eq!(command_input("a\n\nb", true), "\x1b[200~a\n\nb\x1b[201~\r");
        assert_eq!(command_input("a\nb\n", true), "\x1b[200~a\nb\x1b[201~\r");
        assert_eq!(
            crate::telnet::encode(command_input("a\n\nb\n", false).as_bytes()),
            b"a\r\n\r\nb\r\n"
        );
    }

    #[test]
    fn bracketed_preview_and_repaint_do_not_duplicate_the_command() {
        let mut j = Journal::default();
        j.command("a=1\necho $a\n");
        j.awaiting_echo = Some(prompt::Echo::block());
        j.record("❯ a=1".into());
        j.enter(2);
        j.record("other lane".into());
        j.enter(0);
        j.record("❯ a=1".into());
        j.record("echo $a".into());
        j.record("1".into());
        j.record("echo $a".into());
        assert_eq!(j.group_text(100).unwrap(), "1\necho $a");
        j.command("echo hello\nhello");
        j.record("$ echo hello".into());
        j.record("hello".into());
        assert_eq!(j.group_text(100).unwrap(), "hello");
    }

    #[test]
    fn command_bar_only_suppresses_the_matching_echo() {
        let mut j = Journal::default();
        j.command("echo hello");
        j.record("shell$ echo hello".into());
        j.record("echo hello".into());
        assert_eq!(j.group_text(1024).unwrap(), "echo hello");
        j.command("hello");
        j.record("output hello".into());
        assert_eq!(j.group_text(1024).unwrap(), "output hello");
    }
}

mod reconnect;
mod restore;
