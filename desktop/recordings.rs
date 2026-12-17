use crate::rich::{Highlights, Kind, Render, cell_width};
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
        let mut bar = y + 53.;
        if single {
            if btn(ui, R::new(x, y, 76., 36.), "‹  归档") {
                self.editor.focus("");
                self.archive.list();
                return;
            }
            bold(
                ui,
                R::new(x + 91., y, r.w - 277., 36.),
                &self.archive.title,
                17.,
                t.text,
            );
            if btn(ui, R::new(end - 153., y, 100., 36.), "导出全文") {
                self.archive.export(Destination::Text);
            }
            if icon_btn(ui, R::new(end - 42., y, 42., 36.), "more") {
                self.archive.actions ^= true;
            }
            if self.archive.actions {
                let width = (r.w - 30.) / 6.;
                let at = |i: f32| R::new(x + i * (width + 6.), bar, width, 33.);
                for (i, (name, dest)) in [
                    ("文件管理器", Destination::Folder),
                    ("默认应用", Destination::Default),
                    ("VS Code", Destination::Code),
                    ("导出筛选", Destination::Filtered),
                    ("原始字节", Destination::Raw),
                ]
                .into_iter()
                .enumerate()
                {
                    if btn(ui, at(i as f32), name) {
                        self.archive.export(dest);
                        self.archive.actions = false;
                        return;
                    }
                }
                if danger(ui, at(5.), "删除") {
                    self.confirm = self.archive.query.session.map(Confirm::RemoveArchive);
                }
                bar += 45.;
            }
        } else {
            title(ui, R::new(x, y, 120., 36.), "终端归档");
            let size = self.archive.usage();
            sub(
                ui,
                R::new(x + 126., y, r.w - 382., 36.),
                &format!("本机明文  ·  {:.2} MiB", size as f64 / 1048576.),
            );
            let mut recording = self.config.record_output;
            if ui.at(R::new(end - 225., y + 2., 134., 32.), |ui| {
                ui.switch("自动保存", &mut recording)
            }) {
                self.recording_toggle();
            }
            if btn(ui, R::new(end - 70., y, 70., 36.), "清理") {
                self.archive.actions ^= true;
            }
            if self.archive.actions {
                if btn(ui, R::new(end - 252., bar, 140., 32.), "清理 30 天前") {
                    self.confirm = Some(Confirm::Clean(false));
                }
                if danger(ui, R::new(end - 106., bar, 106., 32.), "清理全部") {
                    self.confirm = Some(Confirm::Clean(true));
                }
                bar += 44.;
            }
        }
        if let Some(error) = &self.archive.error {
            text(ui, R::new(x, bar, r.w, 21.), error, 12., ink(t, RED));
            bar += 29.;
        }
        let a = &mut self.archive;
        let mut highlights = Highlights::default();
        if let Some(idx) = a.detail
            && let Some(item) = a.rows.get(idx)
        {
            let list = R::new(x, bar + 49., r.w, r.bottom() - bar - 49.);
            if btn(ui, R::new(x, bar, 78., 36.), "返回") {
                a.detail = None;
            }
            if btn(ui, R::new(end - 78., bar, 78., 36.), "复制") {
                let text = item.title.clone();
                self.copy(text);
                return;
            }
            let kind = if self.config.plain_text {
                crate::rich::Kind::Plain
            } else {
                item.kind
            };
            let raw = if item.spans.is_empty() {
                std::borrow::Cow::Owned(crate::rich::format_detail(&item.title, kind))
            } else {
                std::borrow::Cow::Borrowed(item.title.as_str())
            };
            let lines = crate::wrapping::ranges(&raw, (list.w / cell_width(14.)) as usize);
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
                Render {
                    mono: &mut self.mono,
                    theme: t,
                    size: 14.,
                    search: None,
                    highlights: &mut highlights,
                }
                .draw_range(
                    &mut ui.paint,
                    R::new(list.x, list.y + i as f32 * 24., list.w, 24.),
                    &raw,
                    kind,
                    v.clone(),
                    &item.spans,
                );
            }
            return;
        }
        let extra = if single { 322. } else { 231. };
        self.editor.field(
            ui,
            "record_query",
            R::new(x, bar, r.w - extra, 35.),
            &a.search,
            if single {
                "搜索全文或标记"
            } else {
                "搜索会话"
            },
        );
        let mut apply = primary(ui, R::new(end - 74., bar, 74., 35.), "查询");
        if ghost(ui, R::new(end - 146., bar, 66., 35.), "最新") {
            a.show(a.query.session, a.title.clone(), false);
            return;
        }
        let active = a.query.regex || a.query.levels != 0 || !a.from.is_empty() || !a.to.is_empty();
        if button(
            ui,
            R::new(end - 223., bar, 71., 35.),
            if active { "已筛选" } else { "筛选" },
            if a.expanded || active { 4 } else { 0 },
        ) {
            a.expanded ^= true;
        }
        if single
            && button(
                ui,
                R::new(end - 314., bar, 85., 35.),
                "仅命令",
                if a.query.headings { 4 } else { 0 },
            )
        {
            a.query.headings ^= true;
            a.query.levels = 0;
            apply = true;
        }
        let mut top = bar + 47.;
        if a.expanded {
            let extra = if single { 158. } else { 64. };
            let w = (r.w - extra - 8.) / 2.;
            self.editor.field(
                ui,
                "from_time",
                R::new(x, top, w, 34.),
                &a.from,
                "开始  ·  日期或时间",
            );
            self.editor.field(
                ui,
                "to_time",
                R::new(x + w + 8., top, w, 34.),
                &a.to,
                "结束  ·  日期或时间",
            );
            if button(
                ui,
                R::new(end - extra + 8., top, 56., 34.),
                ".*",
                if a.query.regex { 4 } else { 0 },
            ) {
                a.query.regex ^= true;
                apply = true;
            }
            if single
                && button(
                    ui,
                    R::new(end - 87., top, 87., 34.),
                    if self.config.plain_text {
                        "原文"
                    } else {
                        "自动排版"
                    },
                    if self.config.plain_text { 0 } else { 4 },
                )
            {
                self.config.plain_text ^= true;
                self.dirty = true;
            }
            top += 43.;
            if single {
                if crate::filters::levels(ui, R::new(x, top, r.w, 30.), &mut a.query.levels) {
                    a.query.headings = false;
                    apply = true;
                }
                top += 41.;
            }
        }
        if apply {
            a.query.start = None;
            a.reload();
        }
        let list = R::new(x, top, r.w, r.bottom() - top - 47.);
        let h = if single { 32. } else { 58. };
        let cap = (list.h / h) as usize;
        let anchor = a.layout.parts.get(a.scroll).copied();
        let columns = ((list.w - 205.) / cell_width(14.)).floor() as usize;
        a.layout.update(
            columns,
            a.rows
                .iter()
                .enumerate()
                .map(|(i, item)| (i, if single { item.title.as_str() } else { "" })),
        );
        if let Some(part) = anchor {
            a.scroll = a.layout.position(part.index, part.start);
        }
        scroll(
            ui,
            list,
            &mut a.scroll,
            a.layout.parts.len(),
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
        for (j, &part) in a.layout.parts.iter().skip(a.scroll).take(cap).enumerate() {
            let item = &a.rows[part.index];
            let head = j == 0 || part.start == 0;
            let row = R::new(x, list.y + j as f32 * h, r.w - 9., h - 1.);
            if ui.clickable(row, |p, hover, _| {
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
                    let prev = (j > 0).then(|| &a.rows[a.layout.parts[a.scroll + j - 1].index]);
                    let color = match item.tag.split_whitespace().last() {
                        Some("WARN") => ink(t, GOLD),
                        Some("ERROR") => ink(t, RED),
                        _ => t.muted,
                    };
                    let reveal = hover || item.heading || color != t.muted;
                    if head
                        && (reveal || prev.is_none_or(|p| p.time != item.time || p.tag != item.tag))
                    {
                        p.text(
                            R::new(x + 6., row.y, 112., row.h),
                            &item.time,
                            Text::new(12., t.muted),
                        );
                    }
                    if head && (reveal || prev.is_none_or(|p| p.tag != item.tag || p.heading)) {
                        p.text(
                            R::new(x + 122., row.y, 68., row.h),
                            &item.tag,
                            Text::new(11., color),
                        );
                    }
                    let area = R::new(x + 186., row.y, row.w - 196., row.h);
                    part.mark(
                        p,
                        R::new(area.x, area.y, area.w, h),
                        item.title.len(),
                        mix(t.background, t.accent, 0.48),
                    );
                    let mut render = Render {
                        mono: &mut self.mono,
                        theme: t,
                        size: 14.,
                        search: search.as_ref(),
                        highlights: &mut highlights,
                    };
                    if item.heading {
                        render.draw_command(p, area, &item.title, part.range());
                    } else {
                        let kind = if self.config.plain_text {
                            Kind::Plain
                        } else {
                            item.kind
                        };
                        render.draw_range(p, area, &item.title, kind, part.range(), &item.spans);
                    }
                } else {
                    icon(p, "terminal", x + 19., row.cy(), t.muted);
                    matched_text(
                        &mut self.mono,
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
                    a.detail = Some(part.index);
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
