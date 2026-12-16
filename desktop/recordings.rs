use crate::{
    app::{App, Confirm},
    archive::Destination,
    widgets::*,
};
use luma_ui::{Text, Ui, mix};

impl App {
    pub fn open_tab_archive(&mut self, headings: bool) {
        let tab = &self.tabs[self.active];
        let id = tab.log.recording.as_ref().map(|recording| recording.id);
        let title = tab.title.clone();
        self.page(crate::app::Page::Recordings);
        if id.is_some() {
            self.archive.show(id, title, headings);
        } else {
            self.archive.list();
        }
    }
    pub fn recording_toggle(&mut self) {
        self.config.record_output ^= true;
        for tab in &mut self.tabs {
            tab.log.recording = if self.config.record_output {
                self.archive.record(&tab.title, tab.profile.protocol)
            } else {
                None
            };
        }
        self.save();
    }
    pub fn recordings(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        let x = r.x;
        let y = r.y;
        let end = r.right();
        let single = self.archive.query.session.is_some();
        if single {
            if btn(ui, R::new(x, y, 74., 36.), "‹  归档") {
                self.editor.focus("");
                self.archive.list();
                return;
            }
            bold(
                ui,
                R::new(x + 85., y, r.w - 410., 36.),
                &self.archive.title,
                18.,
                t.text,
            );
            if btn(ui, R::new(end - 312., y, 104., 36.), "导出全文") {
                self.archive.export(Destination::Text);
            }
            if btn(ui, R::new(end - 201., y, 110., 36.), "导出筛选") {
                self.archive.export(Destination::Filtered);
            }
            if danger(ui, R::new(end - 84., y, 84., 36.), "删除") {
                self.confirm = self.archive.query.session.map(Confirm::RemoveArchive);
            }
            if button(
                ui,
                R::new(end - 104., y + 44., 104., 30.),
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
            for (i, (name, dest)) in [
                ("文件管理器", Destination::Folder),
                ("默认应用", Destination::Default),
                ("VS Code", Destination::Code),
                ("原始字节", Destination::Raw),
            ]
            .into_iter()
            .enumerate()
            {
                if ghost(ui, R::new(x + i as f32 * 102., y + 44., 100., 30.), name) {
                    self.archive.export(dest);
                }
            }
        } else {
            title(ui, R::new(x, y, 200., 36.), "终端归档");
            let mut recording = self.config.record_output;
            if ui.at(R::new(end - 178., y + 2., 178., 30.), |ui| {
                ui.switch("自动保存输出", &mut recording)
            }) {
                self.recording_toggle();
            }
            let usage = self.archive.usage();
            sub(
                ui,
                R::new(x, y + 47., r.w - 272., 30.),
                &format!("本机明文存储     {:.2} MiB", usage as f64 / 1048576.),
            );
            if btn(ui, R::new(end - 252., y + 44., 140., 32.), "清理 30 天前") {
                self.confirm = Some(Confirm::Clean(false));
            }
            if danger(ui, R::new(end - 106., y + 44., 106., 32.), "清理全部") {
                self.confirm = Some(Confirm::Clean(true));
            }
        }
        if let Some(error) = &self.archive.error {
            text(ui, R::new(x, y + 78., r.w, 20.), error, 12., ink(t, RED));
        }
        let a = &mut self.archive;
        if let Some(idx) = a.detail
            && let Some(item) = a.rows.get(idx)
        {
            let list = R::new(x, y + 143., r.w, r.h - 143.);
            if btn(ui, R::new(x, y + 87., 78., 36.), "返回") {
                a.detail = None;
            }
            if btn(ui, R::new(end - 78., y + 87., 78., 36.), "复制") {
                let text = item.title.clone();
                self.copy(text);
                return;
            }
            let kind = if self.config.plain_text {
                crate::rich::Kind::Plain
            } else {
                item.kind
            };
            let raw = crate::rich::format_detail(&item.title, kind);
            let lines = crate::library::wrap(&raw, (r.w / 9.) as usize);
            let cap = (list.h / 24.) as usize;
            scroll(
                ui,
                list,
                &mut a.detail_scroll,
                lines.len(),
                cap,
                self.editor.mouse,
            );
            for (i, v) in lines.iter().skip(a.detail_scroll).take(cap).enumerate() {
                crate::rich::Render {
                    mono: &mut self.mono,
                    theme: t,
                    size: 14.,
                    search: None,
                }
                .draw(
                    &mut ui.paint,
                    R::new(list.x, list.y + i as f32 * 24., list.w, 24.),
                    v,
                    kind,
                );
            }
            return;
        }
        let bar = y + 101.;
        let extra = if single { 352. } else { 152. };
        self.editor.field(
            ui,
            "record_query",
            R::new(x, bar, r.w - extra, 35.),
            &a.search,
            if single {
                "搜索全文或标记"
            } else {
                "名称、协议或日期"
            },
        );
        let mut apply = false;
        let mut left = end - extra + 6.;
        if button(
            ui,
            R::new(left, bar, 45., 35.),
            ".*",
            if a.query.regex { 4 } else { 0 },
        ) {
            a.query.regex ^= true;
            apply = true;
        }
        left += 51.;
        if single {
            if button(
                ui,
                R::new(left, bar, 80., 35.),
                "仅命令",
                if a.query.headings { 4 } else { 0 },
            ) {
                a.query.headings ^= true;
                a.query.levels = 0;
                apply = true;
            }
            if button(
                ui,
                R::new(left + 87., bar, 106., 35.),
                &crate::filters::label(a.query.levels),
                if a.expanded || a.query.levels != 0 {
                    4
                } else {
                    0
                },
            ) {
                a.expanded ^= true;
            }
        }
        if btn(ui, R::new(end - 94., bar, 94., 35.), "最新") {
            let headings = false;
            let id = a.query.session;
            a.show(id, a.title.clone(), headings);
            return;
        }
        let w = (r.w - 109.) / 2.;
        self.editor.field(
            ui,
            "from_time",
            R::new(x, bar + 43., w, 35.),
            &a.from,
            "开始   YYYY-MM-DD 或 HH:mm",
        );
        self.editor.field(
            ui,
            "to_time",
            R::new(x + w + 8., bar + 43., w, 35.),
            &a.to,
            "结束   YYYY-MM-DD 或 HH:mm",
        );
        apply |= primary(ui, R::new(end - 94., bar + 43., 94., 35.), "查询");
        let mut top = bar + 90.;
        if single && a.expanded {
            if crate::filters::levels(ui, R::new(x, top, r.w, 31.), &mut a.query.levels) {
                a.query.headings = false;
                apply = true;
            }
            top += 39.;
        }
        if apply {
            a.query.start = None;
            a.reload();
        }
        let list = R::new(x, top, r.w, r.bottom() - top - 47.);
        let h = if single { 32. } else { 58. };
        let cap = (list.h / h) as usize;
        scroll(
            ui,
            list,
            &mut a.scroll,
            a.rows.len(),
            cap,
            self.editor.mouse,
        );
        if a.rows.is_empty() {
            ui.paint.text(
                list,
                if a.busy {
                    "正在加载…"
                } else if single {
                    "没有匹配的输出"
                } else {
                    "暂无归档"
                },
                Text::new(14., t.muted).center(),
            );
        }
        let search = &a.pattern;
        for (j, item) in a.rows.iter().skip(a.scroll).take(cap).enumerate() {
            let row = R::new(x, list.y + j as f32 * h, r.w - 9., h - 1.);
            if ui.clickable(row, |p, hover, _| {
                let c = if item.heading { t.accent } else { t.text };
                if hover || item.heading {
                    p.rounded(
                        row,
                        6.,
                        if hover {
                            t.soft
                        } else {
                            mix(t.background, t.accent, 0.07)
                        },
                    );
                }
                if single {
                    p.text(
                        R::new(x + 6., row.y, 112., row.h),
                        &item.time,
                        Text::new(12., t.muted),
                    );
                    p.text(
                        R::new(x + 122., row.y, 68., row.h),
                        &item.tag,
                        Text::new(11., t.muted),
                    );
                    let area = R::new(x + 186., row.y, row.w - 196., row.h);
                    if item.heading || self.config.plain_text {
                        matched_text(p, area, &item.title, Text::new(14., c), search.as_ref(), t);
                    } else {
                        crate::rich::Render {
                            mono: &mut self.mono,
                            theme: t,
                            size: 14.,
                            search: search.as_ref(),
                        }
                        .draw(p, area, &item.title, item.kind);
                    }
                } else {
                    icon(p, "terminal", x + 19., row.cy(), t.muted);
                    matched_text(
                        p,
                        R::new(x + 48., row.y, row.w - 358., row.h),
                        &item.title,
                        Text::new(15., t.text).bold(),
                        search.as_ref(),
                        t,
                    );
                    p.text(
                        R::new(row.right() - 315., row.y, 128., row.h),
                        &item.tag,
                        Text::new(13., t.muted),
                    );
                    p.text(
                        R::new(row.right() - 183., row.y, 164., row.h),
                        &item.time,
                        Text::new(13., t.muted),
                    );
                    icon(p, "arrow", row.right() - 10., row.cy(), t.muted);
                }
            }) {
                self.editor.focus("");
                if !single {
                    a.show(Some(item.id), item.title.clone(), false);
                } else if item.heading && a.query.start != Some(item.id) {
                    a.query.start = Some(item.id);
                    a.query.headings = false;
                    a.search.clear();
                    a.from.clear();
                    a.to.clear();
                    a.query.levels = 0;

                    a.reload();
                } else {
                    a.detail = Some(a.scroll + j);
                    a.detail_scroll = 0;
                }
                return;
            }
        }
        let forward = a.query.start.is_some();
        sub(
            ui,
            R::new(x, r.bottom() - 34., r.w - 210., 32.),
            &format!(
                "第 {} 页    ·    {} 条{}",
                a.trail.len() + 1,
                a.rows.len(),
                if forward {
                    "    ·    从所选命令开始"
                } else {
                    ""
                }
            ),
        );
        if !a.trail.is_empty()
            && btn(
                ui,
                R::new(end - 194., r.bottom() - 36., 93., 36.),
                if forward { "上一页" } else { "更新记录" },
            )
        {
            a.back();
        }
        if a.next.is_some()
            && btn(
                ui,
                R::new(end - 93., r.bottom() - 36., 93., 36.),
                if forward { "下一页" } else { "更早记录" },
            )
        {
            a.advance();
        }
    }
}
