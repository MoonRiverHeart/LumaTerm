use crate::{
    app::{App, Confirm},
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
                R::new(x + 88., y, r.w - 408., 36.),
                &self.archive.title,
                18.,
                t.text,
            );
            if btn(ui, R::new(end - 291., y, 96., 36.), "导出全文") {
                self.archive.export(false);
            }
            if btn(ui, R::new(end - 187., y, 100., 36.), "原始字节") {
                self.archive.export(true);
            }
            if danger(ui, R::new(end - 78., y, 78., 36.), "删除") {
                self.confirm = self.archive.query.session.map(Confirm::RemoveArchive);
            }
        } else {
            title(ui, R::new(x, y, 240., 36.), "终端归档");
            let mut active = self.config.record_output;
            if ui.at(R::new(end - 197., y + 3., 197., 30.), |ui| {
                ui.switch("自动保存输出", &mut active)
            }) {
                self.recording_toggle();
                return;
            }
        }
        if let Some(error) = &self.archive.error {
            text(ui, R::new(x, y + 46., r.w, 28.), error, 13., ink(t, RED));
        } else {
            let info = if single {
                "搜索整个会话，点击命令查看之后的输出。原始字节包含 ANSI 控制序列。"
            } else if self.config.record_output {
                "终端输出以明文保存在本机，可能包含敏感信息。不会按时间或行数自动清理。"
            } else {
                "已暂停自动保存。已有的归档仍可查看。"
            };
            sub(ui, R::new(x, y + 46., r.w, 28.), info);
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
            let lines = crate::library::wrap(&item.title, (r.w / 14.) as usize);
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
                text(
                    ui,
                    R::new(list.x, list.y + i as f32 * 24., list.w, 24.),
                    v,
                    14.,
                    t.text,
                );
            }
            return;
        }
        let bar = y + 88.;
        self.editor.field(
            ui,
            "record_query",
            R::new(x, bar, r.w - if single { 263. } else { 165. }, 37.),
            &a.search,
            if single {
                "搜索全量文本，按 Enter 查询"
            } else {
                "按名称、协议或日期搜索"
            },
        );
        if btn(ui, R::new(end - 156., bar, 73., 37.), "搜索") {
            a.query.start = None;
            a.reload();
        }
        if btn(ui, R::new(end - 76., bar, 76., 37.), "最新") {
            a.search.clear();

            a.query.start = None;
            a.query.headings = false;
            a.reload();
        }
        if single
            && button(
                ui,
                R::new(end - 254., bar, 91., 37.),
                "仅命令",
                if a.query.headings { 4 } else { 0 },
            )
        {
            a.query.headings ^= true;
            a.query.start = None;

            a.reload();
        }
        let list = R::new(x, bar + 56., r.w, r.h - 200.);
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
        let search = if a.query.text.is_empty() {
            None
        } else {
            regex::RegexBuilder::new(&regex::escape(&a.query.text))
                .case_insensitive(true)
                .build()
                .ok()
        };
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
                        R::new(x + 6., row.y, 74., row.h),
                        &item.time,
                        Text::new(12., t.muted),
                    );
                    p.text(
                        R::new(x + 91., row.y, 56., row.h),
                        &item.tag,
                        Text::new(11., t.muted),
                    );
                    let area = R::new(x + 153., row.y, row.w - 170., row.h);
                    matched_text(p, area, &item.title, Text::new(14., c), search.as_ref(), t);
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
