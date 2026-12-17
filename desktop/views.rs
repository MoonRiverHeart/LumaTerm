use crate::{
    app::{App, Confirm, Page},
    config::{Auth, Profile, Protocol},
    terminal::Status,
    widgets::*,
};
use luma_ui::{Text, Ui, mix};
use std::time::Duration;

impl App {
    pub fn view(&mut self, ui: &mut Ui) {
        crate::motion::begin(self.config.animations);
        let base = palette(self.config.palette);
        // Reset and cancel stay readable even for low-contrast custom pairs.
        ui.theme = if self.picker.is_some() {
            base
        } else {
            self.config.colors().interface(base)
        };
        self.bars.begin(self.editor.mouse);
        self.contents(ui);
        self.bars.paint(ui);

        // Paint inside the client area, after all overlays, without changing
        // the resize handles or the number of columns in the terminal.
        let t = ui.theme;
        let edge = if self.chrome.inactive {
            t.border
        } else {
            mix(t.border, t.accent, 0.42)
        };
        let b = ui.bounds();
        let scale = ui.paint.scale();
        let w = scale.round().max(1.) / scale;
        for side in [
            R::new(0., 0., b.w, w),
            R::new(0., b.h - w, b.w, w),
            R::new(0., w, w, b.h - 2. * w),
            R::new(b.w - w, w, w, b.h - 2. * w),
        ] {
            fill(ui, side, 0., edge);
        }
    }

    fn contents(&mut self, ui: &mut Ui) {
        let t = ui.theme;
        let b = ui.bounds();
        ui.clear(t.background);
        if let Some(start) = self.chrome.splash {
            self.splash(ui, b, start);
            return;
        }
        if self.chrome.snapshot.is_none()
            && let Some(wall) = &self.chrome.wall
        {
            let scale = (b.w / wall.width() as f32).max(b.h / wall.height() as f32);
            let (w, h) = (wall.width() as f32 * scale, wall.height() as f32 * scale);
            ui.paint
                .image_fit(R::new((b.w - w) * 0.5, (b.h - h) * 0.5, w, h), wall);
        }
        let focus = self.editor.focus;
        self.editor.fields.clear();
        if self.overlay() {
            if let Some(bg) = &self.chrome.snapshot {
                ui.paint.background(bg);
            }
            if let Some(confirm) = self.confirm {
                self.confirm_view(ui, b, confirm);
            } else if self.chrome.inspect.is_some() {
                self.inspect_line(ui, b);
            } else if let Some(i) = self.chrome.help {
                self.help(ui, b, i);
            } else if self.chrome.secret.is_some() {
                self.lane_prompt(ui, b);
            } else if self.chrome.marker.is_some() {
                self.marker_editor(ui, b);
            } else {
                self.draw_switcher(ui, b);
            }
        } else {
            self.bar(ui, b);
            let width = self.side_width(b);
            if self.chrome.welcome {
                self.welcome(ui, b);
            } else {
                let y = crate::chrome::HEIGHT;
                if width > 0. {
                    self.sidebar(ui, R::new(0., y, width, b.h - y));
                }
                let main = R::new(width, y, b.w - width, b.h - y);
                let page = main.inset(if b.w >= 1080. && b.h >= 700. {
                    28.
                } else {
                    20.
                });
                match self.page {
                    Page::Home => self.home_view(ui, page),
                    Page::Form => self.connection_view(ui, page),
                    Page::Session => self.workspace(ui, main),
                    Page::Recordings => self.recordings(ui, page),
                    Page::Settings => self.settings(ui, page),
                    _ => self.library(ui, page),
                }
            }
            if !self.switcher.open
                && focus == self.editor.focus
                && !focus.is_empty()
                && !self.editor.fields.contains(&focus)
            {
                self.editor.focus("");
            }
        }
        if let Some((msg, start)) = &self.toast {
            let elapsed = start.elapsed();
            if elapsed < Duration::from_secs(5) {
                let w = (ui.paint.measure(msg, Text::new(13., t.text)) + 42.).min(b.w - 48.);
                let rect = R::new(b.cx() - w / 2., b.bottom() - 56., w, 39.);
                fill(ui, rect, 10., t.text);
                text(
                    ui,
                    R::new(rect.x + 16., rect.y, w - 32., rect.h),
                    msg,
                    13.,
                    t.background,
                );
                ui.request_redraw_after(Duration::from_secs(5) - elapsed);
            } else {
                self.toast = None;
            }
        }
        self.flush();
    }
    fn sidebar(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        fill(ui, r, 0., t.surface);
        rule(ui, R::new(r.right() - 1., r.y, 1., r.h));
        let compact = r.w < 90.;
        let nav = [
            (Page::Home, "连接管理", "host"),
            (Page::Commands, "命令管理", "bolt"),
            (Page::Recordings, "终端归档", "folder"),
            (Page::Settings, "偏好设置", "settings"),
        ];
        let list = R::new(9., r.y + 199., r.w - 18., r.h - 316.);
        let count = (list.h / 51.) as usize;
        if self.reveal_tab || count != self.sidebar_capacity {
            self.reveal_tab = false;
            self.sidebar_capacity = count;
            crate::switcher::reveal(&mut self.tab_scroll, self.active, count);
        }
        self.tab_scroll = self.tab_scroll.min(self.tabs.len().saturating_sub(count));
        let selected = match self.page {
            Page::Home | Page::Form => 0,
            Page::Recordings => 2,
            Page::Settings => 3,
            Page::Session => 4,
            _ => 1,
        };
        let y = |i: usize| {
            if i == 3 {
                r.bottom() - 54.
            } else {
                r.y + 14. + i as f32 * 43.
            }
        };
        let target = if selected == 4 {
            list.y + (self.active as f32 - self.tab_scroll as f32) * 51. + 4.
        } else {
            y(selected)
        };
        let indicator = ui.animate(
            target,
            if self.config.animations {
                Duration::from_millis(150)
            } else {
                Duration::ZERO
            },
        );
        if selected != 4 || (list.y..list.bottom()).contains(&target) {
            fill(ui, R::new(2., indicator + 9., 3., 21.), 1.5, t.accent);
        }
        for (i, (page, label, logo)) in nav.into_iter().enumerate() {
            let area = R::new(9., y(i), r.w - 18., 39.);
            let mut state = (false, false);
            let go = ui.clickable(area, |_, h, d| state = (h, d));
            let (hover, _) = crate::motion::control(ui, area, state);
            let active = selected == i;
            fill(
                ui,
                area,
                8.,
                mix(
                    t.surface,
                    t.accent,
                    if active { 0.14 } else { hover * 0.075 },
                ),
            );
            let c = if active {
                t.accent
            } else {
                mix(t.muted, t.text, hover)
            };
            icon(&mut ui.paint, logo, area.x + 22., area.cy(), c);
            if !compact {
                text(
                    ui,
                    R::new(area.x + 44., area.y, area.w - 45., area.h),
                    label,
                    14.,
                    if active { t.accent } else { t.text },
                );
            }
            if go {
                self.page(page);
                if page == Page::Recordings {
                    self.archive.list();
                }
            }
        }
        rule(ui, R::new(14., r.y + 151., r.w - 28., 1.));
        if !compact {
            sub(
                ui,
                R::new(23., r.y + 159., r.w - 60., 30.),
                &format!("会话   {}", self.tabs.len()),
            );
        }
        if icon_btn(ui, R::new(r.w - 46., r.y + 159., 30., 30.), "plus") {
            self.form(Profile::default(), None);
        }
        self.bars.list(
            ui,
            R::new(list.x, list.y, list.w + 5., list.h),
            &mut self.tab_scroll,
            self.tabs.len(),
            count,
        );
        for i in (self.tab_scroll..self.tabs.len()).take(count) {
            let tab = &self.tabs[i];
            let active = self.page == Page::Session && self.active == i;
            let a = R::new(
                list.x,
                list.y + 51. * (i - self.tab_scroll) as f32,
                list.w - if self.tabs.len() > count { 3. } else { 0. },
                48.,
            );
            if compact {
                if button(
                    ui,
                    R::new(a.x, a.y, a.w, 41.),
                    &(i + 1).to_string(),
                    if active { 4 } else { 2 },
                ) {
                    self.switch_to(i);
                }
                continue;
            }
            let c = match tab.status {
                Status::Live => t.accent,
                Status::Closed(_) => ink(t, RED),
                _ => ink(t, GOLD),
            };
            let go = ui.clickable(R::new(a.x, a.y, a.w - 30., a.h), |p, h, _| {
                if active || h {
                    p.rounded(a, 8., t.soft);
                }
                p.circle(a.x + 14., a.cy(), 3.5, c);
                if !active && tab.unread > 0 {
                    let n = if tab.unread > 99 {
                        "99+".into()
                    } else {
                        tab.unread.to_string()
                    };
                    badge(
                        p,
                        R::new(a.right() - 68., a.y + 25., 34., 18.),
                        &n,
                        t.accent,
                        t.surface,
                    );
                }
                p.text(
                    R::new(a.x + 26., a.y + 4., a.w - 59., 21.),
                    &tab.title,
                    Text::new(13.5, t.text).bold(),
                );
                p.text(
                    R::new(a.x + 26., a.y + 25., a.w - 59., 18.),
                    &format!(
                        "{}{}",
                        tab.profile.protocol.label(),
                        if matches!(tab.status, Status::Closed(_)) {
                            "   ·   已断开"
                        } else {
                            ""
                        }
                    ),
                    Text::new(11., t.muted),
                );
            });
            if icon_btn(ui, R::new(a.right() - 30., a.y + 10., 26., 28.), "close") {
                if !tab.any_live() {
                    self.close(i);
                    break;
                } else {
                    self.confirm = Some(Confirm::Close(i));
                }
            }
            if go {
                self.switch_to(i);
            }
        }
        if !compact && self.tabs.is_empty() {
            sub(ui, R::new(24., list.y, r.w - 35., 28.), "暂无打开的会话");
        }
        if compact {
            if icon_btn(ui, R::new(10., r.bottom() - 107., 42., 40.), "terminal") {
                self.local();
            }
            return;
        }
        let local = R::new(16., r.bottom() - 110., r.w - 32., 39.);
        if ui.clickable(local, |p, h, _| {
            p.rounded(
                local,
                8.,
                if h { mix(t.soft, t.text, 0.08) } else { t.soft },
            );
            icon(p, "terminal", local.x + 21., local.cy(), t.muted);
            p.text(
                R::new(local.x + 42., local.y, local.w - 48., local.h),
                "本地终端",
                Text::new(14., t.text),
            );
            icon(p, "plus", local.right() - 20., local.cy(), t.muted);
        }) {
            self.local();
        }
        rule(ui, R::new(20., r.bottom() - 62., r.w - 40., 1.));
    }
    fn home_view(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        title(ui, R::new(r.x, r.y, r.w, 38.), "连接管理");
        self.editor.field(
            ui,
            "query",
            R::new(r.right() - 286., r.y, 286., 37.),
            &self.query,
            "搜索主机或分组",
        );
        let w = (r.w - 28.) / 3.;
        let cards = [
            ("SSH", "远程终端与 SFTP", "key", ACCENT, Protocol::Ssh),
            ("Telnet", "交互登录", "network", ACCENT, Protocol::Telnet),
            (
                "本地终端",
                "系统 Shell",
                "terminal",
                ACCENT,
                Protocol::Local,
            ),
        ];
        for (i, (label, desc, logo, color, protocol)) in cards.into_iter().enumerate() {
            let a = R::new(r.x + i as f32 * (w + 14.), r.y + 62., w, 78.);
            let c = if self.config.palette == 1 {
                ink(t, color)
            } else {
                [t.accent, ink(t, 0x9bb8ac), ink(t, GOLD)][i]
            };
            if ui.clickable(a, |p, h, _| {
                p.rounded(a, 12., if h { c } else { t.border });
                p.rounded(a.inset(1.), 11., t.surface);
                let icon_r = R::new(a.x + 16., a.cy() - 20., 40., 40.);
                p.rounded(icon_r, 11., mix(t.surface, c, 0.12));
                icon(p, logo, icon_r.cx(), a.cy(), c);
                p.text(
                    R::new(a.x + 69., a.cy() - 24., w - 89., 25.),
                    label,
                    Text::new(16., t.text).bold(),
                );
                p.text(
                    R::new(a.x + 69., a.cy() + 3., w - 83., 22.),
                    desc,
                    Text::new(12.5, t.muted),
                );
                icon(
                    p,
                    "arrow",
                    a.right() - 18.,
                    a.cy(),
                    if h { c } else { t.muted },
                );
            }) {
                if protocol == Protocol::Local {
                    self.local();
                } else {
                    self.form(
                        Profile {
                            protocol,
                            ..Profile::default()
                        },
                        None,
                    );
                }
            }
        }
        bold(
            ui,
            R::new(r.x, r.y + 161., 220., 34.),
            &format!("已保存   {}", self.config.connections.len()),
            17.,
            t.text,
        );
        let list = R::new(r.x, r.y + 207., r.w, r.h - 207.);
        panel(ui, list);
        let q = self.query.to_lowercase();
        let mut indices: Vec<_> = self
            .config
            .connections
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                q.is_empty()
                    || format!(
                        "{} {} {} {} {}",
                        p.name,
                        p.username,
                        p.host,
                        p.group,
                        p.protocol.label()
                    )
                    .to_lowercase()
                    .contains(&q)
            })
            .map(|(i, _)| i)
            .collect();
        indices.sort_by_key(|&i| !self.config.connections[i].favorite);
        if indices.is_empty() {
            let (x, y) = (list.cx(), list.cy() - 37.);
            for (dx, h) in [
                (-60., 15.),
                (-47., 29.),
                (-34., 43.),
                (34., 43.),
                (47., 29.),
                (60., 15.),
            ] {
                fill(
                    ui,
                    R::new(x + dx - 2., y - h / 2., 4., h),
                    2.,
                    mix(t.surface, t.accent, 0.34),
                );
            }
            fill(
                ui,
                R::new(x - 23., y - 23., 46., 46.),
                12.,
                mix(t.surface, t.accent, 0.14),
            );
            icon(&mut ui.paint, "host", x, y, t.accent);
            ui.paint.text(
                R::new(list.x, y + 40., list.w, 28.),
                if q.is_empty() {
                    "暂无已保存的连接"
                } else {
                    "没有匹配的连接"
                },
                Text::new(15., t.muted).center(),
            );
            return;
        }
        let cap = ((list.h - 12.) / 64.) as usize;
        self.bars
            .list(ui, list, &mut self.scroll, indices.len(), cap);
        for (row, &i) in indices.iter().skip(self.scroll).take(cap).enumerate() {
            let a = R::new(
                list.x + 8.,
                list.y + 6. + row as f32 * 64.,
                list.w - 16.,
                62.,
            );
            let p = &self.config.connections[i];
            let endpoint = if p.protocol == Protocol::Ssh {
                p.account()
            } else {
                p.endpoint()
            };
            let online = self.tabs.iter().any(|tab| {
                tab.status == Status::Live
                    && tab.profile.endpoint() == p.endpoint()
                    && tab.profile.protocol == p.protocol
            });
            let go = ui.clickable(R::new(a.x + 40., a.y, a.w - 186., a.h), |paint, h, _| {
                if h {
                    paint.rounded(a, 8., t.soft);
                }
                let c = if online { t.accent } else { t.muted };
                paint.text(
                    R::new(a.x + 50., a.y + 7., a.w * 0.49, 24.),
                    &p.name,
                    Text::new(15., t.text).bold(),
                );
                paint.text(
                    R::new(a.x + 50., a.y + 31., a.w * 0.49, 20.),
                    &endpoint,
                    Text::new(12.5, t.muted),
                );
                paint.text(
                    R::new(a.x + a.w * 0.56, a.y, a.w * 0.44 - 227., a.h),
                    &p.group,
                    Text::new(13., t.muted),
                );
                badge(
                    paint,
                    R::new(a.right() - 207., a.cy() - 11., 64., 22.),
                    p.protocol.label(),
                    c,
                    t.surface,
                );
            });
            if btn(ui, R::new(a.right() - 134., a.cy() - 16., 58., 32.), "编辑") {
                self.form(p.clone(), Some(i));
                return;
            }
            if ghost(
                ui,
                R::new(a.x + 3., a.cy() - 16., 36., 32.),
                if p.favorite { "★" } else { "☆" },
            ) {
                self.config.connections[i].favorite ^= true;
                self.save();
            }
            if go
                || button(
                    ui,
                    R::new(a.right() - 68., a.cy() - 16., 59., 32.),
                    "连接",
                    4,
                )
            {
                self.connect_profile(i);
                return;
            }
        }
    }
    fn connection_view(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        let w = r.w.min(710.);
        let x = r.cx() - w / 2.;
        let y = r.y;
        title(
            ui,
            R::new(x, y, w, 36.),
            if self.form.index.is_some() {
                "编辑连接"
            } else {
                "新建连接"
            },
        );
        if ghost(ui, R::new(x + w - 70., y, 70., 36.), "返回") {
            self.page(Page::Home);
            return;
        }
        let p = &mut self.form.profile;
        let mut protocol = (p.protocol == Protocol::Telnet) as usize;
        if ui.at(R::new(x, y + 52., w, 40.), |ui| {
            ui.segmented(&["SSH  /  SFTP", "Telnet"], &mut protocol)
        }) {
            p.protocol = if protocol == 0 {
                Protocol::Ssh
            } else {
                Protocol::Telnet
            };
            self.form.port = p.protocol.port().to_string();
            self.form.secret = Default::default();
            p.remember = false;
            self.editor.focus("host");
        }
        let ssh = protocol == 0;
        let gap = if r.h >= 660. { 82. } else { 70. };
        let mut row = y + 107.;
        let half = w * 0.5 - 8.;
        let mut field = |ui: &mut Ui, id, x, y, w, label: &str, value: &str, hint: &str| {
            sub(ui, R::new(x, y, w, 20.), label);
            self.editor
                .field(ui, id, R::new(x, y + 24., w, 37.), value, hint);
        };
        field(
            ui,
            "host",
            x,
            row,
            w - 144.,
            "主机地址",
            &p.host,
            "IP 地址或域名",
        );
        field(
            ui,
            "port",
            x + w - 128.,
            row,
            128.,
            "端口",
            &self.form.port,
            "自动",
        );
        row += gap;
        field(
            ui,
            "name",
            x,
            row,
            half,
            "连接名称",
            &p.name,
            "默认使用主机地址",
        );
        field(
            ui,
            "group",
            x + half + 16.,
            row,
            half,
            "分组",
            &p.group,
            "可选",
        );
        row += gap;
        if ssh {
            field(ui, "user", x, row, half, "用户名", &p.username, "SSH 用户");
            let mut auth = p.auth as usize;
            sub(ui, R::new(x + half + 16., row, half, 20.), "认证方式");
            if ui.at(R::new(x + half + 16., row + 24., half, 37.), |ui| {
                ui.segmented(&["密码", "私钥", "Agent"], &mut auth)
            }) {
                p.auth = [Auth::Password, Auth::Key, Auth::Agent][auth];
                self.form.secret = Default::default();
                p.remember = false;
            }
            row += gap;
            if p.auth != Auth::Agent {
                field(
                    ui,
                    "secret",
                    x,
                    row,
                    half,
                    if auth == 0 { "密码" } else { "私钥口令" },
                    self.form.secret.as_str(),
                    if p.remember {
                        "留空使用已保存的密码"
                    } else if auth == 0 {
                        "仅在本终端内存中保留"
                    } else {
                        "可选"
                    },
                );
                if p.auth == Auth::Password {
                    ui.at(R::new(x + half + 16., row + 28., half, 32.), |ui| {
                        ui.checkbox("用系统钥匙串记住密码", &mut p.remember)
                    });
                } else {
                    field(
                        ui,
                        "key",
                        x + half + 16.,
                        row,
                        half - 66.,
                        "私钥文件",
                        &p.key_path,
                        "~/.ssh/id_ed25519",
                    );
                    if btn(ui, R::new(x + w - 60., row + 24., 60., 37.), "浏览")
                        && let Some(path) = rfd::FileDialog::new().pick_file()
                    {
                        p.key_path = path.to_string_lossy().into_owned();
                    }
                }
                row += gap;
            }
            field(
                ui,
                "remote",
                x,
                row,
                half,
                "SFTP 初始目录",
                &p.remote_path,
                "远端主目录",
            );
        } else {
            text(
                ui,
                R::new(x, row, w, 42.),
                "Telnet 明文传输。请在可信网络中使用，连接后在终端内登录。",
                13.,
                ink(t, GOLD),
            );
        }
        let enc_x = x + half + 16.;
        let enc_y = row + if ssh { 0. } else { 44. };
        sub(ui, R::new(enc_x, enc_y, half, 20.), "终端编码");
        let mut encoding = usize::from(p.gbk);
        if ui.at(R::new(enc_x, enc_y + 24., half, 37.), |ui| {
            ui.segmented(&["UTF-8", "GBK"], &mut encoding)
        }) {
            p.gbk = encoding == 1;
        }
        row += if ssh { gap + 8. } else { 115. };
        rule(ui, R::new(x, row, w, 1.));
        if let Some(i) = self.form.index {
            if danger(ui, R::new(x, row + 17., 74., 36.), "删除") {
                self.confirm = Some(Confirm::Delete(i));
            }
            if self.config.fingerprints.contains_key(&p.endpoint())
                && ghost(ui, R::new(x + 82., row + 17., 104., 36.), "忘记指纹")
            {
                self.confirm = Some(Confirm::ForgetKey(i));
            }
        }
        if btn(ui, R::new(x + w - 220., row + 17., 90., 37.), "仅保存") {
            let r = self.submit(false);
            self.check(r);
        } else if primary(ui, R::new(x + w - 119., row + 17., 119., 37.), "保存并连接") {
            let r = self.submit(true);
            self.check(r);
        }
    }
    fn confirm_view(&mut self, ui: &mut Ui, b: R, action: Confirm) {
        let t = ui.theme;
        let a = R::new(b.cx() - 246., b.cy() - 100., 492., 200.);
        panel(ui, a);
        let (label, msg) = match action {
            Confirm::CloseLane => ("关闭终端", "当前终端的任务会中止，其他终端和会话日志保留。"),
            Confirm::Clean(true) => (
                "清理全部",
                "永久删除本窗口未在记录的归档和外部打开生成的副本。",
            ),
            Confirm::Clean(false) => (
                "清理旧记录",
                "永久删除 30 天前开始且本窗口未在记录的归档及副本。",
            ),
            Confirm::RemoveArchive(_) => {
                ("删除归档", "将永久删除这次会话的全部归档文本和原始输出。")
            }
            Confirm::Close(_) => ("关闭会话", "正在运行的命令和传输将中止。"),
            Confirm::Delete(_) => ("删除连接", "将移除连接和记住的密码，已打开的会话不受影响。"),
            Confirm::Quit if self.config.restore_sessions => (
                "退出应用",
                "下次启动可恢复会话。要保留运行中的任务，请选择最小化。",
            ),
            Confirm::Quit => ("退出应用", "最小化可保留会话。退出将中止正在运行的任务。"),
            Confirm::Clear => ("清空记录", "此操作无法撤销。已固定的历史命令会保留。"),
            Confirm::Forget => ("清除密码", "从系统钥匙串移除记住的密码。"),
            Confirm::ForgetKey(_) => ("忘记指纹", "下次连接必须重新核对服务器指纹。"),
            Confirm::Import => ("导入配置", "将替换连接、记录和偏好，并清除已保存的密码。"),
        };
        title(ui, R::new(a.x + 26., a.y + 24., 440., 36.), label);
        text(
            ui,
            R::new(a.x + 26., a.y + 68., 440., 30.),
            msg,
            14.,
            t.muted,
        );
        if action == Confirm::Quit
            && primary(ui, R::new(a.x + 26., a.bottom() - 65., 105., 38.), "最小化")
        {
            self.confirm = None;
            self.chrome.op = Some(crate::chrome::WindowOp::Min);
        }
        if btn(
            ui,
            R::new(a.right() - 228., a.bottom() - 65., 84., 38.),
            "取消",
        ) {
            self.confirm = None;
        }
        if danger(
            ui,
            R::new(a.right() - 134., a.bottom() - 65., 108., 38.),
            label,
        ) {
            let result = self.confirm(action);
            self.check(result);
        }
    }
}
