use crate::{
    app::{App, Confirm, Page},
    session::Secret,
    terminal::Mode,
    widgets::*,
};
use anyhow::{Context, Result, ensure};
use luma_ui::{Pixmap, Text, Ui, mix};
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub const HEIGHT: f32 = 44.;
pub enum WindowOp {
    Min,
    Zoom,
}
#[derive(Default)]
pub struct Chrome {
    pub op: Option<WindowOp>,
    pub splash: Option<Instant>,
    pub welcome: bool,
    pub help: Option<usize>,
    pub wall: Option<Pixmap>,
    pub snapshot: Option<Pixmap>,
    pub secret: Option<Secret>,
    pub marker: Option<(u64, usize, String)>,
    pub zoomed: bool,
    pub inspect: Option<(String, crate::rich::Kind, usize)>,
    pub levels: bool,
}
fn decode(path: &Path) -> Result<Pixmap> {
    let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let source = reader.decode()?;
    let thumb = source.thumbnail(1440, 1000).into_rgba8();
    let mut layer = Pixmap::new(thumb.width(), thumb.height()).context("无效图片")?;
    for (src, dst) in thumb.pixels().zip(layer.data_mut().as_chunks_mut::<4>().0) {
        let a = src.0[3] as u32 * 45 / 255;
        for i in 0..3 {
            dst[i] = (src.0[i] as u32 * a / 255) as u8;
        }
        dst[3] = a as u8;
    }
    Ok(layer)
}
impl App {
    pub fn startup(&mut self, local: bool) {
        if let Some(p) = &self.config.wallpaper {
            match decode(p) {
                Ok(im) => self.chrome.wall = Some(im),
                Err(_) => self.notice("背景图不可用"),
            }
        }
        if !local {
            self.chrome.welcome = !self.config.guided;
            if self.config.animations {
                self.chrome.splash = Some(Instant::now());
            }
        }
    }
    pub fn wallpaper(&mut self) -> Result<()> {
        if let Some(p) = rfd::FileDialog::new()
            .add_filter("图片", &["jpg", "jpeg", "png", "webp"])
            .pick_file()
        {
            ensure!(p.metadata()?.len() < 48 * 1024 * 1024, "图片超过 48 MiB");
            self.chrome.wall = Some(decode(&p)?);
            self.config.wallpaper = Some(p);
            self.save();
        }
        Ok(())
    }
    pub fn overlay(&self) -> bool {
        self.confirm.is_some()
            || self.chrome.inspect.is_some()
            || self.switcher.open
            || self.chrome.help.is_some()
            || self.chrome.secret.is_some()
            || self.chrome.marker.is_some()
    }
    pub fn side_width(&self, b: R) -> f32 {
        match self.config.sidebar {
            1 => 62.,
            2 => 0.,
            _ if b.w >= 1080. => 218.,
            _ => 190.,
        }
    }
    pub fn cycle_side(&mut self) {
        self.config.sidebar = (self.config.sidebar + 1) % 3;
        self.reveal_tab = true;
        self.save();
    }
    pub fn request_close(&mut self) {
        self.chrome.secret = None;
        self.chrome.inspect = None;
        self.chrome.marker = None;
        self.chrome.help = None;
        self.switcher.open = false;
        self.confirm = Some(Confirm::Quit);
    }
    pub fn bar(&mut self, ui: &mut Ui, b: R) {
        let t = ui.theme;
        fill(ui, R::new(0., 0., b.w, HEIGHT), 0., t.surface);
        rule(ui, R::new(0., HEIGHT - 1., b.w, 1.));
        fill(ui, R::new(16., 9., 26., 26.), 8., t.accent);
        icon(
            &mut ui.paint,
            "logo",
            29.,
            22.,
            if self.config.light {
                0xffffff
            } else {
                0x111824
            },
        );
        bold(ui, R::new(52., 0., 100., HEIGHT), "LumaTerm", 16., t.text);
        if !self.chrome.welcome {
            let side = R::new(151., 5., 36., 34.);
            let mut hover = false;
            if ui.clickable(side, |_, h, _| hover = h) {
                self.cycle_side();
            }
            let col = if hover { t.accent } else { t.muted };
            if let Some(p) = R::new(160., 15., 18., 14.).rounded_path(3.) {
                ui.paint.stroke(&p, 1.35, col);
            }
            ui.paint.line(&[(166., 15.), (166., 29.)], 1.3, col);
            if self.config.sidebar != 2 {
                fill(
                    ui,
                    R::new(
                        162.,
                        17.,
                        if self.config.sidebar == 1 { 1. } else { 3. },
                        10.,
                    ),
                    1.,
                    col,
                );
            }
            if icon_btn(ui, R::new(192., 5., 34., 34.), "search") {
                self.show_switcher();
            }
            if ghost(ui, R::new(b.w - 225., 6., 76., 32.), "?   帮助") {
                self.chrome.help = Some(0);
            }
        }
        for i in 0..3 {
            let a = R::new(b.w - 138. + 46. * i as f32, 0., 46., HEIGHT - 1.);
            let (x, y) = (a.cx(), a.cy());
            if ui.clickable(a, |p, h, _| {
                if h {
                    p.rounded(a, 0., if i == 2 { 0xc44754 } else { t.soft });
                }
                let c = if i == 2 && h { 0xffffff } else { t.text };
                match i {
                    0 => p.line(&[(x - 5.5, y), (x + 5.5, y)], 1.3, c),
                    1 => {
                        if self.chrome.zoomed {
                            p.line(
                                &[
                                    (x - 3., y - 5.),
                                    (x - 3., y - 7.),
                                    (x + 7., y - 7.),
                                    (x + 7., y + 3.),
                                    (x + 5., y + 3.),
                                ],
                                1.2,
                                c,
                            );
                        }
                        if let Some(path) = R::new(x - 5., y - 5., 10., 10.).rounded_path(1.) {
                            p.stroke(&path, 1.2, c);
                        }
                    }
                    _ => icon(p, "close", x, y, c),
                }
            }) {
                match i {
                    0 => self.chrome.op = Some(WindowOp::Min),
                    1 => self.chrome.op = Some(WindowOp::Zoom),
                    _ => self.request_close(),
                }
            }
        }
    }
    pub fn splash(&mut self, ui: &mut Ui, b: R, start: Instant) {
        let t = ui.theme;
        let k = (start.elapsed().as_secs_f32() / 0.82).min(1.);
        let (x, y) = (b.cx(), b.cy() - 32.);
        for i in -10..=10 {
            for j in -5..=5 {
                let radius = ((i * i + j * j) as f32).sqrt();
                let alpha = (1. - radius / 10.).max(0.)
                    * (0.14 + 0.54 * (1. - (k * 13. - radius).abs() / 2.).max(0.));
                ui.paint.circle(
                    x + 38. * i as f32,
                    y + 38. * j as f32,
                    1.45,
                    mix(t.background, t.accent, alpha),
                );
            }
        }
        for i in 0..2 {
            let radius = if i == 0 { 61. } else { 71. };
            let path = (0..80)
                .map(|j| {
                    let angle = k * 5. + j as f32 * 0.045 + i as f32 * std::f32::consts::PI;
                    (x + angle.cos() * radius, y + angle.sin() * radius)
                })
                .collect::<Vec<_>>();
            ui.paint
                .line(&path, 1.7, mix(t.background, t.accent, 0.42 + 0.45 * k));
        }
        fill(ui, R::new(x - 40., y - 40., 80., 80.), 22., t.accent);
        let c = if self.config.light {
            0xffffff
        } else {
            t.background
        };
        ui.paint.line(
            &[(x - 20., y - 15.), (x - 6., y), (x - 20., y + 15.)],
            4.5,
            c,
        );
        ui.paint.line(
            &[(x + 1., y + 15.), (x + 22. * (k * 2.).min(1.), y + 15.)],
            4.5,
            c,
        );
        ui.paint.text(
            R::new(0., y + 94., b.w, 45.),
            "LumaTerm",
            Text::new(29., t.text).bold().center(),
        );
        if k >= 1. {
            self.chrome.splash = None;
            ui.request_redraw();
        } else {
            ui.request_redraw_after(Duration::from_millis(16));
        }
    }
    pub fn welcome(&mut self, ui: &mut Ui, b: R) {
        let t = ui.theme;
        let a = R::new(b.cx() - 298., b.cy() - 170., 596., 376.);
        panel(ui, a);
        let x = a.x + 35.;
        title(ui, R::new(x, a.y + 29., 510., 42.), "欢迎使用 LumaTerm");
        for (i, (logo, name, desc)) in [
            (
                "terminal",
                "打开终端",
                "本地、SSH 或 Telnet，同一个会话可开多个终端。",
            ),
            ("history", "回看输出", "用时间线定位命令，标记起点与终点。"),
            (
                "folder",
                "自动归档",
                "输出可能含敏感内容，默认以明文保存在本机。",
            ),
        ]
        .iter()
        .enumerate()
        {
            let y = a.y + 94. + i as f32 * 61.;
            icon(&mut ui.paint, logo, x + 11., y + 11., t.accent);
            bold(ui, R::new(x + 37., y, 110., 24.), name, 14., t.text);
            sub(ui, R::new(x + 137., y, 390., 24.), desc);
        }
        let mut on = self.config.record_output;
        if ui.at(R::new(x, a.y + 258., 195., 29.), |ui| {
            ui.switch("自动保存输出", &mut on)
        }) {
            self.recording_toggle();
        }
        let local = btn(
            ui,
            R::new(a.right() - 279., a.y + 307., 114., 40.),
            "本地终端",
        );
        if primary(
            ui,
            R::new(a.right() - 155., a.y + 307., 120., 40.),
            "进入工作区",
        ) || local
        {
            self.config.guided = true;
            self.chrome.welcome = false;
            self.save();
            if local {
                self.local();
            }
        }
    }
    pub fn help(&mut self, ui: &mut Ui, b: R, step: usize) {
        let t = ui.theme;
        let x = self.side_width(b);
        let w = b.w - x;
        let top = HEIGHT;
        let mut steps = vec![(
            R::new(5., 4., 227., 36.),
            "窗口与切换",
            "拖动标题栏空白处移动窗口，双击最大化或还原。侧栏按钮在展开、窄栏、隐藏之间切换。放大镜或 Ctrl + Shift + P 查找会话。",
        )];
        if x > 0. {
            steps.push((R::new(4.,top+4.,x-8.,b.h-top-8.),"侧栏","连接、命令管理和归档在这里。会话旁的数字表示新输出，× 关闭整个会话。底部可开本地终端或更换主题。"));
        }
        let main = R::new(x + 8., top + 8., w - 16., b.h - top - 16.);
        match self.page{
            Page::Session=>{
                let tab=&self.tabs[self.active];
                steps.push((R::new(x+8.,top+6.,w-16.,69.),"会话视图","终端和日志随时切换。SSH 的文件页支持 SFTP 上传和下载。同一会话下的多个终端共用一份日志。"));
                if tab.mode==Mode::Logs{
                    steps.push((R::new(x+12.,top+82.,w-24.,93.),"查找与美化","点自动排版切回原文，行尾箭头查看详情。.* 开启正则，级别可多选。F3 定位匹配。AI 仅发送预览内容。"));
                    steps.push((R::new(b.w-w*0.27,top+174.,w*0.27-12.,b.h-top-280.),"命令时间线","悬停预览，单击展开整组输出。展开时间线后可为起点和终点加说明。滚动暂停跟随，End 回到最新。"));
                }else if tab.mode==Mode::Screen{
                    steps.push((R::new(x+10.,top+80.,w-20.,46.),"并行终端","＋ 新开一个独立终端，× 只关闭当前终端。点击终端输入，Ctrl + C 中断，Ctrl + Shift + C / V 复制粘贴。"));
                }else{steps.push((main,"文件","选择目录后单击文件操作按钮。左侧为本机，右侧为远端。"));}
                if tab.mode!=Mode::Files{steps.push((R::new(x+11.,b.h-95.,w-22.,82.),"命令栏","Ctrl + Shift + K 聚焦，↑ ↓ 选择历史，Tab 补全，Enter 执行，Esc 返回。行首空格只跳过历史，回显仍会归档。"));}
            }
            Page::Recordings=>{
                steps.push((R::new(x+14.,top+12.,w-28.,148.),"归档筛选","输入日期、时分或日期加时间，按 Enter 查询。单个会话可多选级别或用 .* 正则。点命令从对应位置往后看。"));
                steps.push((main,"保存与清理","可导出全文、当前筛选或原始字节。外部打开会生成本机明文副本。清理会跳过本窗口正在记录的会话。"));
            }
            Page::Settings=>steps.push((main,"偏好设置","选择主题、背景图和动画。AI 美化需要本机已配置的 DSH，日志发送前可以检查内容。")),
            Page::Home=>{steps.push((R::new(x+16.,top+16.,w-32.,204.),"打开连接","点击 SSH、Telnet 或本地终端。Ctrl + Shift + N 新建连接，Ctrl + Shift + T 打开本地终端。"));steps.push((R::new(x+16.,top+222.,w-32.,b.h-top-240.),"管理主机","按名称、分组、主机查找已保存的连接。收藏可将常用连接置顶。"));}
            Page::Form=>steps.push((main,"连接设置","填写主机和端口。SSH 首次连接需要核对指纹，记住的密码使用系统钥匙串。Telnet 只建议在可信网络使用。")),
            _=>steps.push((main,"命令管理","在快捷命令、历史和暂存区之间切换。可以将命令填入当前会话，检查后再执行。"))
        }
        let step = step.min(steps.len() - 1);
        let (spot, name, body) = steps[step];
        if let Some(path) = spot.rounded_path(9.) {
            ui.paint.stroke(&path, 2., t.accent);
        }
        let y = if spot.cy() < b.cy() { b.h - 244. } else { 72. };
        let a = R::new(
            if spot.w < w * 0.5 && spot.cx() > b.cx() {
                x + 18.
            } else {
                b.w - 472.
            },
            y,
            446.,
            205.,
        );
        panel(ui, a);
        let left = a.x + 22.;
        bold(ui, R::new(left, y + 15., 348., 34.), name, 18., t.text);
        for (i, line) in crate::library::wrap(body, 50).iter().enumerate() {
            text(
                ui,
                R::new(left, y + 54. + i as f32 * 22., 402., 22.),
                line,
                14.,
                t.muted,
            );
        }
        sub(
            ui,
            R::new(left, y + 154., 100., 32.),
            &format!("{} / {}", step + 1, steps.len()),
        );
        if icon_btn(ui, R::new(a.right() - 48., y + 12., 32., 32.), "close") {
            self.chrome.help = None;
        }
        if step > 0 && ghost(ui, R::new(a.right() - 198., y + 151., 80., 36.), "上一步") {
            self.chrome.help = Some(step - 1);
        }
        let more = step + 1 < steps.len();
        if primary(
            ui,
            R::new(a.right() - 110., y + 151., 88., 36.),
            if more { "下一步" } else { "完成" },
        ) {
            self.chrome.help = more.then_some(step + 1);
        }
    }
}
