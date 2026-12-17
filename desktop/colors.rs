//! Only overrides are persisted. Each preset keeps its own choices, and
//! changing one role never rewrites the source text or terminal ANSI runs.
use crate::{app::App, config::Config, widgets::*};
use luma_ui::{Color, Text as Label, Theme, Ui, mix};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Role {
    Accent,
    Border,
    Text,
    Secondary,
    Terminal,
    Background,
    Cursor,
    Selection,
    Body,
    Timestamp,
    Command,
    Info,
    Warning,
    Error,
    Debug,
    Trace,
    Focus,
    Tip,
    Caution,
    Alert,
    Success,
    Link,
    Code,
    Number,
}
use Role::*;

const ITEMS: [(Role, &str); 24] = [
    (Accent, "主题色"),
    (Border, "边框"),
    (Text, "界面文字"),
    (Secondary, "次要文字"),
    (Terminal, "终端文字"),
    (Background, "终端背景"),
    (Cursor, "光标"),
    (Selection, "终端选区"),
    (Body, "日志正文"),
    (Timestamp, "时间"),
    (Command, "命令"),
    (Info, "INFO"),
    (Warning, "WARN"),
    (Error, "ERROR"),
    (Debug, "DEBUG"),
    (Trace, "TRACE"),
    (Focus, "重点词"),
    (Tip, "提示词"),
    (Caution, "注意词"),
    (Alert, "警告词"),
    (Success, "成功"),
    (Link, "链接"),
    (Code, "代码关键字"),
    (Number, "数值"),
];
pub const KEYWORDS: [Role; 4] = [Focus, Tip, Caution, Alert];
pub const LEVEL: [Role; 5] = [Info, Warning, Error, Debug, Trace];

// Append new roles at the end to keep existing saved indices stable.
#[derive(Default, Clone, Copy, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Colors([Option<Color>; ITEMS.len()]);

impl Config {
    pub fn colors(&self) -> Colors {
        self.theme_colors[self.palette.min(3)]
    }
}
impl Colors {
    pub fn get(&self, role: Role, default: Color) -> Color {
        self.0[role as usize].map_or(default, |color| color & 0xffffff)
    }
    pub fn interface(&self, mut t: Theme) -> Theme {
        t.text = self.get(Text, t.text);
        t.muted = self.get(Secondary, t.muted);
        t.border = self.get(Border, t.border);
        if let Some(color) = self.0[Accent as usize] {
            t.accent = color & 0xffffff;
            t.hover = mix(t.accent, t.text, 0.17);
            t.pressed = mix(t.accent, t.background, 0.2);
        }
        t
    }
    pub fn logs(&self, t: Theme) -> Theme {
        let mut t = log_theme(t);
        t.text = self.get(Body, t.text);
        t.muted = self.get(Timestamp, t.muted);
        t
    }
    pub fn keyword(&self, i: usize, t: Theme) -> Color {
        self.get(KEYWORDS[i], ink(t, [BLUE, 0x9bb8ac, GOLD, RED][i]))
    }
    pub fn level(&self, i: usize, t: Theme) -> Color {
        self.get(LEVEL[i], ink(t, [t.muted, GOLD, RED, BLUE, 0xa2a9bb][i]))
    }
    fn resolve(&self, role: Role, base: Theme) -> Color {
        let ui = self.interface(base);
        let log = self.logs(ui);
        self.get(
            role,
            match role {
                Accent | Cursor => ui.accent,
                Border => ui.border,
                Text | Terminal => ui.text,
                Secondary => ui.muted,
                Background => ui.background,
                Selection => mix(self.get(Background, ui.background), ui.accent, 0.36),
                Body => log.text,
                Timestamp => log.muted,
                Command | Link | Code => log.accent,
                Info | Warning | Error | Debug | Trace => {
                    self.level(role as usize - Info as usize, log)
                }
                Focus | Tip | Caution | Alert => self.keyword(role as usize - Focus as usize, log),
                Success => ink(log, 0x9bb8ac),
                Number => ink(log, GOLD),
            },
        )
    }
}

pub struct Picker {
    colors: Colors,
    role: Role,
    pub hex: String,
    base: Theme,
}

fn parse(hex: &str) -> Option<Color> {
    let s = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(s, 16).ok()
}
impl Picker {
    pub fn new(cfg: &Config) -> Self {
        let mut p = Self {
            colors: cfg.colors(),
            role: Accent,
            hex: String::new(),
            base: palette(cfg.palette),
        };
        p.choose(Accent);
        p
    }
    fn choose(&mut self, role: Role) {
        self.role = role;
        self.hex = format!("#{:06X}", self.colors.resolve(role, self.base));
    }
    fn set(&mut self, value: Option<Color>) {
        self.colors.0[self.role as usize] = value;
        self.choose(self.role);
    }
    pub fn edit(&mut self) {
        if let Some(c) = parse(&self.hex) {
            self.colors.0[self.role as usize] = Some(c);
        }
    }
}

const CHIPS: [Color; 40] = [
    0xffffff, 0xcbd5e1, 0x94a3b8, 0x64748b, 0x475569, 0x334155, 0x1e293b, 0x131519, 0x0e141d,
    0x000000, 0xffb6bd, 0xffbf98, 0xffe4a1, 0xd4eda3, 0x9fe8bd, 0x85e7de, 0x99ddff, 0xabc5ff,
    0xc7b3ff, 0xffb6ef, 0xff747c, 0xff9c56, 0xf6cb51, 0xa3cf54, 0x38d795, 0x2fd9c6, 0x56c6f5,
    0x6699ff, 0xa382ff, 0xea7ac5, 0xb52640, 0xb64c15, 0x89560b, 0x42751e, 0x08703c, 0x00766b,
    0x075e86, 0x204dac, 0x6941bc, 0xa12679,
];

impl App {
    pub fn color_settings(&mut self, ui: &mut Ui, r: R) {
        let t = ui.theme;
        let x = r.x;
        let right = r.right();
        let y = r.y;
        let picker = self.picker.as_mut().unwrap();
        title(ui, R::new(x, y, 240., 38.), "自定义配色");
        if ghost(ui, R::new(right - 282., y, 102., 36.), "重置本主题") {
            picker.colors = Colors::default();
            picker.choose(picker.role);
            self.editor.focus("");
        }
        if btn(ui, R::new(right - 169., y, 76., 36.), "取消") {
            self.picker = None;
            self.editor.focus("");
            ui.request_redraw();
            return;
        }
        let valid = parse(&picker.hex).is_some();
        if primary(ui, R::new(right - 85., y, 85., 36.), "保存") {
            if !valid {
                self.notice("请输入六位十六进制颜色");
                return;
            }
            self.config.theme_colors[self.config.palette] = picker.colors;
            self.picker = None;
            self.editor.focus("");
            self.save();
            ui.request_redraw();
            return;
        }
        let page = picker.role as usize / 8;
        let mut index = page;
        if ui.at(R::new(x, y + 54., r.w.min(445.), 36.), |ui| {
            ui.segmented(&["界面与终端", "日志与级别", "文本高亮"], &mut index)
        }) {
            picker.choose(ITEMS[index * 8].0);
            self.editor.focus("");
            ui.request_redraw();
        }
        let step = (r.w + 8.) / 4.;
        for (i, &(role, label)) in ITEMS[index * 8..index * 8 + 8].iter().enumerate() {
            let a = R::new(
                x + (i % 4) as f32 * step,
                y + 106. + (i / 4) as f32 * 50.,
                step - 8.,
                42.,
            );
            let selected = role == picker.role;
            let c = picker.colors.resolve(role, picker.base);
            if ui.clickable(a, |p, h, _| {
                p.rounded(
                    a,
                    8.,
                    if selected {
                        t.accent
                    } else if h {
                        t.muted
                    } else {
                        t.border
                    },
                );
                p.rounded(a.inset(1.), 7., if selected { t.soft } else { t.surface });
                p.circle(a.x + 21., a.cy(), 9., t.border);
                p.circle(a.x + 21., a.cy(), 8., c);
                p.text(
                    R::new(a.x + 40., a.y, a.w - 48., a.h),
                    label,
                    Label::new(14., if selected { t.accent } else { t.text }),
                );
            }) {
                picker.choose(role);
                self.editor.focus("");
                ui.request_redraw();
            }
        }
        let w = (r.w * 0.5 - 14.).min(398.);
        let top = y + 224.;
        let value = picker.colors.resolve(picker.role, picker.base);
        fill(ui, R::new(x, top, 41., 37.), 7., t.border);
        fill(ui, R::new(x + 1., top + 1., 39., 35.), 6., value);
        self.editor.field(
            ui,
            "hex",
            R::new(x + 50., top, w - 146., 37.),
            &picker.hex,
            "#RRGGBB",
        );
        if !valid {
            fill(
                ui,
                R::new(x + 55., top + 35., w - 156., 2.),
                0.,
                ink(t, RED),
            );
        }
        if ghost(ui, R::new(x + w - 91., top, 91., 37.), "恢复默认") {
            picker.set(None);
            self.editor.focus("");
            ui.request_redraw();
        }
        let sw = (w + 5.) / 10.;
        for (i, &c) in CHIPS.iter().enumerate() {
            let chip = R::new(
                x + (i % 10) as f32 * sw,
                top + 56. + (i / 10) as f32 * 32.,
                sw - 5.,
                27.,
            );
            if ui.clickable(chip, |p, hover, _| {
                let selected = hover || c == value;
                p.rounded(chip, 6., if selected { t.text } else { t.border });
                p.rounded(chip.inset(if selected { 2. } else { 1. }), 5., c);
            }) {
                picker.set(Some(c));
                self.editor.focus("");
                ui.request_redraw();
            }
        }
        let mut components = value.to_be_bytes();
        for (i, label) in ["R", "G", "B"].iter().enumerate() {
            let by = top + 204. + i as f32 * 42.;
            let mut v = f32::from(components[i + 1]);
            sub(ui, R::new(x, by, 24., 30.), label);
            if ui.at(R::new(x + 25., by, w - 74., 30.), |ui| {
                ui.slider(&mut v, 0.0..=255.0)
            }) {
                components[i + 1] = v.round() as u8;
                picker.set(Some(u32::from_be_bytes(components)));
                self.editor.focus("");
                ui.request_redraw();
            }
            ui.paint.text(
                R::new(x + w - 44., by, 44., 30.),
                &format!("{v:.0}"),
                Label::new(13., t.muted).right(),
            );
        }
        let a = R::new(x + w + 26., top, r.w - w - 26., 324.);
        let c = picker.colors;
        let preview = c.interface(picker.base);
        let log = c.logs(preview);
        fill(ui, a, 10., preview.border);
        fill(ui, a.inset(1.), 9., preview.background);
        let inner = a.inset(15.);
        let at = |n: f32| R::new(inner.x, inner.y + n, inner.w, 24.);
        bold(ui, at(0.), "LumaTerm", 15., preview.text);
        ui.paint
            .text(at(0.), "实时预览", Label::new(13., preview.muted).right());
        fill(
            ui,
            R::new(inner.x, inner.y + 34., inner.w, 42.),
            6.,
            c.resolve(Background, picker.base),
        );
        text(
            ui,
            R::new(inner.x + 9., inner.y + 34., 40., 42.),
            ">",
            15.,
            preview.accent,
        );
        fill(
            ui,
            R::new(inner.x + 30., inner.y + 44., 47., 22.),
            3.,
            c.resolve(Selection, picker.base),
        );
        text(
            ui,
            R::new(inner.x + 34., inner.y + 34., 160., 42.),
            "echo   LumaTerm",
            14.,
            c.resolve(Terminal, picker.base),
        );
        fill(
            ui,
            R::new(inner.x + 160., inner.y + 45., 2., 20.),
            0.,
            c.resolve(Cursor, picker.base),
        );
        text(ui, at(86.), "09:41:03", 13., log.muted);
        bold(
            ui,
            R::new(inner.x + 77., inner.y + 86., inner.w - 77., 24.),
            "tail -f app.log",
            14.,
            c.resolve(Command, picker.base),
        );
        for (i, label) in crate::terminal::LEVELS.iter().enumerate() {
            let step = inner.w / 5.;
            badge(
                &mut ui.paint,
                R::new(inner.x + step * i as f32, inner.y + 123., step - 3., 21.),
                label,
                c.level(i, log),
                log.background,
            );
        }
        text(ui, at(154.), "service ready", 14., log.text);
        let mut highlights = crate::rich::Highlights::default().colors(c);
        let mut render = crate::rich::Render {
            mono: &mut self.mono,
            theme: log,
            size: 14.,
            search: None,
            highlights: &mut highlights,
        };
        for (i, (s, kind)) in [
            ("连接成功   24 ms   https://host", crate::rich::Kind::Plain),
            ("let retries = 3", crate::rich::Kind::Code),
        ]
        .into_iter()
        .enumerate()
        {
            render.draw_range(
                &mut ui.paint,
                at(183. + i as f32 * 31.),
                s,
                kind,
                0..s.len(),
                &[],
            );
        }
        let sample = "重点   提示   注意   警告";
        static KEYWORDS_PREVIEW: std::sync::LazyLock<crate::rich::Keywords> =
            std::sync::LazyLock::new(|| {
                crate::rich::Keywords::new(&crate::rich::KEYWORD_STYLES.map(String::from))
            });
        let mut highlights = crate::rich::Highlights::new(&KEYWORDS_PREVIEW).colors(c);
        crate::rich::Render {
            mono: &mut self.mono,
            theme: log,
            size: 14.,
            search: None,
            highlights: &mut highlights,
        }
        .draw_range(
            &mut ui.paint,
            at(258.),
            sample,
            crate::rich::Kind::Plain,
            0..sample.len(),
            &[],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Page, config::Profile};
    #[test]
    fn preset_overrides_survive_saving_and_are_independent() {
        let mut cfg = Config::default();
        let mut picker = Picker::new(&cfg);
        assert_eq!(parse("#AF01ff"), Some(0xaf01ff));
        assert_eq!(parse("zzzzzz"), None);
        assert_eq!(parse("#ffff"), None);
        for (i, (role, _)) in ITEMS.into_iter().enumerate() {
            assert_eq!(role as usize, i);
            picker.choose(role);
            picker.set(Some(0xbbee00 + i as u32));
        }
        cfg.theme_colors[0] = picker.colors;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("test.json");
        cfg.save(&path, false).unwrap();
        let mut cfg = Config::load(&path).unwrap();
        for (i, (role, _)) in ITEMS.into_iter().enumerate() {
            assert_eq!(cfg.colors().resolve(role, palette(0)), 0xbbee00 + i as u32);
        }
        cfg.palette = 3;
        assert_eq!(cfg.colors().interface(palette(3)).text, palette(3).text);
        cfg.palette = 0;
        picker.choose(Error);
        picker.set(None);
        let theme = log_theme(palette(0));
        assert_eq!(picker.colors.level(2, theme), ink(theme, RED));
        assert_ne!(picker.colors.level(2, theme), cfg.colors().level(2, theme));
    }

    #[test]
    fn cancel_is_local_and_old_port_preferences_do_not_override_connections() {
        let cfg: Config = serde_json::from_str(r#"{"defaultPort":2222}"#).unwrap();
        let mut app = App::new(cfg, None, None);
        app.page(Page::Settings);
        app.picker = Some(Picker::new(&app.config));
        app.editor.focus("hex");
        app.key("\x01").unwrap();
        app.key("#abcdef").unwrap();
        assert_eq!(app.picker.as_ref().unwrap().colors.get(Accent, 0), 0xabcdef);
        app.key("\x1b").unwrap();
        assert!(app.picker.is_none());
        assert_eq!(app.config.colors().get(Accent, 0), 0);
        app.form(Profile::default(), None);
        assert_eq!(app.form.port, "22");
        app.form(
            Profile {
                port: 8022,
                ..Default::default()
            },
            None,
        );
        assert_eq!(app.form.port, "8022");
    }
}
