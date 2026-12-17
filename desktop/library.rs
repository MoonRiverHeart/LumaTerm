use crate::{
    app::{App, Confirm, Page},
    command::{Layout as CommandLayout, preview},
    config::Entry,
    widgets::*,
};
use luma_ui::{Ui, mix};

impl App {
    pub fn library(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        let is_cmd = self.page == Page::Commands;
        let is_stage = self.page == Page::Staging;
        let label = match self.page {
            Page::Commands => "快捷命令",
            Page::History => "命令历史",
            _ => "暂存区",
        };
        if self.show_template || self.detail.is_some() {
            title(ui, R::new(r.x, r.y, r.w, 38.), label);
        } else {
            let pages = [Page::Commands, Page::History, Page::Staging];
            let mut idx = pages.iter().position(|p| *p == self.page).unwrap_or(0);
            if ui.at(R::new(r.x, r.y, 304., 38.), |ui| {
                ui.segmented(&["快捷命令", "命令历史", "暂存区"], &mut idx)
            }) {
                self.page(pages[idx]);
                return;
            }
        }
        if self.show_template {
            if ghost(ui, R::new(r.right() - 84., r.y, 84., 38.), "返回") {
                self.show_template = false;
            }
            for (i, (k, name, v)) in [
                ("title", "名称", &self.template.name),
                ("category", "分类", &self.template.group),
            ]
            .into_iter()
            .enumerate()
            {
                let y = r.y + 68. + i as f32 * 86.;
                sub(ui, R::new(r.x, y, r.w, 23.), name);
                self.editor
                    .field(ui, k, R::new(r.x, y + 28., r.w, 38.), v, "");
            }
            let input = CommandLayout::new(&self.template.command, r.w);
            sub(ui, R::new(r.x, r.y + 240., r.w, 23.), "命令");
            let rect = R::new(r.x, r.y + 268., r.w, input.height());
            input.draw(
                ui,
                rect,
                ("cmd", &self.template.command),
                &mut self.editor,
                &mut self.bars,
                &mut self.mono,
            );
            if primary(ui, R::new(r.x, rect.bottom() + 36., 112., 38.), "保存命令") {
                let result = self.template_save();
                self.check(result);
            }
            return;
        }
        if let Some(i) = self.detail {
            let e = &self.config.staging[i];
            bold(
                ui,
                R::new(r.x, r.y + 58., r.w, 32.),
                &preview(&e.command),
                16.,
                t.text,
            );
            if btn(ui, R::new(r.right() - 162., r.y, 74., 36.), "复制") {
                self.copy(e.content.clone());
                return;
            }
            if ghost(ui, R::new(r.right() - 80., r.y, 80., 36.), "返回") {
                self.detail = None;
                return;
            }
            let list = R::new(r.x, r.y + 105., r.w, r.h - 105.);
            let lines = wrap(&e.content, (r.w / 9.) as usize);
            let n = (list.h / 24.) as usize;
            self.bars
                .list(ui, list, &mut self.detail_scroll, lines.len(), n);
            for (i, line) in lines.iter().skip(self.detail_scroll).take(n).enumerate() {
                text(
                    ui,
                    R::new(r.x, list.y + i as f32 * 24., list.w - 6., 24.),
                    line,
                    14.,
                    t.text,
                );
            }
            return;
        }
        if is_cmd {
            if primary(ui, R::new(r.right() - 110., r.y, 110., 38.), "＋  新建命令") {
                self.edit_template = None;
                self.template = Entry::default();
                self.show_template = true;
                self.editor.focus("title");
            }
        } else if danger(ui, R::new(r.right() - 88., r.y, 88., 36.), "清空") {
            self.confirm = Some(Confirm::Clear);
        }
        self.editor.field(
            ui,
            "query",
            R::new(r.x, r.y + 58., r.w, 38.),
            &self.query,
            if is_stage {
                "搜索命令或暂存内容"
            } else {
                "搜索命令、分类或主机"
            },
        );
        let list = R::new(r.x, r.y + 117., r.w, r.h - 117.);
        let entries = match self.page {
            Page::Commands => &mut self.config.commands,
            Page::History => &mut self.config.history,
            _ => &mut self.config.staging,
        };
        let q = self.query.to_lowercase();
        let mut ids: Vec<_> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                q.is_empty()
                    || [&e.command, &e.group, &e.host, &e.name, &e.content]
                        .iter()
                        .any(|v| v.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect();
        ids.sort_by_key(|&i| !entries[i].pinned);
        if ids.is_empty() {
            sub(
                ui,
                R::new(r.x, list.y, r.w, 42.),
                if !q.is_empty() {
                    "没有匹配的记录"
                } else if is_cmd {
                    "添加常用命令后，可以在会话的命令栏中补全。"
                } else if is_stage {
                    "在会话的日志中选中命令，然后点击「暂存」。"
                } else {
                    "在底部命令栏执行的命令会显示在这里。"
                },
            );
            return;
        }
        let cap = (list.h / 68.) as usize;
        self.bars.list(ui, list, &mut self.scroll, ids.len(), cap);
        for (row, &i) in ids.iter().skip(self.scroll).take(cap).enumerate() {
            let e = &mut entries[i];
            let a = R::new(list.x, list.y + row as f32 * 68., list.w - 8., 66.);
            let right = a.right();
            let label = if is_cmd {
                format!("{}    {}", e.group, e.name)
            } else {
                format!(
                    "{}    {}   {}   {}",
                    e.host,
                    e.time,
                    e.exit_code
                        .map_or_else(String::new, |v| format!("exit {v}")),
                    e.duration
                )
            };
            let shown = if is_stage && e.command.is_empty() {
                &e.name
            } else {
                &e.command
            };
            let pin = if e.pinned { "★" } else { "☆" };
            if ghost(ui, R::new(a.x, a.cy() - 15., 34., 30.), pin) {
                e.pinned ^= true;
                self.dirty = true;
            }
            bold(
                ui,
                R::new(a.x + 40., a.y + 7., a.w - 350., 26.),
                &preview(shown),
                14.,
                t.text,
            );
            sub(ui, R::new(a.x + 40., a.y + 33., a.w - 346., 23.), &label);
            if ghost(
                ui,
                R::new(right - 300., a.cy() - 16., 54., 32.),
                if is_stage {
                    "查看"
                } else if is_cmd {
                    "编辑"
                } else {
                    "收藏"
                },
            ) {
                if is_stage {
                    self.detail = Some(i);
                    self.detail_scroll = 0;
                } else if is_cmd {
                    self.template = e.clone();
                    self.edit_template = Some(i);
                    self.show_template = true;
                    self.editor.focus("title");
                } else {
                    let mut entry = e.clone();
                    entry.name = preview(&entry.command).into_owned();
                    self.config.commands.insert(0, entry);
                    self.save();
                    self.notice("已加入快捷命令");
                }
                return;
            }
            if ghost(ui, R::new(right - 243., a.cy() - 16., 54., 32.), "复制") {
                let data = if is_stage {
                    e.content.clone()
                } else {
                    e.command.clone()
                };
                self.copy(data);
                return;
            }
            if btn(ui, R::new(right - 183., a.cy() - 16., 58., 32.), "填入") {
                let cmd = e.command.clone();
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.draft = cmd;
                    tab.draft_backup = None;
                    tab.suggest = None;
                    self.page(Page::Session);
                    self.set_mode(crate::terminal::Mode::Screen);
                    self.editor.focus("draft");
                } else {
                    self.notice("请先打开终端");
                }
                return;
            }
            if button(ui, R::new(right - 117., a.cy() - 16., 60., 32.), "执行", 4) {
                let cmd = e.command.clone();
                let result = self.execute(&cmd);
                if result.is_ok() {
                    self.page(Page::Session);
                    self.set_mode(crate::terminal::Mode::Screen);
                    self.editor.focus("draft");
                }
                self.check(result);
                return;
            }
            if icon_btn(ui, R::new(right - 41., a.cy() - 16., 32., 32.), "close") {
                entries.remove(i);
                self.save();
                return;
            }
            rule(ui, R::new(a.x, a.bottom(), a.w, 1.));
        }
    }
    pub fn settings(&mut self, ui: &mut Ui, r: R) {
        if self.picker.is_some() {
            return self.color_settings(ui, r);
        }
        title(ui, R::new(r.x, r.y, r.w, 36.), "偏好设置");
        let left = r.x;
        let right = r.right();
        let y = r.y + 48.;
        let w = (r.w * 0.5 - 28.).min(370.);
        let cfg = &mut self.config;
        if ui.at(R::new(r.right() - 168., r.y + 4., 168., 30.), |ui| {
            ui.switch("切换动画", &mut cfg.animations)
        }) {
            self.dirty = true;
        }
        let mut light = cfg.palette;
        sub(ui, R::new(left, y, w, 25.), "界面主题");
        if ui.at(R::new(left, y + 30., w, 38.), |ui| {
            ui.segmented(&["潮汐", "石墨", "星云", "晴空"], &mut light)
        }) {
            cfg.palette = light;
            cfg.light = light == 3;
            self.dirty = true;
        }
        let colors = cfg.colors();
        sub(ui, R::new(right - w, y, w, 25.), "配色盘");
        let chip = R::new(right - w, y + 30., w, 38.);
        let t = ui.theme;
        if ui.clickable(chip, |p, hover, _| {
            p.rounded(chip, 8., if hover { t.accent } else { t.border });
            p.rounded(chip.inset(1.), 7., t.background);
            for (i, c) in [
                t.accent,
                colors.keyword(1, t),
                colors.level(1, t),
                colors.level(2, t),
                t.text,
            ]
            .into_iter()
            .enumerate()
            {
                p.circle(chip.x + 21. + i as f32 * 25., chip.cy(), 8., c);
            }
            p.text(
                R::new(chip.x + 140., chip.y, chip.w - 173., chip.h),
                "自定义配色",
                luma_ui::Text::new(14., t.text).right(),
            );
            icon(p, "arrow", chip.right() - 16., chip.cy(), t.muted);
        }) {
            self.picker = Some(crate::colors::Picker::new(cfg));
            self.editor.focus("");
            ui.request_redraw();
            return;
        }
        for (x, label, value, range) in [
            (left, "终端字号", &mut cfg.font_size, 11.0..=24.0),
            (right - w, "额外行距", &mut cfg.spacing, 2.0..=14.0),
        ] {
            sub(
                ui,
                R::new(x, y + 88., w, 25.),
                &format!("{label}    {value} px"),
            );
            let mut v = *value as f32;
            if ui.at(R::new(x, y + 116., w, 30.), |ui| ui.slider(&mut v, range)) {
                *value = v.round() as u16;
                self.dirty = true;
            }
        }
        if ui.at(R::new(left, y + 158., w, 32.), |ui| {
            ui.switch("命令历史", &mut cfg.history_enabled)
        }) {
            self.dirty = true;
        }
        let mut size = usize::from(cfg.long_scrollback);
        sub(ui, R::new(right - w, y + 158., w - 170., 32.), "回滚行数");
        if ui.at(R::new(right - 166., y + 158., 166., 34.), |ui| {
            ui.segmented(&["1,000", "3,000"], &mut size)
        }) {
            cfg.long_scrollback = size == 1;
            self.dirty = true;
        }
        rule(ui, R::new(left, y + 209., r.w, 1.));
        let t = colors.logs(ui.theme);
        sub(ui, R::new(left, y + 222., w, 25.), "日志关键词");
        let style = self.keyword_style;
        let hint = format!("{}词 · 用逗号分隔", crate::rich::KEYWORD_STYLES[style]);
        self.editor.field(
            ui,
            "log_keywords",
            R::new(left, y + 252., w, 37.),
            &cfg.log_keywords[style],
            &hint,
        );
        sub(ui, R::new(right - w, y + 222., w, 25.), "标记样式");
        let step = (w + 4.) / 4.;
        for (i, label) in crate::rich::KEYWORD_STYLES.iter().enumerate() {
            let cell = R::new(right - w + i as f32 * step, y + 252., step - 4., 37.);
            let color = colors.keyword(i, t);
            let active = style == i;
            if ui.clickable(cell, |p, hover, _| {
                p.rounded(
                    cell,
                    7.,
                    if active {
                        color
                    } else if hover {
                        t.muted
                    } else {
                        t.border
                    },
                );
                p.rounded(
                    cell.inset(1.),
                    6.,
                    mix(t.background, color, if active { 0.16 } else { 0.04 }),
                );
                let label_rect = R::new(cell.x + 9., cell.y, cell.w - 9., cell.h);
                p.circle(
                    cell.cx() - 18.,
                    cell.cy(),
                    if cfg.log_keywords[i].trim().is_empty() {
                        2.5
                    } else {
                        4.
                    },
                    color,
                );
                p.text(
                    label_rect,
                    label,
                    luma_ui::Text::new(13.5, color).bold().center(),
                );
            }) {
                self.keyword_style = i;
                self.editor.focus("log_keywords");
                ui.request_redraw();
            }
        }
        let preview = R::new(left, y + 300., r.w, 36.);
        fill(ui, preview, 7., t.surface);
        sub(ui, R::new(left + 12., preview.y, 50., preview.h), "预览");
        let mut sample = (style..style + 4)
            .filter_map(|i| {
                cfg.log_keywords[i % 4]
                    .split([',', '，'])
                    .map(str::trim)
                    .find(|s| !s.is_empty())
            })
            .collect::<Vec<_>>()
            .join("   ");
        if !sample.is_empty() {
            sample.push_str("   ");
        }
        sample.push_str("连接成功   24 ms   Retry   timeout   https://example.org");
        let area = R::new(left + 65., preview.y, preview.w - 76., preview.h);
        let mut highlights = crate::rich::Highlights::new(&self.keywords).colors(colors);
        crate::rich::Render {
            mono: &mut self.mono,
            theme: t,
            size: 14.,
            search: None,
            highlights: &mut highlights,
        }
        .draw_range(
            &mut ui.paint,
            area,
            &sample,
            crate::rich::Kind::Plain,
            0..sample.len(),
            &[],
        );
        rule(ui, R::new(left, y + 346., r.w, 1.));
        if btn(ui, R::new(left, y + 366., 123., 36.), "导入背景图") {
            let result = self.wallpaper();
            self.check(result);
            return;
        }
        if cfg.wallpaper.is_some() && ghost(ui, R::new(left + 130., y + 366., 78., 36.), "移除") {
            cfg.wallpaper = None;
            self.chrome.wall = None;
            self.dirty = true;
        }
        if btn(ui, R::new(right - 122., y + 366., 122., 36.), "使用引导") {
            self.chrome.welcome = true;
        }
        if ui.at(R::new(left, y + 416., w, 32.), |ui| {
            ui.switch("启动时恢复会话", &mut cfg.restore_sessions)
        }) {
            if !cfg.restore_sessions {
                cfg.reconnect_remote = false;
            }
            self.dirty = true;
        }
        if cfg.restore_sessions
            && ui.at(R::new(right - w, y + 416., w, 32.), |ui| {
                ui.switch("自动重连远程终端", &mut cfg.reconnect_remote)
            })
        {
            self.dirty = true;
        }
        rule(ui, R::new(left, y + 463., r.w, 1.));
        if btn(ui, R::new(left, y + 480., 110., 38.), "导入配置") {
            self.confirm = Some(Confirm::Import);
        }
        if btn(ui, R::new(left + 120., y + 480., 110., 38.), "导出配置")
            && let Some(path) = rfd::FileDialog::new()
                .set_file_name("LumaTerm.json")
                .save_file()
        {
            let result = cfg.save(&path, true);
            self.check(result);
        }
        if danger(
            ui,
            R::new(right - 122., y + 480., 122., 38.),
            "清除已存密码",
        ) {
            self.confirm = Some(Confirm::Forget);
        }
    }
}
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut n = 0;
        let mut s = String::new();
        for ch in line.chars() {
            let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1);
            if n + w > width {
                lines.push(std::mem::take(&mut s));
                n = 0;
            }
            s.push(ch);
            n += w;
        }
        lines.push(s);
    }
    lines
}
