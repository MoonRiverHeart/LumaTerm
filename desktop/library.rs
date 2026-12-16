use crate::{
    app::{App, Confirm, Page},
    config::Entry,
    widgets::*,
};
use luma_ui::Ui;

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
        title(ui, R::new(r.x, r.y, r.w, 38.), label);
        if self.show_template {
            if ghost(ui, R::new(r.right() - 84., r.y, 84., 38.), "返回") {
                self.show_template = false;
            }
            for (i, (k, name, v)) in [
                ("title", "名称", &self.template.name),
                ("category", "分类", &self.template.group),
                ("cmd", "命令", &self.template.command),
            ]
            .into_iter()
            .enumerate()
            {
                let y = r.y + 68. + i as f32 * 86.;
                sub(ui, R::new(r.x, y, r.w, 23.), name);
                self.editor
                    .field(ui, k, R::new(r.x, y + 28., r.w, 38.), v, "");
            }
            if primary(ui, R::new(r.x, r.y + 346., 112., 38.), "保存命令") {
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
                &e.command,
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
            scroll(
                ui,
                list,
                &mut self.detail_scroll,
                lines.len(),
                n,
                self.editor.mouse,
            );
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
        scroll(
            ui,
            list,
            &mut self.scroll,
            ids.len(),
            cap,
            self.editor.mouse,
        );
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
                shown,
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
                    entry.name = entry.command.clone();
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
        let t = ui.theme;
        title(ui, R::new(r.x, r.y, r.w, 36.), "偏好设置");
        let left = r.x;
        let right = r.right();
        let y = r.y + 60.;
        let w = (r.w * 0.5 - 28.).min(370.);
        let cfg = &mut self.config;
        if ui.at(R::new(r.right() - 168., r.y + 4., 168., 30.), |ui| {
            ui.switch("切换动画", &mut cfg.animations)
        }) {
            self.dirty = true;
        }
        let mut light = cfg.light as usize;
        sub(ui, R::new(left, y, w, 25.), "界面主题");
        if ui.at(R::new(left, y + 30., w, 38.), |ui| {
            ui.segmented(&["深色", "浅色"], &mut light)
        }) {
            cfg.light = light == 1;
            self.dirty = true;
        }
        sub(ui, R::new(right - w, y, w, 25.), "SSH 默认端口");
        self.editor.field(
            ui,
            "default_port",
            R::new(right - w, y + 30., w, 38.),
            &self.key_port,
            "22",
        );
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
            ui.switch("记录命令栏历史", &mut cfg.history_enabled)
        }) {
            self.dirty = true;
        }
        if ui.at(R::new(right - w, y + 158., w, 32.), |ui| {
            ui.switch("启用 DSH 美化", &mut cfg.ai_enabled)
        }) {
            self.dirty = true;
        }
        rule(ui, R::new(left, y + 209., r.w, 1.));
        bold(ui, R::new(left, y + 226., r.w, 25.), "AI 美化", 16., t.text);
        sub(
            ui,
            R::new(left, y + 255., r.w, 24.),
            "手动确认后，所选命令的输出会传给本机 DSH 及其配置的模型。请先检查敏感信息。",
        );
        sub(ui, R::new(left, y + 291., w, 24.), "DSH 可执行文件");
        self.editor.field(
            ui,
            "dsh",
            R::new(left, y + 319., r.w - 194., 37.),
            &cfg.dsh,
            "dsh",
        );
        sub(
            ui,
            R::new(right - 174., y + 291., 174., 24.),
            "超时秒数  ·  20–900",
        );
        self.editor.field(
            ui,
            "timeout",
            R::new(right - 174., y + 319., 174., 37.),
            &self.timeout,
            "300",
        );
        rule(ui, R::new(left, y + 379., r.w, 1.));
        bold(
            ui,
            R::new(left, y + 397., r.w, 25.),
            "本地数据",
            16.,
            t.text,
        );
        sub(
            ui,
            R::new(left, y + 425., r.w, 24.),
            "导出文件含命令历史和暂存内容，不含凭据、信任记录及 DSH 路径。",
        );
        if btn(ui, R::new(left, y + 463., 110., 38.), "导入配置") {
            self.confirm = Some(Confirm::Import);
        }
        if btn(ui, R::new(left + 120., y + 463., 110., 38.), "导出配置")
            && let Some(path) = rfd::FileDialog::new()
                .set_file_name("LumaTerm.json")
                .save_file()
        {
            let result = cfg.save(&path, true);
            self.check(result);
        }
        if danger(
            ui,
            R::new(right - 122., y + 463., 122., 38.),
            "清除已存密码",
        ) {
            self.confirm = Some(Confirm::Forget);
        }
        if r.h > 640. {
            sub(
                ui,
                R::new(left, r.bottom() - 31., r.w, 28.),
                "Ctrl + Shift + T   本地终端      Ctrl + Tab   切换会话      Ctrl + Shift + F   搜索日志      Ctrl + Shift + K   命令栏",
            );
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
