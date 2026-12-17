use crate::{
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
            Status::Connecting if tab.reconnecting => "重连中…",
            Status::Connecting => "连接中",
            Status::Verify(_) => "待确认",
        };
        let color = if live { t.accent } else { ink(t, GOLD) };
        let desc = if !live {
            status.to_string()
        } else if self.archive.error.is_some() {
            "归档异常".into()
        } else {
            match profile.protocol {
                Protocol::Local => {
                    if tab.log.recording.is_some() {
                        String::new()
                    } else {
                        "未归档".into()
                    }
                }
                Protocol::Telnet => profile.endpoint(),
                Protocol::Ssh => profile.account(),
            }
        };
        let right = r.right() - if ssh { 270. } else { 197. } - if live { 0. } else { 100. };
        let title_width = (ui.paint.measure(&tab.title, Text::new(17., t.text).bold()) + 4.)
            .min((right - r.x - 48.) * 0.65);
        ui.paint.circle(
            r.x + 24.,
            r.y + 30.,
            4.,
            if live { ink(t, 0x9bb8ac) } else { color },
        );
        bold(
            ui,
            R::new(r.x + 37., r.y, title_width, 60.),
            &tab.title,
            17.,
            t.text,
        );
        let left = r.x + title_width + 51.;
        let issues = tab.log.counts[1] + tab.log.counts[2];
        let warn = issues > 0 && tab.mode == Mode::Logs;
        let width = if warn { 103. } else { 0. };
        sub(
            ui,
            R::new(left, r.y, (right - left - width).max(0.), 60.),
            &desc,
        );
        if warn {
            let a = R::new(right - 94., r.y + 14., 102., 32.);
            let c = ink(t, if tab.log.counts[2] > 0 { RED } else { GOLD });
            if ui.clickable(a, |p, h, _| {
                p.rounded(a, 7., mix(t.background, c, if h { 0.19 } else { 0.105 }));
                p.text(a, &format!("异常 {issues}  ›"), Text::new(13., c).center());
            }) {
                tab.log.problem(false);
                self.editor.focus("");
            }
        }
        let modes = if ssh {
            &["终端", "日志", "文件"][..]
        } else {
            &["终端", "日志"][..]
        };
        let mut index = tab.mode as usize;
        let mw = 75. * modes.len() as f32;
        if !matches!(tab.status, Status::Verify(_) | Status::Connecting)
            && ui.at(
                R::new(
                    r.right() - mw - if live { 18. } else { 120. },
                    r.y + 12.,
                    mw,
                    36.,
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
                R::new(r.right() - 102., r.y + 12., 82., 36.),
                "重新连接",
            )
        {
            self.reconnect();
            return;
        }
        rule(ui, R::new(r.x, r.y + 59., r.w, 1.));
        let mut body = R::new(r.x + 18., r.y + 74., r.w - 36., r.h - 90.);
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
                if self.tabs[i].reconnecting {
                    self.tabs[i].cancel_reconnect();
                } else if self.tabs[i].others.is_empty() {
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
        if matches!(tab.status, Status::Connecting) && !tab.reconnecting {
            ui.paint
                .text(body, "正在建立连接…", Text::new(16., t.muted).center());
            return;
        }
        if let Some(input) = &tab.current.retry_input {
            let (hint, message) = if profile.auth == crate::config::Auth::Key {
                ("私钥口令", "请检查私钥或输入口令，按 Enter 重连")
            } else {
                ("SSH 密码", "请输入 SSH 密码，按 Enter 重连")
            };
            let width = (body.w * 0.43).min(310.);
            text(
                ui,
                R::new(body.x, body.y, body.w - width - 94., 38.),
                message,
                13.,
                ink(t, GOLD),
            );
            self.editor.field(
                ui,
                "retry_secret",
                R::new(body.right() - width, body.y, width, 38.),
                input,
                hint,
            );
            if ghost(
                ui,
                R::new(body.right() - width - 86., body.y + 3., 80., 32.),
                "复制详情",
            ) && let Status::Closed(msg) = &tab.status
            {
                let msg = msg.clone();
                self.copy(msg);
                return;
            }
            body.y += 46.;
            body.h -= 46.;
        } else if let Status::Closed(msg) = &tab.status {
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
        if self.pin_history && body.w >= 760. {
            let region = R::new(body.right() - 230., body.y, 230., body.h);
            self.pinned(ui, region);
            body.w -= 246.;
        }
        let mode = self.tabs[i].mode;
        let inner = R::new(
            body.x,
            body.y,
            body.w,
            if live { body.h - 53. } else { body.h },
        );
        if mode == Mode::Screen {
            self.screen(ui, inner);
        } else {
            self.logs(ui, inner);
        }
        if self.page != Page::Session {
            return;
        }
        self.command_bar(ui, R::new(body.x, body.bottom() - 40., body.w, 40.));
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
        self.bars
            .list(ui, list, &mut self.history_scroll, items.len(), n);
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
        // Stage the fixed command for review only. Never inject shell input
        // in response to remote output or replace an existing draft.
        let hint =
            tab.locale_hint && tab.draft.is_empty() && !tab.parser.screen().alternate_screen();
        if hint && btn(ui, R::new(r.x, r.y, 164., 40.), "填入 UTF-8 修复命令") {
            let tab = &mut self.tabs[self.active];
            tab.locale_hint = false;
            tab.draft = "export LC_ALL=C.UTF-8; locale charmap".into();
            tab.suggest = None;
            tab.draft_backup = None;
            self.editor.focus("draft");
            return;
        }
        let offset = if hint { 172. } else { 0. };
        self.editor.field(
            ui,
            "draft",
            R::new(r.x + offset, r.y, r.w - 166. - offset, 40.),
            &tab.draft,
            "输入命令",
        );
        if primary(ui, R::new(r.right() - 80., r.y, 80., 40.), "执行") {
            let cmd = tab.draft.clone();
            let res = self.execute(&cmd);
            self.check(res);
            return;
        }
        if icon_btn(ui, R::new(r.right() - 160., r.y + 2., 32., 36.), "paste") {
            self.editor.focus("draft");
            let res = self.paste();
            self.check(res);
            return;
        }
        if icon_btn(ui, R::new(r.right() - 124., r.y + 2., 32., 36.), "history") {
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
                r.w - 166.,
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
        if self.page != Page::Session {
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
        use crate::colors::Role;
        let colors = self.config.colors();
        let mut t = ui.theme;
        t.text = colors.get(Role::Terminal, t.text);
        t.background = colors.get(Role::Background, t.background);
        if t.background != ui.theme.background {
            fill(ui, r, 7., t.background);
        }
        let selection_color = colors.get(Role::Selection, mix(t.background, t.accent, 0.36));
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
        if !screen.alternate_screen() {
            let history = screen.scrollback_len();
            let current = history - screen.scrollback();
            let track = R::new(r.x, r.y, r.w + 2., r.h);
            let first = self
                .bars
                .position(track, current, history + rows as usize, rows as usize);
            if first != current {
                tab.parser.screen_mut().set_scrollback(history - first);
                tab.selection = None;
            }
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
                    bg = selection_color;
                }
                if bg != t.background {
                    fill(ui, rect, 0., bg);
                }
                if cell.has_contents() {
                    self.mono.draw_styled(
                        &mut ui.paint,
                        rect,
                        cell.contents(),
                        fs,
                        fg,
                        crate::mono::Face {
                            bold: cell.bold(),
                            italic: cell.italic(),
                        },
                    );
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
            fill(ui, caret, 0., colors.get(Role::Cursor, t.accent));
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
    fn logs(&mut self, ui: &mut Ui, r: R) {
        let colors = self.config.colors();
        let t = colors.logs(ui.theme);
        let log = &mut self.tabs[self.active].log;
        let (x, y, end) = (r.x, r.y, r.right());
        let filtered = log.filter != 0 || !log.query.is_empty();
        let reading = log.read.top.is_some() || log.read.paused.is_some();
        let search_controls = if filtered || log.read.resume_filter.is_some() {
            134.
        } else {
            0.
        };
        let actions = end - 239.;
        let fold_width = if r.w - search_controls > 472. {
            87.
        } else {
            58.
        };
        let search_end = actions - search_controls - fold_width - 8.;
        let label = match (log.all_folded(), fold_width > 60.) {
            (true, true) => "全部展开",
            (true, false) => "展开",
            (false, true) => "全部折叠",
            (false, false) => "折叠",
        };
        if ghost(
            ui,
            R::new(actions - fold_width, y, fold_width - 5., 35.),
            label,
        ) {
            log.toggle_groups();
            self.editor.focus("");
            ui.request_redraw();
        }
        self.editor.field(
            ui,
            "filter",
            R::new(x, y, search_end - x, 35.),
            &log.query,
            "搜索日志",
        );
        if button(
            ui,
            R::new(actions, y, 72., 35.),
            if log.filter != 0 {
                "已筛选"
            } else {
                "筛选"
            },
            if self.chrome.levels
                || log.filter != 0
                || log.regex
                || self.config.filter_only_matching
            {
                4
            } else {
                0
            },
        ) {
            self.chrome.levels ^= true;
            log.more = false;
        }
        let added = log.paused_count();
        let follow = if added > 999 {
            "最新 999+".to_string()
        } else if added > 0 {
            format!("最新 +{added}")
        } else if reading {
            "↓ 最新".into()
        } else {
            "暂停".into()
        };
        if button(
            ui,
            R::new(actions + 79., y, 106., 35.),
            &follow,
            if reading { 4 } else { 2 },
        ) {
            log.toggle_follow();
            self.editor.focus("");
        }
        if icon_btn(ui, R::new(end - 42., y + 1., 42., 33.), "more") {
            log.more ^= true;
            self.chrome.levels = false;
        }
        let mut top = y + 46.;
        if self.chrome.levels {
            let narrow = r.w < 692.;
            let level_width = if narrow { r.w } else { r.w - 174. };
            if crate::filters::levels(ui, R::new(x, top, level_width, 30.), &mut log.filter) {
                log.change_filter();
            }
            if narrow {
                top += 37.;
            }
            let anchor = if narrow { x } else { end - 164. };
            if button(
                ui,
                R::new(anchor, top, 54., 30.),
                ".*",
                if log.regex { 4 } else { 0 },
            ) {
                log.regex ^= true;
                log.change_filter();
            }
            if button(
                ui,
                R::new(anchor + 60., top, 104., 30.),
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
            top += 41.;
        }
        if log.more {
            let width = ((r.w - 30.) / 6.).min(115.);
            let start = end - 6. * width - 30.;
            let cell = |i: f32| R::new(start + i * (width + 6.), top, width, 31.);
            if btn(
                ui,
                cell(0.),
                if self.config.plain_text {
                    "自动排版"
                } else {
                    "切换原文"
                },
            ) {
                self.config.plain_text ^= true;
                self.dirty = true;
                log.more = false;
                return;
            }
            if btn(
                ui,
                cell(1.),
                if log.timeline {
                    "隐藏时间线"
                } else {
                    "显示时间线"
                },
            ) {
                log.timeline ^= true;
                log.hover.clear();
                log.peek = None;
                self.editor.focus("");
                log.more = false;
                return;
            }
            let copy = btn(ui, cell(2.), "复制本组");
            if btn(ui, cell(3.), "暂存本组") || copy {
                log.more = false;
                let content = match log.group_text(if copy { 4 * 1024 * 1024 } else { 256 * 1024 })
                {
                    Ok(v) => v,
                    Err(e) => {
                        self.notice(e.to_string());
                        return;
                    }
                };
                if copy {
                    self.copy(content);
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
                        ..Default::default()
                    },
                );
                self.config.staging.truncate(100);
                self.save();
                self.notice("已加入暂存区");
                return;
            }
            if btn(ui, cell(4.), "查看归档") {
                log.more = false;
                self.open_tab_archive(false);
                return;
            }
            if danger(ui, cell(5.), "清屏") {
                log.reset();
                return;
            }
            top += 42.;
        }
        let only = self.config.filter_only_matching;
        let mut results = match log.results(only) {
            Ok(p) => p,
            Err(_) => {
                text(
                    ui,
                    R::new(x, top, r.w, 30.),
                    "正则表达式无效",
                    14.,
                    ink(t, RED),
                );
                return;
            }
        };
        let visible = &results.rows;
        let left = search_end + 6.;
        if log.read.resume_filter.is_some() {
            if btn(ui, R::new(left, y, 128., 35.), "恢复筛选") {
                (log.query, log.filter) = log.read.resume_filter.take().unwrap();
                log.follow();
                self.editor.focus("filter");
                return;
            }
        } else if filtered {
            let count = results.hits.len();
            let pos = log
                .read
                .hit
                .and_then(|id| results.hits.binary_search(&id).ok())
                .map(|i| format!("{}/{count}", i + 1))
                .unwrap_or_else(|| format!("{count} 行"));
            sub(ui, R::new(left + 4., y, 71., 35.), &pos);
            if count > 0 {
                if ghost(ui, R::new(left + 74., y, 29., 35.), "↑") {
                    log.find_next(true);
                }
                if ghost(ui, R::new(left + 103., y, 29., 35.), "↓") {
                    log.find_next(false);
                }
            }
        }
        let mut area = R::new(x, top, r.w, r.bottom() - top);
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
            let (clicked, tip) = log.rail(ui, rail, &mut self.bars, visible);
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
        let fs = self.config.font_size as f32;
        let h = fs + self.config.spacing as f32 + 5.;
        let full_cap = ((area.h / h) as usize).max(1);
        let previous = log.read.hit;
        let folded = log.folded.len();
        log.seek_hit(&results, full_cap);
        if folded != log.folded.len() {
            results = log
                .results(only)
                .expect("same valid search after expanding a hit");
        }
        if previous != log.read.hit {
            ui.request_redraw();
        }
        let pattern = &results.pattern;
        let mut layout = results.layout.borrow_mut();
        let columns = ((area.w - 182.) / crate::rich::cell_width(fs)).floor() as usize;
        layout.live(
            columns,
            &results.rows,
            &log.rows,
            &mut log.read.breaks,
            &log.folded,
        );
        let logical = log.visible_while_paused(&results.rows);
        let visible = if logical.len() == results.rows.len() {
            &layout.parts[..]
        } else {
            let limit = logical.last().map_or(0, |&last| {
                layout.parts.partition_point(|part| part.index <= last)
            });
            &layout.parts[..limit]
        };
        // A sticky label takes one row only when the last viewport begins
        // inside a group. This keeps the final line and scrollbar reachable.
        let needs_header =
            |part: &crate::wrapping::Piece| !part.is_label() && !log.rows[part.index].heading;
        let at_tail = visible.len().saturating_sub(full_cap);
        let reserve = full_cap > 1 && visible.get(at_tail).is_some_and(needs_header);
        let cap = full_cap - usize::from(reserve);
        let delta = if area.contains(self.editor.mouse) {
            (-ui.scroll_delta() * 3.).round() as isize
        } else {
            0
        };
        let was_paused = log.read.top.is_some();
        let current = log.first_piece(visible, cap, delta);
        let first = self.bars.position(area, current, visible.len(), cap);
        if first != current {
            // Anchor the exact wrapped fragment just as wheel scrolling does.
            log.first_piece(visible, cap, first as isize - current as isize);
        }
        if was_paused != log.read.top.is_some() {
            ui.request_redraw();
        }
        if visible.is_empty() {
            sub(
                ui,
                R::new(x, area.y + 12., area.w, 36.),
                if log.read.paused.is_some() {
                    "已暂停显示新输出"
                } else if log.rows.is_empty() {
                    "等待输出"
                } else {
                    "没有匹配的日志。"
                },
            );
            return;
        }
        let mut copied = None;
        let mut highlights = if self.config.plain_text {
            crate::rich::Highlights::default()
        } else {
            crate::rich::Highlights::new(&self.keywords)
        }
        .colors(colors);
        let start = visible[first];
        let sticky = if !start.is_label() && !log.rows[start.index].heading && full_cap > 1 {
            let unit = log.rows[start.index].unit;
            log.rows
                .binary_search_by_key(&unit, |row| row.id)
                .ok()
                .map(crate::wrapping::Piece::label)
        } else {
            None
        };
        let pinned = usize::from(sticky.is_some());
        for (j, part) in sticky
            .into_iter()
            .chain(visible[first..].iter().copied())
            .take(full_cap)
            .enumerate()
        {
            let i = part.index;
            let row = &log.rows[i];
            let head = part.is_label() || part.start == 0 || j == pinned;
            let a = R::new(x, area.y + j as f32 * h, area.w - 8., h);
            use crate::rich::{Kind, Render};
            let kind = if self.config.plain_text || !row.spans.is_empty() {
                Kind::Raw
            } else {
                row.kind
            };
            let color = colors.level(row.level, t);
            let selected = log.selected == Some(row.unit);
            let hit = log.read.hit == Some(row.id) || log.read.issue == Some(row.id);
            if row.heading || part.is_label() {
                let folded = log.folded.contains(&row.unit);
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
                    if head {
                        let gap = log
                            .rows
                            .get(1)
                            .filter(|next| i == 0 && next.id > row.id + 1);
                        let stamp = gap.map_or_else(
                            || format!("T{} · {}", row.lane, &row.time()[..5]),
                            |next| format!("已移出 {} 行", next.id - row.id - 1),
                        );
                        p.text(R::new(x + 9., a.y, 90., h), &stamp, Text::new(12., t.muted));
                        p.text(
                            R::new(x + 105., a.y, 21., h),
                            if folded { "+" } else { "−" },
                            Text::new(16., t.accent),
                        );
                    }
                    let label = R::new(x + 143., a.y, a.w - 174., h);
                    let command = row.label();
                    let range = if part.is_label() {
                        0..command.len()
                    } else {
                        part.mark(p, label, row.text.len(), mix(t.soft, t.accent, 0.56));
                        part.range()
                    };
                    Render {
                        mono: &mut self.mono,
                        theme: t,
                        size: fs,
                        search: pattern.as_ref(),
                        highlights: &mut highlights,
                    }
                    .draw_command(p, label, command, range);
                }) {
                    if folded {
                        log.folded.remove(&row.unit);
                    } else {
                        log.folded.insert(row.unit);
                    }
                    if j == 0 {
                        log.read.top = Some(row.unit);
                        log.read.offset = crate::wrapping::LABEL_OFFSET;
                    }
                    ui.request_redraw();
                    log.peek = None;
                    log.reveal = true;
                    log.selected = Some(row.unit);
                }
                continue;
            }
            if ui.clickable(R::new(a.right() - 26., a.y, 26., h), |p, hover, _| {
                if hover || a.contains(self.editor.mouse) {
                    icon(
                        p,
                        "arrow",
                        a.right() - 13.,
                        a.cy(),
                        if hover { t.accent } else { t.muted },
                    );
                }
            }) {
                self.chrome.inspect = Some((row.text.clone(), kind, 0, row.spans.clone()));
            }
            let prev = (j > pinned)
                .then(|| &visible[first + j - pinned - 1])
                .filter(|p| !p.is_label())
                .map(|p| &log.rows[p.index]);
            let same_time =
                prev.is_some_and(|old| old.lane == row.lane && old.timestamp == row.timestamp);
            let repeated = prev.is_some_and(|old| {
                !old.heading
                    && old.unit == row.unit
                    && old.lane == row.lane
                    && old.level == row.level
                    && (self.config.plain_text || old.kind == row.kind)
            });
            let body = R::new(x + 143., a.y, a.w - 174., h);
            let click = ui.clickable(R::new(a.x, a.y, a.w - 27., a.h), |p, hover, _| {
                if hover || selected || hit {
                    let c = if hit {
                        mix(t.background, ink(t, GOLD), 0.16)
                    } else if hover {
                        t.soft
                    } else {
                        mix(t.background, t.accent, 0.07)
                    };
                    p.rounded(R::new(a.x, a.y, a.w - 27., a.h), 3., c);
                }
                if selected || hit {
                    p.rounded(
                        R::new(x, a.y, 2.5, h),
                        0.,
                        if hit { ink(t, GOLD) } else { t.accent },
                    );
                }
                let highlight =
                    hover || hit || a.contains(self.editor.mouse) || matches!(row.level, 1 | 2);
                if head && (highlight || !same_time) {
                    p.text(
                        R::new(x + 8., a.y, 70., h),
                        &crate::filters::clock(row),
                        Text::new(12., t.muted),
                    );
                }
                if head && (highlight || !repeated) {
                    let tag = if row.level == 0 {
                        kind.badge().unwrap_or(LEVELS[0])
                    } else {
                        LEVELS[row.level]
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
                }
                part.mark(p, body, row.text.len(), mix(t.background, t.accent, 0.65));
                Render {
                    mono: &mut self.mono,
                    theme: t,
                    size: fs,
                    search: pattern.as_ref(),
                    highlights: &mut highlights,
                }
                .draw_range(p, body, &row.text, kind, part.range(), &row.spans);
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
            self.bars
                .list(ui, list, &mut pane.scroll, filtered.len(), cap);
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
pub(crate) fn ansi(color: vt100::Color, default: u32) -> u32 {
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
