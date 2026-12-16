use crate::{
    ai::Style,
    app::{App, Page},
    config::{Entry, Protocol},
    files::Request,
    session::Input,
    terminal::{LEVELS, Mode, Status},
    widgets::*,
};
use chrono::Local;
use luma_ui::{Text, Ui, mix};

impl App {
    pub fn workspace(&mut self, ui: &mut Ui, r: R) {
        if self.tabs[self.active].mode == Mode::Logs && self.tabs[self.active].log.expanded {
            self.timeline_page(ui, r.inset(24.));
            return;
        }
        let t = ui.theme;
        let i = self.active;
        let tab = &mut self.tabs[i];
        let profile = &tab.profile;
        let live = tab.status == Status::Live;
        let ssh = profile.protocol == Protocol::Ssh;
        let status = match &tab.status {
            Status::Live => "已连接",
            Status::Closed(_) => "已断开",
            Status::Connecting => "连接中",
            Status::Verify(_) => "待确认",
        };
        let color = if live { t.accent } else { ink(t, GOLD) };
        let recording = if self.archive.error.is_some() {
            "归档异常"
        } else if tab.log.recording.is_some() {
            "自动归档"
        } else {
            "未归档"
        };
        let desc = match profile.protocol {
            Protocol::Local => "本地 Shell".into(),
            Protocol::Telnet => profile.endpoint(),
            Protocol::Ssh => profile.account(),
        };
        ui.paint.circle(r.x + 26., r.y + 26., 4., color);
        bold(
            ui,
            R::new(r.x + 40., r.y + 11., r.w - 435., 30.),
            &tab.title,
            17.,
            t.text,
        );
        sub(
            ui,
            R::new(r.x + 40., r.y + 39., r.w - 435., 23.),
            &format!("{status}   ·   {desc}   ·   {recording}"),
        );
        let modes = if ssh {
            &["终端", "日志", "文件"][..]
        } else {
            &["终端", "日志"][..]
        };
        let mut index = tab.mode as usize;
        let mw = 82. * modes.len() as f32;
        if !matches!(tab.status, Status::Verify(_) | Status::Connecting)
            && ui.at(
                R::new(
                    r.right() - mw - if live { 18. } else { 120. },
                    r.y + 16.,
                    mw,
                    40.,
                ),
                |ui| ui.segmented(modes, &mut index),
            )
        {
            self.set_mode([Mode::Screen, Mode::Logs, Mode::Files][index]);
            return;
        }
        if matches!(tab.status, Status::Closed(_))
            && primary(
                ui,
                R::new(r.right() - 102., r.y + 18., 82., 36.),
                "重新连接",
            )
        {
            self.reconnect();
            return;
        }
        rule(ui, R::new(r.x, r.y + 73., r.w, 1.));
        let mut body = R::new(r.x + 18., r.y + 90., r.w - 36., r.h - 106.);
        if tab.mode == Mode::Screen {
            self.lane_bar(ui, R::new(body.x, body.y - 5., body.w, 32.));
            body.y += 34.;
            body.h -= 34.;
        }
        let tab = &mut self.tabs[i];
        let profile = &tab.current.profile;
        if let Status::Verify(fp) = &tab.status {
            let area = R::new(body.cx() - 296., body.cy() - 124., 592., 248.);
            panel(ui, area);
            title(
                ui,
                R::new(area.x + 24., area.y + 22., 544., 36.),
                "核对 SSH 主机指纹",
            );
            sub(
                ui,
                R::new(area.x + 24., area.y + 69., 544., 25.),
                &format!("首次连接 {}，请先与管理员核对", profile.endpoint()),
            );
            text(
                ui,
                R::new(area.x + 24., area.y + 110., 544., 30.),
                fp,
                15.,
                t.accent,
            );
            if btn(
                ui,
                R::new(area.right() - 245., area.bottom() - 66., 83., 38.),
                "取消",
            ) {
                if self.tabs[i].others.is_empty() {
                    self.close(i);
                } else {
                    self.tabs[i].close_lane();
                }
                return;
            }
            if primary(
                ui,
                R::new(area.right() - 152., area.bottom() - 66., 127., 38.),
                "信任并连接",
            ) {
                self.config
                    .fingerprints
                    .insert(profile.endpoint(), fp.clone());
                self.dirty = true;
                let res = tab.send(Input::Trust);
                tab.status = Status::Connecting;
                self.check(res);
            }
            return;
        }
        if matches!(tab.status, Status::Connecting) {
            ui.paint
                .text(body, "正在建立连接…", Text::new(16., t.muted).center());
            return;
        }
        if let Status::Closed(msg) = &tab.status {
            let note = R::new(body.x, body.y, body.w, 38.);
            fill(ui, note, 7., mix(t.background, GOLD, 0.09));
            text(
                ui,
                R::new(note.x + 12., note.y, note.w - 89., note.h),
                msg,
                13.,
                ink(t, GOLD),
            );
            if ghost(
                ui,
                R::new(note.right() - 70., note.y + 3., 66., 32.),
                "复制",
            ) {
                let s = msg.clone();
                self.copy(s);
                return;
            }
            body.y += 46.;
            body.h -= 46.;
        }
        if tab.mode == Mode::Files {
            self.files_view(ui, body);
            return;
        }
        if self.pin_history && body.w >= 760. && self.preview.is_none() {
            let region = R::new(body.right() - 230., body.y, 230., body.h);
            self.pinned(ui, region);
            body.w -= 246.;
        }
        let mode = self.tabs[i].mode;
        let inner = R::new(body.x, body.y, body.w, body.h - 81.);
        if mode == Mode::Screen {
            self.screen(ui, inner);
        } else {
            self.logs(ui, inner);
        }
        if self.page != Page::Session || self.preview.is_some() {
            return;
        }
        self.command_bar(ui, R::new(body.x, body.bottom() - 70., body.w, 70.));
    }
    fn pinned(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        panel(ui, r);
        bold(
            ui,
            R::new(r.x + 13., r.y + 10., 150., 27.),
            "命令历史",
            15.,
            t.text,
        );
        if icon_btn(ui, R::new(r.right() - 37., r.y + 9., 28., 28.), "close") {
            self.pin_history = false;
            return;
        }
        self.editor.field(
            ui,
            "pin",
            R::new(r.x + 10., r.y + 50., r.w - 20., 34.),
            &self.history_query,
            "搜索历史",
        );
        let list = R::new(r.x + 8., r.y + 94., r.w - 16., r.h - 102.);
        let items: Vec<_> = self
            .config
            .history
            .iter()
            .filter(|e| {
                e.command
                    .to_lowercase()
                    .contains(&self.history_query.to_lowercase())
            })
            .collect();
        let n = (list.h / 52.) as usize;
        scroll(
            ui,
            list,
            &mut self.history_scroll,
            items.len(),
            n,
            self.editor.mouse,
        );
        for (i, e) in items.iter().skip(self.history_scroll).take(n).enumerate() {
            let a = R::new(list.x, list.y + 52. * i as f32, list.w, 49.);
            if ui.clickable(a, |p, h, _| {
                if h {
                    p.rounded(a, 6., t.soft);
                }
                p.text(
                    R::new(a.x + 6., a.y + 3., a.w - 13., 23.),
                    &e.command,
                    Text::new(13., t.text),
                );
                p.text(
                    R::new(a.x + 6., a.y + 26., a.w - 13., 18.),
                    &format!("{}   {}", e.time, e.host),
                    Text::new(11., t.muted),
                );
            }) {
                let tab = &mut self.tabs[self.active];
                tab.draft = e.command.clone();
                tab.draft_backup = None;
                tab.suggest = None;
                self.editor.focus("draft");
            }
        }
    }
    fn command_bar(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        let tab = &self.tabs[self.active];
        if tab.status != Status::Live {
            return;
        }
        let raw = self.raw();
        self.editor.field(
            ui,
            "draft",
            R::new(r.x, r.y, r.w - 90., 40.),
            &tab.draft,
            "输入命令",
        );
        if primary(ui, R::new(r.right() - 80., r.y, 80., 40.), "执行") {
            let cmd = tab.draft.clone();
            let res = self.execute(&cmd);
            self.check(res);
            return;
        }
        let hint = if raw {
            format!("{} × {}", tab.size.0, tab.size.1)
        } else if tab.mode == Mode::Logs {
            format!("实时区  {} 行", tab.log.rows.len())
        } else {
            String::new()
        };
        sub(ui, R::new(r.x + 2., r.y + 47., r.w - 200., 24.), &hint);
        if ghost(ui, R::new(r.right() - 161., r.y + 45., 72., 26.), "粘贴") {
            let res = self.paste();
            self.check(res);
            return;
        }
        if ghost(ui, R::new(r.right() - 88., r.y + 45., 88., 26.), "命令历史") {
            if ui.bounds().w >= 1026. {
                self.pin_history ^= true;
            } else {
                self.page(Page::History);
            }
            return;
        }
        let tab = &self.tabs[self.active];
        if self.editor.focus == "draft" && (!tab.draft.is_empty() || tab.suggest.is_some()) {
            let options = self.choices();
            let selected = tab.suggest.unwrap_or(0);
            let first = selected.saturating_sub(3);
            let n = options.len().min(4);
            if n == 0 {
                return;
            }
            let area = R::new(
                r.x,
                r.y - 14. - n as f32 * 35.,
                r.w - 90.,
                n as f32 * 35. + 10.,
            );
            panel(ui, area);
            for (j, cmd) in options.iter().skip(first).take(n).enumerate() {
                let a = R::new(
                    area.x + 5.,
                    area.bottom() - 39. - j as f32 * 35.,
                    area.w - 10.,
                    33.,
                );
                if ui.clickable(a, |p, h, _| {
                    if h || selected == first + j {
                        p.rounded(a, 6., t.soft);
                    }
                    p.text(
                        R::new(a.x + 9., a.y, a.w - 18., a.h),
                        cmd,
                        Text::new(13., t.text),
                    );
                }) {
                    let t = &mut self.tabs[self.active];
                    t.draft = cmd.clone();
                    t.suggest = None;
                    t.draft_backup = None;
                    self.editor.focus("draft");
                }
            }
        }
    }
    fn cell(&self) -> (f32, f32) {
        let size = self.config.font_size as f32;
        ((size * 0.63).round(), size + self.config.spacing as f32)
    }
    pub fn select(&mut self, down: bool) {
        if self.page != Page::Session || self.preview.is_some() {
            return;
        }
        let (cw, ch) = self.cell();
        let [x, y] = self.editor.mouse;
        let tab = &mut self.tabs[self.active];
        let pos = (
            ((y - self.grid.y) / ch)
                .floor()
                .clamp(0., tab.size.1 as f32 - 1.) as u16,
            ((x - self.grid.x) / cw)
                .floor()
                .clamp(0., tab.size.0 as f32 - 1.) as u16,
        );
        if down {
            self.selecting = true;
            tab.selection = Some((pos, pos));
            self.editor.focus("");
        } else if let Some((_, end)) = &mut tab.selection {
            *end = pos;
        }
    }
    pub fn copy_screen(&mut self) {
        let tab = &mut self.tabs[self.active];
        let screen = tab.current.parser.screen();
        let s = if let Some((a, b)) = tab.current.selection.take().filter(|(a, b)| a != b) {
            let (start, end) = (a.min(b), a.max(b));
            screen.contents_between(start.0, start.1, end.0, end.1 + 1)
        } else {
            screen.contents()
        };
        self.copy(s);
    }
    fn screen(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        let fs = self.config.font_size as f32;
        let (cw, ch) = self.cell();
        let tab = &mut self.tabs[self.active];
        let area = r.inset(6.);
        let cols = (area.w / cw).floor().clamp(2., 500.) as u16;
        let rows = (area.h / ch).floor().clamp(2., 240.) as u16;
        tab.resize((cols, rows));
        self.grid = R::new(area.x, area.y, cols as f32 * cw, rows as f32 * ch);
        let scroll = ui.scroll_delta();
        if scroll != 0. && r.contains(self.editor.mouse) {
            if tab.parser.screen().alternate_screen() {
                let _ = tab.write(if scroll > 0. {
                    b"\x1b[A".to_vec()
                } else {
                    b"\x1b[B".to_vec()
                });
            } else {
                let screen = tab.parser.screen_mut();
                screen.set_scrollback(
                    screen
                        .scrollback()
                        .saturating_add_signed((scroll * 3.).round() as isize),
                );
            }
            tab.selection = None;
        }
        let screen = tab.parser.screen();
        let (cy, cx) = screen.cursor_position();
        let selection = tab.selection.filter(|(a, b)| a != b);
        for y in 0..rows.min(tab.size.1) {
            for x in 0..cols.min(tab.size.0) {
                let Some(cell) = screen.cell(y, x) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let wide = cell.is_wide();
                let rect = R::new(
                    area.x + cw * x as f32,
                    area.y + ch * y as f32,
                    if wide { 2. * cw } else { cw },
                    ch,
                );
                let mut fg = ansi(cell.fgcolor(), t.text);
                let mut bg = ansi(cell.bgcolor(), t.background);
                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if cell.dim() {
                    fg = mix(fg, bg, 0.38);
                }
                if selection.is_some_and(|(a, b)| a.min(b) <= (y, x) && (y, x) <= a.max(b)) {
                    bg = mix(t.background, t.accent, 0.36);
                }
                if bg != t.background {
                    fill(ui, rect, 0., bg);
                }
                if cell.has_contents() {
                    self.mono
                        .draw(&mut ui.paint, rect, cell.contents(), fs, fg, cell.bold());
                }
                if cell.underline() {
                    fill(ui, R::new(rect.x, rect.bottom() - 2., rect.w, 1.), 0., fg);
                }
            }
        }
        if !screen.hide_cursor()
            && screen.scrollback() == 0
            && self.editor.focus.is_empty()
            && tab.status == Status::Live
        {
            let x = area.x + cw * cx.min(cols - 1) as f32;
            let y = area.y + ch * cy.min(rows - 1) as f32;
            let caret = R::new(x, y, 2., ch);
            self.editor.ime_pos = caret;
            fill(ui, caret, 0., t.accent);
            if !self.editor.ime.is_empty() {
                let a = R::new(x + 2., y, area.right() - x - 2., ch);
                fill(ui, a, 0., t.soft);
                text(ui, a, &self.editor.ime, fs, t.accent);
            }
        }
        if screen.scrollback() > 0
            && screen.scrollback() == screen.scrollback_len()
            && tab.log.recording.is_some()
            && btn(
                ui,
                R::new(r.right() - 255., r.bottom() - 34., 122., 32.),
                "查看全部归档",
            )
        {
            self.open_tab_archive(false);
            return;
        }
        if screen.scrollback() > 0
            && button(
                ui,
                R::new(r.right() - 125., r.bottom() - 34., 120., 32.),
                "返回最新输出",
                4,
            )
        {
            tab.parser.screen_mut().set_scrollback(0);
        }
    }
    fn preview_view(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        let Some(lines) = &self.preview else {
            return;
        };
        panel(ui, r);
        let a = r.inset(16.);
        bold(
            ui,
            R::new(a.x, a.y, a.w, 26.),
            &format!("AI 美化   ·   预览 {} 行输出", lines.len()),
            16.,
            t.text,
        );
        sub(
            ui,
            R::new(a.x, a.y + 32., a.w, 25.),
            "仅发送下方内容和排版要求给 DSH，后续输出不会加入。",
        );
        let list = R::new(a.x, a.y + 70., a.w, a.h - 130.);
        fill(ui, list, 8., t.background);
        let rows: Vec<_> = lines
            .iter()
            .enumerate()
            .flat_map(|(i, (_, line))| {
                crate::library::wrap(line, ((list.w - 82.) / 14.) as usize)
                    .into_iter()
                    .enumerate()
                    .map(move |(n, value)| {
                        (
                            if n == 0 {
                                (i + 1).to_string()
                            } else {
                                String::new()
                            },
                            value,
                        )
                    })
            })
            .collect();
        let cap = ((list.h - 16.) / 22.) as usize;
        scroll(
            ui,
            list,
            &mut self.preview_scroll,
            rows.len(),
            cap,
            self.editor.mouse,
        );
        for (row, (num, content)) in rows.iter().skip(self.preview_scroll).take(cap).enumerate() {
            let y = list.y + 8. + row as f32 * 22.;
            sub(ui, R::new(list.x + 10., y, 42., 22.), num);
            text(
                ui,
                R::new(list.x + 58., y, list.w - 70., 22.),
                content,
                13.,
                t.text,
            );
        }
        self.editor.field(
            ui,
            "ai",
            R::new(a.x, a.bottom() - 40., a.w - 173., 38.),
            &self.preference,
            "排版要求（可选），如突出错误、对齐键值",
        );
        if ghost(
            ui,
            R::new(a.right() - 164., a.bottom() - 40., 56., 38.),
            "取消",
        ) {
            self.preview = None;
            self.editor.focus("");
        }
        if primary(
            ui,
            R::new(a.right() - 102., a.bottom() - 40., 102., 38.),
            "发送美化",
        ) {
            let result = self.start_ai();
            self.check(result);
        }
    }
    fn logs(&mut self, ui: &mut Ui, r: R) {
        if self.preview.is_some() {
            self.preview_view(ui, r);
            return;
        }
        let t = ui.theme;
        let log = &mut self.tabs[self.active].log;
        let x = r.x;
        let y = r.y;
        let end = r.right();
        let w = r.w - 367.;
        self.editor.field(
            ui,
            "filter",
            R::new(x, y, w, 34.),
            &log.query,
            "搜索输出或命令",
        );
        if button(
            ui,
            R::new(end - 359., y, 48., 34.),
            ".*",
            if log.regex { 4 } else { 0 },
        ) {
            log.regex ^= true;
            log.change_filter();
        }
        if button(
            ui,
            R::new(end - 304., y, 84., 34.),
            "仅匹配行",
            if self.config.filter_only_matching {
                4
            } else {
                0
            },
        ) {
            self.config.filter_only_matching ^= true;
            log.change_filter();
            self.dirty = true;
        }
        if button(
            ui,
            R::new(end - 213., y, 85., 34.),
            if self.config.plain_text {
                "原文"
            } else {
                "自动排版"
            },
            if self.config.plain_text { 0 } else { 4 },
        ) {
            self.config.plain_text ^= true;
            self.dirty = true;
        }
        if button(
            ui,
            R::new(end - 122., y, 122., 34.),
            &crate::filters::label(log.filter),
            if log.filter != 0 || self.chrome.levels {
                4
            } else {
                0
            },
        ) {
            self.chrome.levels ^= true;
        }
        let y = if self.chrome.levels {
            if crate::filters::levels(ui, R::new(x, y + 41., r.w, 31.), &mut log.filter) {
                log.change_filter();
            }
            y + 39.
        } else {
            y
        };
        let only = self.config.filter_only_matching;
        let mut results = match log.results(only) {
            Ok(p) => p,
            Err(_) => {
                text(
                    ui,
                    R::new(x, y + 48., r.w, 30.),
                    "正则表达式无效",
                    14.,
                    ink(t, RED),
                );
                return;
            }
        };
        let visible = &results.rows;
        let y = y + 44.;
        let marked = !log.marks.is_empty();
        let progress = log.ai.is_some();
        if button(
            ui,
            R::new(x, y, 93., 32.),
            if progress {
                "停止美化"
            } else {
                "AI 美化"
            },
            4,
        ) {
            if progress {
                log.ai = None;
            } else if !self.config.ai_enabled {
                self.page(Page::Settings);
                self.notice("请先开启 DSH 美化，再返回该会话");
                return;
            } else {
                match log.preview(visible) {
                    Ok(lines) => {
                        self.preview = Some(lines);
                        self.preview_scroll = 0;
                        self.editor.focus("ai");
                    }
                    Err(e) => self.notice(e.to_string()),
                }
                return;
            }
        }
        if btn(ui, R::new(x + 100., y, 65., 32.), "暂存") {
            let content = log
                .source()
                .into_iter()
                .map(|l| l.1)
                .collect::<Vec<_>>()
                .join("\n");
            if content.is_empty() {
                self.notice("没有可暂存的输出");
                return;
            }
            if content.len() > 256 * 1024 {
                self.notice("所选内容过长，请先导出");
                return;
            }
            let command = log.title();
            self.config.staging.insert(
                0,
                Entry {
                    command,
                    content,
                    host: self.tabs[self.active].profile.name.clone(),
                    time: Local::now().format("%m-%d %H:%M").to_string(),
                    ..Entry::default()
                },
            );
            self.config.staging.truncate(100);
            self.save();
            self.notice("已加入暂存区");
            return;
        }
        if marked
            && !self.config.plain_text
            && btn(
                ui,
                R::new(x + 172., y, 74., 32.),
                if log.styled { "关闭 AI" } else { "显示 AI" },
            )
        {
            log.styled ^= true;
        }
        let left = if marked && !self.config.plain_text {
            x + 254.
        } else {
            x + 178.
        };
        let mut status_x = left;
        if log.read.resume_filter.is_some() {
            if btn(ui, R::new(left, y, 84., 32.), "恢复筛选") {
                (log.query, log.filter) = log.read.resume_filter.take().unwrap();
                log.follow();
                self.editor.focus("filter");
                return;
            }
            status_x += 92.;
        } else if !log.query.is_empty() || log.filter != 0 {
            let pos = log
                .read
                .hit
                .and_then(|id| results.hits.binary_search(&id).ok())
                .map(|i| format!("{} / {}", i + 1, results.hits.len()))
                .unwrap_or_else(|| format!("{} 行命中", results.hits.len()));
            sub(ui, R::new(left, y, 88., 32.), &pos);
            if results.hits.len() > 1 && end - left >= 350. {
                if btn(ui, R::new(left + 87., y, 30., 32.), "↑") {
                    log.find_next(true);
                }
                if btn(ui, R::new(left + 121., y, 30., 32.), "↓") {
                    log.find_next(false);
                }
            }
            status_x += 161.;
        }
        if log.read.top.is_some() && end - status_x >= 278. {
            if button(ui, R::new(status_x, y, 78., 32.), "↓ 最新", 4) {
                log.follow();
                log.selected = None;
                log.reveal = true;
            }
        } else if end - status_x >= 285. {
            sub(
                ui,
                R::new(status_x, y, end - status_x - 200., 32.),
                &format!("{} 行   ·   {}", visible.len(), log.title()),
            );
        }
        if button(
            ui,
            R::new(end - 192., y, 72., 32.),
            "时间线",
            if log.timeline { 4 } else { 2 },
        ) {
            log.timeline ^= true;
            log.hover.clear();
            log.peek = None;
            self.editor.focus("");
        }
        if ghost(ui, R::new(end - 119., y, 58., 32.), "归档") {
            self.open_tab_archive(false);
            return;
        }
        if ghost(ui, R::new(end - 60., y, 60., 32.), "清屏") {
            log.reset();
            return;
        }
        let mut area = R::new(x, y + 43., r.w, r.bottom() - y - 43.);
        let mut tooltip = None;
        if log.timeline && r.w >= 500. {
            let width = (r.w * 0.24).clamp(166., 242.);
            let mut rail = R::new(area.right() - width, area.y, width, area.h);
            if log.truncated && log.recording.is_some() {
                if btn(
                    ui,
                    R::new(rail.x + 15., rail.y, rail.w - 21., 32.),
                    "查看全部命令  ›",
                ) {
                    self.open_tab_archive(true);
                    return;
                }
                rail.y += 44.;
                rail.h -= 44.;
            }
            let (clicked, tip) = log.rail(ui, rail, self.editor.mouse, visible);
            if log.expanded {
                return;
            }
            if clicked {
                self.editor.focus("");
            }
            tooltip = tip;
            area.w -= width + 12.;
        }
        if log.locate(visible) {
            // Restore the command's full geometry before anchoring the viewport.
            results = log.results(only).expect("the same or a cleared filter");
        }
        let visible = &results.rows;
        let pattern = &results.pattern;
        let end = area.right();
        let fs = self.config.font_size as f32;
        let h = fs + self.config.spacing as f32 + 5.;
        let cap = (area.h / h) as usize;
        let delta = if area.contains(self.editor.mouse) {
            (-ui.scroll_delta() * 3.).round() as isize
        } else {
            0
        };
        let previous = log.read.hit;
        log.seek_hit(&results, cap);
        if previous != log.read.hit {
            ui.request_redraw();
        }
        let max = visible.len().saturating_sub(cap);
        let was_paused = log.read.top.is_some();
        let first = log.first_row(visible, cap, delta);
        if was_paused != log.read.top.is_some() {
            ui.request_redraw();
        }
        if max > 0 {
            let size = (area.h * cap as f32 / visible.len() as f32).max(16.);
            fill(
                ui,
                R::new(
                    end - 3.,
                    area.y + (area.h - size) * first as f32 / max as f32,
                    3.,
                    size,
                ),
                1.5,
                t.border,
            );
        }
        if visible.is_empty() {
            sub(
                ui,
                R::new(x, area.y + 12., area.w, 36.),
                if log.rows.is_empty() {
                    "还没有完整输出行。交互式输入请切换到「终端」。"
                } else {
                    "没有匹配的日志。"
                },
            );
            return;
        }
        let mut copied = None;
        for (j, &i) in visible.iter().skip(first).take(cap).enumerate() {
            let row = &log.rows[i];
            let a = R::new(x, area.y + j as f32 * h, area.w - 8., h);
            let style = log
                .marks
                .get(&row.id)
                .copied()
                .filter(|_| log.styled && !self.config.plain_text);
            use crate::rich::{Kind, Render};
            let kind = match style {
                Some(Style::Code) => Kind::Code,
                Some(Style::Row) => Kind::Pair,
                Some(Style::Title) => Kind::Heading,
                None if !self.config.plain_text => row.kind,
                _ => Kind::Plain,
            };
            let color = ink(
                t,
                match style {
                    Some(Style::Error) => RED,
                    Some(Style::Warn) => GOLD,
                    Some(Style::Ok) => 0x9bb8ac,
                    Some(Style::Code | Style::Title) => BLUE,
                    _ => [
                        if self.config.light { 0xa4b7ce } else { t.muted },
                        GOLD,
                        RED,
                        BLUE,
                        0xa2a9bb,
                    ][row.level],
                },
            );
            let selected = log.selected == Some(row.unit);
            let hit = log.read.hit == Some(row.id);
            if row.heading {
                let folded =
                    log.folded.contains(&row.unit) && log.query.is_empty() && log.filter == 0;
                if ui.clickable(a.inset(1.), |p, hover, _| {
                    p.rounded(
                        a.inset(1.),
                        5.,
                        if hit {
                            mix(t.surface, ink(t, GOLD), 0.22)
                        } else if selected || hover {
                            mix(t.surface, t.accent, if selected { 0.20 } else { 0.11 })
                        } else {
                            t.soft
                        },
                    );
                    if selected {
                        p.rounded(R::new(x, a.y + 1., 3., h - 2.), 1., t.accent);
                    }
                    p.text(
                        R::new(x + 9., a.y, 86., h),
                        &crate::filters::clock(row),
                        Text::new(12., t.muted),
                    );
                    p.text(
                        R::new(x + 95., a.y, 35., h),
                        if folded { "+" } else { "−" },
                        Text::new(16., t.accent),
                    );
                    let mut label = R::new(x + 127., a.y, a.w - 135., h);
                    if i == 0
                        && let Some(next) = log.rows.get(1)
                        && next.id > row.id + 1
                    {
                        let gap = format!("前 {} 行已移出实时区", next.id - row.id - 1);
                        let font = Text::new(12., t.muted);
                        let width = p.measure(&gap, font) + 4.;
                        label.w -= width + 8.;
                        p.text(R::new(a.right() - width - 8., a.y, width, h), &gap, font);
                    }
                    matched_text(
                        p,
                        label,
                        &row.text,
                        Text::new(fs, t.accent).bold(),
                        pattern.as_ref(),
                        t,
                    );
                }) {
                    if log.query.is_empty() && log.filter == 0 {
                        if folded {
                            log.folded.remove(&row.unit);
                        } else {
                            log.folded.insert(row.unit);
                        }
                    }
                    log.peek = None;
                    log.reveal = true;
                    log.selected = Some(row.unit);
                }
                continue;
            }
            if icon_btn(ui, R::new(a.right() - 26., a.y + 1., 26., h - 2.), "arrow") {
                self.chrome.inspect = Some((row.text.clone(), kind, 0));
            }
            let body = R::new(x + 143., a.y, a.w - 174., h);
            let click = ui.clickable(R::new(a.x, a.y, a.w - 27., a.h), |p, hover, _| {
                if hover || style.is_some() || selected || hit {
                    let c = if hit {
                        mix(t.background, ink(t, GOLD), 0.16)
                    } else if hover {
                        t.soft
                    } else if selected {
                        mix(t.background, t.accent, 0.07)
                    } else {
                        mix(
                            t.background,
                            color,
                            if style == Some(Style::Title) {
                                0.10
                            } else {
                                0.055
                            },
                        )
                    };
                    p.rounded(a, 3., c);
                }
                if selected || style.is_some() {
                    p.rounded(
                        R::new(x, a.y, 2.5, h),
                        0.,
                        if selected { t.accent } else { color },
                    );
                }
                p.text(
                    R::new(x + 8., a.y, 70., h),
                    &crate::filters::clock(row),
                    Text::new(11.5, t.muted),
                );
                let tag = match style {
                    Some(Style::Ok) => "OK",
                    Some(Style::Title) => "TITLE",
                    Some(Style::Code) => "CODE",
                    Some(Style::Error) => "ERROR",
                    Some(Style::Warn) => "WARN",
                    _ if row.level == 0 => kind.badge().unwrap_or(LEVELS[0]),
                    _ => LEVELS[row.level],
                };
                badge(
                    p,
                    R::new(x + 78., a.cy() - 9., 53., 18.),
                    tag,
                    if row.level == 0 && kind.badge().is_some() {
                        kind.color(t)
                    } else {
                        color
                    },
                    t.background,
                );
                let fg = if matches!(
                    style,
                    Some(Style::Title | Style::Error | Style::Warn | Style::Ok)
                ) {
                    color
                } else {
                    t.text
                };
                if style.is_some() && kind == Kind::Plain {
                    matched_text(p, body, &row.text, Text::new(fs, fg), pattern.as_ref(), t);
                } else {
                    Render {
                        mono: &mut self.mono,
                        theme: t,
                        size: fs,
                        search: pattern.as_ref(),
                    }
                    .draw(p, body, &row.text, kind);
                }
            });
            if click {
                log.peek = None;
                log.reveal = true;
                log.selected = Some(row.unit);
                copied = Some(row.text.clone());
            }
        }
        if let Some(tip) = tooltip {
            log.tooltip(ui, area, tip);
        }
        if let Some(s) = copied {
            self.copy(s);
        }
    }
    fn files_view(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        let tab = &mut self.tabs[self.active];
        let width = (r.w - 16.) / 2.;
        let mut request = None;
        for (i, pane) in tab.files.panes.iter_mut().enumerate() {
            let remote = i == 1;
            let box_r = R::new(r.x + i as f32 * (width + 16.), r.y, width, r.h - 46.);
            panel(ui, box_r);
            let a = box_r.inset(12.);
            let x = a.x;
            let y = a.y;
            bold(
                ui,
                R::new(x, y, a.w - 155., 32.),
                if remote { "远端 · SFTP" } else { "本地" },
                16.,
                t.text,
            );
            if btn(ui, R::new(a.right() - 145., y, 78., 32.), "上一级")
                && let Some(path) = pane.path.parent()
            {
                request = Some(Request::List(remote, path.to_owned()));
            }
            if ghost(ui, R::new(a.right() - 62., y, 62., 32.), "刷新") {
                request = Some(Request::List(remote, pane.path.clone()));
            }
            sub(
                ui,
                R::new(x, y + 39., a.w, 28.),
                &pane.path.to_string_lossy(),
            );
            self.editor.field(
                ui,
                if remote { "right" } else { "left" },
                R::new(x, y + 75., a.w, 34.),
                &pane.query,
                "按文件名筛选",
            );
            let list = R::new(x, y + 120., a.w, a.h - 120.);
            let filtered: Vec<_> = pane
                .items
                .iter()
                .filter(|entry| {
                    entry
                        .name
                        .to_lowercase()
                        .contains(&pane.query.to_lowercase())
                })
                .collect();
            let cap = (list.h / 37.) as usize;
            scroll(
                ui,
                list,
                &mut pane.scroll,
                filtered.len(),
                cap,
                self.editor.mouse,
            );
            for (j, item) in filtered.into_iter().skip(pane.scroll).take(cap).enumerate() {
                let row = R::new(x, list.y + j as f32 * 37., a.w - 5., 35.);
                let path = pane.path.join(&item.name);
                if item.dir {
                    if ui.clickable(row, |p, h, _| {
                        if h {
                            p.rounded(row, 5., t.soft);
                        }
                        icon(p, "folder", x + 12., row.cy(), ink(t, BLUE));
                        p.text(
                            R::new(x + 32., row.y, row.w - 36., row.h),
                            &item.name,
                            Text::new(13.5, t.text),
                        );
                    }) {
                        request = Some(Request::List(remote, path));
                    }
                } else {
                    text(
                        ui,
                        R::new(x + 6., row.y, row.w - 144., 35.),
                        &item.name,
                        13.,
                        t.text,
                    );
                    sub(
                        ui,
                        R::new(row.right() - 135., row.y, 75., 35.),
                        &format!("{} KiB", item.bytes.div_ceil(1024)),
                    );
                    if button(
                        ui,
                        R::new(row.right() - 56., row.y + 3., 56., 28.),
                        if remote { "下载" } else { "上传" },
                        4,
                    ) {
                        request = Some(Request::Copy {
                            upload: !remote,
                            from: path,
                            to: Default::default(),
                        });
                    }
                }
            }
        }
        let status = if tab.files.status.is_empty() {
            "传输到另一栏的当前目录，保留同名文件。"
        } else {
            &tab.files.status
        };
        sub(
            ui,
            R::new(r.x, r.bottom() - 34., r.w, 28.),
            &format!("队列 {}   ·   {status}", tab.files.pending),
        );
        if let Some(mut req) = request {
            if let Request::Copy { upload, to, .. } = &mut req {
                *to = tab.files.panes[*upload as usize].path.clone();
            }
            let result = tab.request(req);
            self.check(result);
        }
    }
}
fn ansi(color: vt100::Color, default: u32) -> u32 {
    const COLORS: [u32; 16] = [
        0x252a33, 0xcf908d, 0x94b69b, 0xc5ae87, 0x91a8c3, 0xb5a2c0, 0x8eb5ba, 0xd4dbe5, 0x7a8497,
        0xe2aaa5, 0xaccdb1, 0xe0c8a1, 0xb3c5dd, 0xcbb9d7, 0xa8ced4, 0xffffff,
    ];
    match color {
        vt100::Color::Default => default,
        vt100::Color::Rgb(r, g, b) => u32::from_be_bytes([0, r, g, b]),
        vt100::Color::Idx(i @ 0..16) => COLORS[i as usize],
        vt100::Color::Idx(i @ 232..) => ((i as u32 - 232) * 10 + 8) * 0x010101,
        vt100::Color::Idx(n) => {
            let i = n - 16;
            let channel = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
            u32::from_be_bytes([0, channel(i / 36), channel((i / 6) % 6), channel(i % 6)])
        }
    }
}
