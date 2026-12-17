use crate::rich::{Highlights, Kind, Render, cell_width};
use crate::{
    app::{App, Confirm},
    archive::Destination,
    widgets::*,
};
use luma_ui::{Text, Ui, mix};

fn group_name(name: &str) -> &str {
    if name.is_empty() { "未分组" } else { name }
}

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
            // The current scrollback can include text from a private interval.
            // Only fresh terminals are safe to snapshot after toggling.
            for term in tab.others.iter_mut().chain([&mut tab.current]) {
                term.allow_snapshot = false;
            }
            tab.log.recording = if self.config.record_output {
                self.archive.record_profile(&tab.title, &tab.profile)
            } else {
                None
            };
        }
        self.save();
    }
    pub fn recordings(&mut self, ui: &mut Ui, r: R) {
        let single = self.archive.query.session.is_some();
        let catalog = !single && self.archive.query.bucket.is_none();
        let colors = self.config.colors();
        let t = if single {
            colors.logs(ui.theme)
        } else {
            ui.theme
        };
        let x = r.x;
        let y = r.y;
        let end = r.right();
        let mut bar = y + 53.;
        if single {
            if btn(ui, R::new(x, y, 76., 36.), "‹  返回") {
                self.editor.focus("");
                self.archive.up();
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
        } else if let Some(bucket) = &self.archive.query.bucket {
            if btn(ui, R::new(x, y, 76., 36.), "‹  归档") {
                self.editor.focus("");
                self.archive.up();
                return;
            }
            let name = group_name(&bucket.group);
            let group_width =
                (ui.paint.measure(name, Text::new(14., t.muted)) + 6.).min(r.w * 0.28);
            text(ui, R::new(x + 94., y, group_width, 36.), name, 14., t.muted);
            icon(
                &mut ui.paint,
                "arrow",
                x + 100. + group_width,
                y + 18.,
                t.muted,
            );
            bold(
                ui,
                R::new(x + 116. + group_width, y, r.w - 205. - group_width, 36.),
                &bucket.name,
                18.,
                t.text,
            );
            badge(
                &mut ui.paint,
                R::new(end - 74., y + 7., 74., 22.),
                &bucket.protocol,
                t.accent,
                t.background,
            );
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
        let mut highlights = if self.config.plain_text {
            Highlights::default()
        } else {
            Highlights::new(&self.keywords)
        }
        .colors(colors);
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
                crate::rich::Kind::Raw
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
            self.bars
                .list(ui, list, &mut a.detail_scroll, lines.len(), cap);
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
            } else if catalog {
                "搜索分组、名称或协议"
            } else {
                "搜索会话或开始时间"
            },
        );
        let mut apply = primary(ui, R::new(end - 74., bar, 74., 35.), "查询");
        if ghost(ui, R::new(end - 146., bar, 66., 35.), "最新") {
            a.latest();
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
        if catalog {
            self.archive_groups(ui, R::new(x, top, r.w, r.bottom() - top));
            return;
        }
        let list = R::new(x, top, r.w, r.bottom() - top - 47.);
        let h = if single { 32. } else { 51. };
        let cap = (list.h / h) as usize;
        let anchor = a.layout.parts.get(a.scroll).copied();
        let columns = ((list.w - 205.) / cell_width(14.)).floor() as usize;
        a.layout.update(
            columns,
            a.rows.iter().enumerate().map(|(i, item)| {
                (
                    i,
                    if single {
                        crate::command::display(&item.title, item.heading)
                    } else {
                        ""
                    },
                )
            }),
        );
        if let Some(part) = anchor {
            a.scroll = a.layout.position(part.index, part.start);
        }
        self.bars
            .list(ui, list, &mut a.scroll, a.layout.parts.len(), cap);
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
                    let level =
                        item.tag.split_whitespace().last().and_then(|name| {
                            crate::terminal::LEVELS.iter().position(|v| *v == name)
                        });
                    let color = level.map_or(t.muted, |i| colors.level(i, t));
                    let reveal = hover || item.heading || matches!(level, Some(1 | 2));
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
                            Text::new(12., color).bold(),
                        );
                    }
                    let area = R::new(x + 186., row.y, row.w - 196., row.h);
                    part.mark(
                        p,
                        R::new(area.x, area.y, area.w, h),
                        crate::command::display(&item.title, item.heading).len(),
                        mix(t.background, t.accent, 0.65),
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
                            Kind::Raw
                        } else {
                            item.kind
                        };
                        render.draw_range(p, area, &item.title, kind, part.range(), &item.spans);
                    }
                } else {
                    icon(p, "history", x + 20., row.cy(), t.accent);
                    matched_text(
                        &mut self.mono,
                        p,
                        R::new(x + 44., row.y, 193., row.h),
                        &item.time,
                        Text::new(15., t.text).bold(),
                        search.as_ref(),
                        t,
                    );
                    matched_text(
                        &mut self.mono,
                        p,
                        R::new(x + 246., row.y, row.w - 450., row.h),
                        &item.title,
                        Text::new(14., t.muted),
                        search.as_ref(),
                        t,
                    );
                    p.text(
                        R::new(row.right() - 196., row.y, 156., row.h),
                        &item.tag,
                        Text::new(13., t.muted).right(),
                    );
                    icon(p, "arrow", row.right() - 10., row.cy(), t.muted);
                }
            }) {
                self.editor.focus("");
                if !single {
                    a.open_session(item.id, format!("{}  ·  {}", item.title, item.time));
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

impl App {
    // The query contains one summary per connection regardless of the
    // number of saved sessions. No output rows are loaded in this view.
    fn archive_groups(&mut self, ui: &mut Ui, area: R) {
        let t = ui.theme;
        let archive = &mut self.archive;
        let rows = &archive.rows;
        if rows.is_empty() {
            let empty = if archive.busy {
                "正在加载…"
            } else if archive.pattern.is_some()
                || !archive.query.from.is_empty()
                || !archive.query.to.is_empty()
            {
                "没有匹配的会话"
            } else {
                "暂无归档"
            };
            ui.paint.text(area, empty, Text::new(14., t.muted).center());
            return;
        }
        let height = 46.;
        let list = R::new(area.x, area.y, area.w, area.h - 34.);
        let cap = (list.h / height) as usize;
        let mut total = 0;
        let mut sessions = 0;
        let mut groups = Vec::new();
        let mut start = 0;
        while start < rows.len() {
            let Some(summary) = rows[start].summary.as_deref() else {
                return;
            };
            let group = &summary.bucket.group;
            let mut end = start;
            let mut count = 0;
            while let Some(s) = rows.get(end).and_then(|item| item.summary.as_deref())
                && s.bucket.group == *group
            {
                count += s.sessions;
                end += 1;
            }
            let closed = archive.collapsed.contains(group);
            groups.push((group, start..end, count, closed, total));
            sessions += count;
            total += if closed { 1 } else { 1 + end - start };
            start = end;
        }
        self.bars.list(ui, list, &mut archive.scroll, total, cap);
        let top = archive.scroll;
        let bottom = top + cap;
        let cell = |slot: usize| {
            R::new(
                list.x,
                list.y + (slot - top) as f32 * height,
                list.w - 9.,
                height,
            )
        };
        for (group, range, count, closed, pos) in groups {
            if pos >= bottom {
                break;
            }
            if pos >= top {
                let r = cell(pos).inset(1.);
                if ui.clickable(r, |p, h, _| {
                    p.rounded(r, 7., if h { t.soft } else { t.surface });
                    let (x, y) = (r.x + 19., r.cy());
                    if closed {
                        icon(p, "arrow", x, y, t.accent);
                    } else {
                        p.line(
                            &[(x - 4., y - 2.), (x, y + 2.), (x + 4., y - 2.)],
                            1.65,
                            t.accent,
                        );
                    }
                    icon(p, "folder", x + 25., y, t.accent);
                    matched_text(
                        &mut self.mono,
                        p,
                        R::new(r.x + 64., r.y, r.w - 310., r.h),
                        group_name(group),
                        Text::new(15., t.text).bold(),
                        archive.pattern.as_ref(),
                        t,
                    );
                    p.text(
                        R::new(r.right() - 239., r.y, 222., r.h),
                        &format!("{} 个连接   ·   {count} 次会话", range.len()),
                        Text::new(13., t.muted).right(),
                    );
                }) {
                    if !archive.collapsed.remove(group) {
                        archive.collapsed.insert(group.clone());
                    }
                    self.editor.focus("");
                    ui.request_redraw();
                    return;
                }
            }
            if closed {
                continue;
            }
            let shown = range.skip(top.saturating_sub(pos + 1));
            for (slot, i) in ((pos + 1).max(top)..bottom).zip(shown) {
                let item = &rows[i];
                let Some(s) = item.summary.as_deref() else {
                    continue;
                };
                let r = cell(slot);
                if ui.clickable(r, |p, h, _| {
                    if h {
                        p.rounded(r.inset(1.), 7., t.soft);
                    }
                    let (symbol, color) = match s.bucket.protocol.as_str() {
                        "SSH" => ("host", t.accent),
                        "Telnet" => ("network", ink(t, GOLD)),
                        _ => ("terminal", ink(t, 0x9bb8ac)),
                    };
                    icon(p, symbol, r.x + 45., r.cy(), color);
                    let anchor = r.right() - 425.;
                    matched_text(
                        &mut self.mono,
                        p,
                        R::new(r.x + 66., r.y, anchor - r.x - 78., r.h),
                        &item.title,
                        Text::new(14.5, t.text).bold(),
                        archive.pattern.as_ref(),
                        t,
                    );
                    badge(
                        p,
                        R::new(anchor, r.cy() - 10., 62., 20.),
                        &s.bucket.protocol,
                        color,
                        t.background,
                    );
                    p.text(
                        R::new(anchor + 69., r.y, 74., r.h),
                        &format!("{} 次", s.sessions),
                        Text::new(13., t.text).right(),
                    );
                    p.text(
                        R::new(anchor + 148., r.y, 90., r.h),
                        &format!("{} 行", s.lines),
                        Text::new(13., t.muted).right(),
                    );
                    p.text(
                        R::new(r.right() - 182., r.y, 154., r.h),
                        &item.time,
                        Text::new(13., t.muted).right(),
                    );
                    icon(
                        p,
                        "arrow",
                        r.right() - 12.,
                        r.cy(),
                        if h { t.accent } else { t.muted },
                    );
                }) {
                    self.editor.focus("");
                    archive.open_bucket(s.bucket.clone());
                    return;
                }
            }
        }
        sub(
            ui,
            R::new(area.x, area.bottom() - 30., area.w, 30.),
            &format!("{} 个连接    ·    {sessions} 次会话", rows.len()),
        );
    }
}
