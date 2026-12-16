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
        self.poll();
        ui.theme = palette(self.config.light);
        let t = ui.theme;
        ui.clear(t.background);
        let b = ui.bounds();
        let focus = self.editor.focus;
        self.editor.fields.clear();
        if let Some(confirm) = self.confirm {
            self.confirm_view(ui, b, confirm);
        } else if self.switcher.open {
            self.draw_switcher(ui, b);
        } else {
            let width = if b.w >= 1080. { 230. } else { 194. };
            self.sidebar(ui, R::new(0., 0., width, b.h));
            let main = R::new(width, 0., b.w - width, b.h);
            let page = main.inset(if b.w >= 1080. { 32. } else { 22. });
            match self.page {
                Page::Home => self.home_view(ui, page),
                Page::Form => self.connection_view(ui, page),
                Page::Session => self.workspace(ui, main),
                Page::Recordings => self.recordings(ui, page),
                Page::Settings => self.settings(ui, page),
                _ => self.library(ui, page),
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
        rule(ui, R::new(r.right() - 1., 0., 1., r.h));
        fill(ui, R::new(20., 23., 34., 34.), 10., t.accent);
        icon(
            &mut ui.paint,
            "logo",
            37.,
            40.,
            if self.config.light {
                0xffffff
            } else {
                0x192636
            },
        );
        bold(
            ui,
            R::new(65., 17., r.w - 70., 46.),
            "LumaTerm",
            19.5,
            t.text,
        );
        let nav = [
            (Page::Home, "连接管理", "host"),
            (Page::Commands, "快捷命令", "bolt"),
            (Page::History, "命令历史", "history"),
            (Page::Staging, "暂存区", "archive"),
            (Page::Recordings, "终端归档", "folder"),
            (Page::Settings, "偏好设置", "settings"),
        ];
        let list = R::new(12., 340., r.w - 24., r.h - 472.);
        let count = (list.h / 51.) as usize;
        if self.reveal_tab || count != self.sidebar_capacity {
            self.reveal_tab = false;
            self.sidebar_capacity = count;
            crate::switcher::reveal(&mut self.tab_scroll, self.active, count);
        }
        self.tab_scroll = self.tab_scroll.min(self.tabs.len().saturating_sub(count));
        let selected = nav.iter().position(|(page, _, _)| {
            self.page == *page || *page == Page::Home && self.page == Page::Form
        });
        let target = match selected {
            Some(5) => r.h - 58.,
            Some(i) => 77. + i as f32 * 40.,
            None => 340. + (self.active as f32 - self.tab_scroll as f32) * 51. + 4.,
        };
        let duration = if self.config.animations {
            Duration::from_millis(150)
        } else {
            Duration::ZERO
        };
        let indicator = ui.animate(target, duration);
        if selected.is_some() || (target >= 340. && target < r.h - 128.) {
            fill(ui, R::new(3., indicator + 10., 3., 19.), 1.5, t.accent);
        }
        for (i, (page, label, logo)) in nav.into_iter().enumerate() {
            let area = R::new(
                12.,
                if i == 5 {
                    r.h - 58.
                } else {
                    77. + i as f32 * 40.
                },
                r.w - 24.,
                39.,
            );
            let selected = self.page == page || page == Page::Home && self.page == Page::Form;
            if ui.clickable(area, |p, h, _| {
                if selected || h {
                    p.rounded(
                        area,
                        8.,
                        if selected {
                            mix(t.surface, t.accent, 0.11)
                        } else {
                            t.soft
                        },
                    );
                }
                let c = if selected {
                    t.accent
                } else if h {
                    t.text
                } else {
                    t.muted
                };
                icon(p, logo, area.x + 22., area.cy(), c);
                p.text(
                    R::new(area.x + 44., area.y, area.w - 45., area.h),
                    label,
                    Text::new(14., if selected { c } else { t.text }),
                );
            }) {
                self.page(page);
                if page == Page::Recordings {
                    self.archive.list();
                }
            }
        }
        rule(ui, R::new(20., 290., r.w - 40., 1.));
        sub(
            ui,
            R::new(23., 302., r.w - 60., 30.),
            &format!("会话   {}", self.tabs.len()),
        );
        if icon_btn(ui, R::new(r.w - 84., 301., 30., 30.), "search") {
            self.show_switcher();
        }
        if icon_btn(ui, R::new(r.w - 49., 301., 30., 30.), "plus") {
            self.form(Profile::default(), None);
        }
        scroll(
            ui,
            list,
            &mut self.tab_scroll,
            self.tabs.len(),
            count,
            self.editor.mouse,
        );
        for i in (self.tab_scroll..self.tabs.len()).take(count) {
            let tab = &self.tabs[i];
            let active = self.page == Page::Session && self.active == i;
            let a = R::new(
                list.x,
                list.y + 51. * (i - self.tab_scroll) as f32,
                list.w,
                48.,
            );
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
                if matches!(tab.status, Status::Closed(_)) {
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
        if self.tabs.is_empty() {
            sub(ui, R::new(24., 340., r.w - 35., 28.), "暂无打开的会话");
        }
        let local = R::new(16., r.h - 116., r.w - 32., 39.);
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
        rule(ui, R::new(20., r.h - 68., r.w - 40., 1.));
    }
    fn home_view(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        title(ui, R::new(r.x, r.y, r.w, 38.), "连接管理");
        if primary(ui, R::new(r.right() - 116., r.y, 116., 38.), "＋  新建连接") {
            self.form(Profile::default(), None);
        }
        sub(ui, R::new(r.x, r.y + 57., r.w, 24.), "快速开始");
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
            let a = R::new(r.x + i as f32 * (w + 14.), r.y + 90., w, 90.);
            let c = ink(t, color);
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
            R::new(r.x, r.y + 215., 220., 36.),
            &format!("已保存的连接   {}", self.config.connections.len()),
            17.,
            t.text,
        );
        self.editor.field(
            ui,
            "query",
            R::new(r.right() - 286., r.y + 213., 286., 37.),
            &self.query,
            "搜索名称、主机、分组或协议",
        );
        let list = R::new(r.x, r.y + 270., r.w, r.h - 270.);
        panel(ui, list);
        let q = self.query.to_lowercase();
        let mut indices: Vec<_> = self
            .config
            .connections
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                format!(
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
            let (a, b) = if q.is_empty() {
                ("还没有保存的连接", "选择上方的 SSH 或 Telnet 开始连接")
            } else {
                ("没有匹配的连接", "试试主机地址或分组名称")
            };
            ui.paint.text(
                R::new(list.x, y + 39., list.w, 28.),
                a,
                Text::new(16., t.text).bold().center(),
            );
            ui.paint.text(
                R::new(list.x, y + 70., list.w, 24.),
                b,
                Text::new(13., t.muted).center(),
            );
            return;
        }
        let cap = ((list.h - 12.) / 64.) as usize;
        scroll(
            ui,
            list,
            &mut self.scroll,
            indices.len(),
            cap,
            self.editor.mouse,
        );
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
            self.form.port = if protocol == 0 {
                self.config.default_port
            } else {
                23
            }
            .to_string();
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
                        "仅用于本次认证"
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
        ui.at(
            R::new(x + half + 16., row + if ssh { 29. } else { 58. }, half, 29.),
            |ui| ui.checkbox("使用 GBK 编码", &mut p.gbk),
        );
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
            Confirm::Disconnect(_) => ("断开连接", "将保留当前终端画面和日志，可以稍后重新连接。"),
            Confirm::RemoveArchive(_) => {
                ("删除归档", "将永久删除这次会话的全部归档文本和原始输出。")
            }
            Confirm::Close(_) => ("关闭会话", "正在运行的命令和传输将中止。"),
            Confirm::Delete(_) => ("删除连接", "将移除连接和记住的密码，已打开的会话不受影响。"),
            Confirm::Quit => ("退出 LumaTerm", "所有会话将断开，未完成的操作会中止。"),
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
