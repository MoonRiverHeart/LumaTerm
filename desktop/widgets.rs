pub use luma_ui::Rect as R;
use luma_ui::{Color, Painter, Rect, Text, Theme, Ui, mix};

pub const ACCENT: Color = 0xa9bcd3;
pub const BLUE: Color = 0xa5b9d0;
pub const RED: Color = 0xd2a09d;
pub const GOLD: Color = 0xc7b292;

pub fn palette(variant: usize) -> Theme {
    if variant == 0 {
        Theme {
            background: 0x0e141d,
            surface: 0x171f2c,
            soft: 0x243347,
            border: 0x384d65,
            text: 0xedf4ff,
            muted: 0xaabbd0,
            accent: 0x82c3ff,
            hover: 0x94cbff,
            pressed: 0x5da4e8,
        }
    } else if variant == 2 {
        Theme {
            background: 0x111120,
            surface: 0x1c1d35,
            soft: 0x292943,
            border: 0x4b4d74,
            text: 0xeeeaff,
            muted: 0xbabbd8,
            accent: 0xc3acff,
            hover: 0xcebaff,
            pressed: 0xa387ef,
        }
    } else if variant == 3 {
        Theme {
            background: 0xf5f6f8,
            surface: 0xffffff,
            soft: 0xeef2f6,
            border: 0xcbd4dd,
            text: 0x262c34,
            muted: 0x505d70,
            accent: 0x415f83,
            hover: 0x475f7d,
            pressed: 0x3b536f,
        }
    } else {
        Theme {
            background: 0x131519,
            surface: 0x1e2126,
            soft: 0x292d34,
            border: 0x404752,
            text: 0xedf0f5,
            muted: 0xa9b2bf,
            accent: ACCENT,
            hover: 0xb9c9db,
            pressed: 0x8fa4be,
        }
    }
}
/// Keep the terminal palette intact while giving small log text and
/// timestamps a little more separation from the panel behind them.
pub fn log_theme(mut t: Theme) -> Theme {
    let light = t.background == 0xf5f6f8;
    t.text = mix(t.text, if light { 0x070c15 } else { 0xffffff }, 0.58);
    t.muted = mix(t.muted, t.text, 0.25);
    t.accent = mix(t.accent, t.text, 0.13);
    t
}
pub fn ink(t: Theme, c: Color) -> Color {
    if c == ACCENT || c == BLUE {
        return t.accent;
    }
    if t.background != 0x131519 && t.background != 0xf5f6f8 {
        return match c {
            RED => 0xff9195,
            GOLD => 0xf2bf79,
            0x9bb8ac => 0x62d5be,
            _ => c,
        };
    }
    if t.background == 0xf5f6f8 {
        mix(c, 0x001325, 0.44)
    } else {
        c
    }
}
pub fn fill(ui: &mut Ui, r: R, radius: f32, c: Color) {
    ui.paint.rounded(r, radius, c);
}
pub fn panel(ui: &mut Ui, r: R) {
    let t = ui.theme;
    fill(ui, r, 12., t.border);
    fill(ui, r.inset(1.), 11., t.surface);
}
pub fn text(ui: &mut Ui, r: R, s: &str, size: f32, color: Color) {
    ui.paint.text(r, s, Text::new(size, color));
}
pub fn bold(ui: &mut Ui, r: R, s: &str, size: f32, color: Color) {
    ui.paint.text(r, s, Text::new(size, color).bold());
}
pub fn sub(ui: &mut Ui, r: R, s: &str) {
    text(ui, r, s, 13., ui.theme.muted);
}
pub fn title(ui: &mut Ui, r: R, s: &str) {
    bold(ui, r, s, 24., ui.theme.text);
}
pub fn rule(ui: &mut Ui, r: R) {
    fill(ui, r, 0., ui.theme.border);
}
pub fn btn(ui: &mut Ui, r: R, s: &str) -> bool {
    button(ui, r, s, 0)
}
pub fn primary(ui: &mut Ui, r: R, s: &str) -> bool {
    button(ui, r, s, 1)
}
pub fn ghost(ui: &mut Ui, r: R, s: &str) -> bool {
    button(ui, r, s, 2)
}
pub fn danger(ui: &mut Ui, r: R, s: &str) -> bool {
    button(ui, r, s, 3)
}
pub fn button(ui: &mut Ui, r: R, s: &str, k: usize) -> bool {
    let t = ui.theme;
    let mut state = (false, false);
    let clicked = ui.clickable(r, |_, h, d| state = (h, d));
    let (hover, press) = crate::motion::control(ui, r, state);
    let p = &mut ui.paint;
    let (bg, fg) = match k {
        1 => (
            mix(mix(t.accent, t.hover, hover), t.pressed, press),
            if t.background == 0xf5f6f8 {
                0xffffff
            } else {
                0x101925
            },
        ),
        2 => (0, mix(t.muted, t.text, hover)),
        3 => (
            mix(t.background, ink(t, RED), 0.12 + 0.12 * hover),
            ink(t, RED),
        ),
        4 => (mix(t.surface, t.accent, 0.14 + 0.09 * hover), t.accent),
        _ => (mix(t.soft, t.text, 0.08 * hover), t.text),
    };
    let rect = r.inset(press * 1.2);
    if bg != 0 {
        p.rounded(rect, 7., bg);
    } else if hover > 0.01 {
        p.rounded(rect, 7., mix(t.background, t.soft, hover));
    }
    let style = Text::new(13.5, fg).center();
    p.text(rect, s, if k == 1 { style.bold() } else { style });
    clicked
}
pub fn badge(p: &mut Painter, r: R, s: &str, c: Color, bg: Color) {
    p.rounded(r, 5., mix(bg, c, 0.12));
    p.text(r, s, Text::new(11.5, c).bold().center());
}
pub fn icon(p: &mut Painter, name: &str, x: f32, y: f32, c: Color) {
    let line = |p: &mut Painter, points: &[(f32, f32)]| {
        p.line(
            &points
                .iter()
                .map(|(a, b)| (a + x, b + y))
                .collect::<Vec<_>>(),
            1.65,
            c,
        )
    };
    let frame = |p: &mut Painter, a: f32, b: f32, w: f32, h: f32, r: f32| {
        if let Some(path) = R::new(x + a, y + b, w, h).rounded_path(r) {
            p.stroke(&path, 1.55, c);
        }
    };
    match name {
        "expand" => {
            line(p, &[(-7., -1.), (-7., -7.), (-1., -7.)]);
            line(p, &[(1., -7.), (7., -7.), (7., -1.)]);
            line(p, &[(-7., 1.), (-7., 7.), (-1., 7.)]);
            line(p, &[(1., 7.), (7., 7.), (7., 1.)]);
        }
        "more" => {
            for dx in [-6., 0., 6.] {
                p.circle(x + dx, y, 1.85, c);
            }
        }
        "paste" => {
            frame(p, -7., -7., 14., 16., 2.);
            frame(p, -3.5, -9., 7., 4., 1.5);
            line(p, &[(-3., 0.), (3., 0.)]);
            line(p, &[(-3., 4.), (1., 4.)]);
        }
        "search" => {
            frame(p, -7., -7., 11., 11., 5.5);
            line(p, &[(3., 3.), (8., 8.)]);
        }
        "terminal" => {
            frame(p, -9., -7., 18., 14., 2.5);
            line(p, &[(-5., -3.), (-2., 0.), (-5., 3.)]);
            line(p, &[(1., 3.), (5., 3.)]);
        }
        "host" => {
            for dy in [-8., 2.] {
                frame(p, -9., dy, 18., 6.5, 2.);
                p.circle(x - 5., y + dy + 3.25, 1., c);
            }
        }
        "key" => {
            frame(p, -8., -2., 16., 11., 2.);
            frame(p, -5., -9., 10., 7., 3.);
            line(p, &[(0., 2.), (0., 5.)]);
        }
        "network" => {
            frame(p, -9., -9., 18., 18., 9.);
            frame(p, -4., -9., 8., 18., 5.);
            line(p, &[(-9., 0.), (9., 0.)]);
        }
        "history" => {
            frame(p, -8., -8., 16., 16., 8.);
            line(p, &[(0., -4.), (0., 0.), (4., 2.)]);
        }
        "bolt" => line(
            p,
            &[
                (2., -9.),
                (-7., 2.),
                (-1., 2.),
                (-2., 9.),
                (7., -2.),
                (1., -2.),
                (2., -9.),
            ],
        ),
        "archive" => {
            frame(p, -9., -8., 18., 5., 1.);
            frame(p, -8., -3., 16., 11., 1.5);
            line(p, &[(-3., 1.), (3., 1.)]);
        }
        "settings" => {
            for (a, b) in [(-5., -3.), (5., 3.)] {
                line(p, &[(-9., a), (b - 2., a)]);
                line(p, &[(b + 2., a), (9., a)]);
                frame(p, b - 2.5, a - 2.5, 5., 5., 2.5);
            }
        }
        "plus" => {
            line(p, &[(-6., 0.), (6., 0.)]);
            line(p, &[(0., -6.), (0., 6.)]);
        }
        "close" => {
            line(p, &[(-4., -4.), (4., 4.)]);
            line(p, &[(4., -4.), (-4., 4.)]);
        }
        "arrow" => line(p, &[(-2., -4.), (2., 0.), (-2., 4.)]),
        "folder" => line(
            p,
            &[
                (-9., 7.),
                (-9., -7.),
                (-2., -7.),
                (1., -4.),
                (9., -4.),
                (9., 7.),
                (-9., 7.),
            ],
        ),
        _ => {}
    }
}
pub fn icon_btn(ui: &mut Ui, r: R, name: &str) -> bool {
    let t = ui.theme;
    let mut state = (false, false);
    let click = ui.clickable(r, |_, h, d| state = (h, d));
    let (hover, press) = crate::motion::control(ui, r, state);
    if hover > 0.01 {
        fill(
            ui,
            r.inset(press),
            7.,
            mix(t.surface, t.accent, hover * 0.13),
        );
    }
    icon(
        &mut ui.paint,
        name,
        r.cx(),
        r.cy() + press,
        mix(t.muted, t.accent, hover),
    );
    click
}
pub fn scroll(ui: &mut Ui, rect: R, first: &mut usize, total: usize, cap: usize, mouse: [f32; 2]) {
    if rect.contains(mouse) {
        *first = first.saturating_add_signed((-ui.scroll_delta() * 3.).round() as isize);
    }
    *first = (*first).min(total.saturating_sub(cap));
    if total > cap {
        let h = (rect.h * cap as f32 / total as f32).max(18.);
        fill(
            ui,
            R::new(
                rect.right() - 3.,
                rect.y + (rect.h - h) * *first as f32 / (total - cap) as f32,
                3.,
                h,
            ),
            1.5,
            ui.theme.border,
        );
    }
}
pub fn copy(clipboard: &mut Option<arboard::Clipboard>, text: String) -> anyhow::Result<()> {
    if clipboard.is_none() {
        *clipboard = Some(arboard::Clipboard::new()?);
    }
    clipboard.as_mut().unwrap().set_text(text)?;
    Ok(())
}

#[derive(Default)]
pub struct Editor {
    pub focus: &'static str,
    pub ime: String,
    pub caret: usize,
    pub all: bool,
    pub fields: Vec<&'static str>,
    pub clipboard: Option<arboard::Clipboard>,
    pub mouse: [f32; 2],
    pub ime_pos: Rect,
}
impl Editor {
    pub fn focus(&mut self, id: &'static str) {
        self.focus = id;
        self.all = false;
        self.caret = usize::MAX;
        self.ime.clear();
    }
    pub fn cycle(&mut self, back: bool) {
        let n = self.fields.len();
        if n == 0 {
            return;
        }
        let index = self
            .fields
            .iter()
            .position(|&i| i == self.focus)
            .map_or(0, |i| if back { (i + n - 1) % n } else { (i + 1) % n });
        self.focus(self.fields[index]);
    }
    pub fn edit(&mut self, s: &mut String, key: &str) {
        let mut i = s.floor_char_boundary(self.caret.min(s.len()));
        let prev = s.floor_char_boundary(i.saturating_sub(1));
        let next = s.ceil_char_boundary((i + 1).min(s.len()));
        match key {
            "\x01" => {
                self.all = true;
                return;
            }
            "\x03" => {
                if !matches!(self.focus, "secret" | "lane_secret") {
                    let _ = copy(&mut self.clipboard, s.clone());
                }
                return;
            }
            "\x1b[D" => i = if self.all { 0 } else { prev },
            "\x1b[C" => i = if self.all { s.len() } else { next },
            "\x1b[H" => i = 0,
            "\x1b[F" => i = s.len(),
            "\x7f" | "\x1b[3~" if self.all => {
                s.clear();
                i = 0;
            }
            "\x7f" => {
                s.replace_range(prev..i, "");
                i = prev;
            }
            "\x1b[3~" => s.replace_range(i..next, ""),
            _ if !key.contains(char::is_control) => {
                if self.all {
                    s.clear();
                    i = 0;
                }
                if s.len() + key.len() <= 16384 {
                    s.insert_str(i, key);
                    i += key.len();
                }
            }
            _ => return,
        }
        self.caret = i;
        self.all = false;
        self.ime.clear();
    }
    pub fn field(&mut self, ui: &mut Ui, id: &'static str, r: R, s: &str, hint: &str) {
        self.fields.push(id);
        let t = ui.theme;
        let active = self.focus == id;
        let mask = matches!(id, "secret" | "lane_secret");
        let masked;
        let value = if mask {
            masked = "•".repeat(s.chars().count());
            &masked[..]
        } else {
            s
        };
        let area = R::new(r.x + 12., r.y, r.w - 24., r.h);
        let style = Text::new(14., t.text);
        let i = s.floor_char_boundary(self.caret.min(s.len()));
        let before = if mask {
            &value[.."•".len() * s[..i].chars().count()]
        } else {
            &s[..i]
        };
        let dx = if active {
            ui.paint.measure(before, style)
        } else {
            0.
        };
        let shift = (dx - area.w + 4.).max(0.);
        let mut skip = 0;
        let mut advance = 0.;
        if shift > 0. {
            for (i, c) in value.char_indices() {
                advance += ui.paint.measure(&c.to_string(), style);
                skip = i + c.len_utf8();
                if advance >= shift {
                    break;
                }
            }
        }
        let shown = &value[skip..];
        let clicked = ui.clickable(r, |p, hover, _| {
            p.rounded(
                r,
                8.,
                if active {
                    t.accent
                } else if hover {
                    t.muted
                } else {
                    t.border
                },
            );
            p.rounded(r.inset(1.), 7., t.background);
            if active && self.all {
                p.rounded(area.inset(1.), 3., mix(t.background, t.accent, 0.3));
            }
            if value.is_empty() && (!active || self.ime.is_empty()) {
                p.text(area, hint, Text::new(13.5, t.muted));
            } else {
                p.text(area, shown, style);
            }
            if active {
                let cx = area.x + dx - advance;
                self.ime_pos = R::new(cx, area.cy() - 9., 1.5, 18.);
                p.rounded(self.ime_pos, 0., t.accent);
                if !mask && !self.ime.is_empty() {
                    let overlay = R::new(cx + 2., area.y, area.right() - cx - 2., area.h);
                    p.rounded(overlay, 0., t.background);
                    p.text(overlay, &self.ime, Text::new(14., t.accent));
                }
            }
        });
        if clicked {
            self.focus(id);
            let mut x = area.x;
            for (index, c) in shown.char_indices() {
                let w = ui.paint.measure(&c.to_string(), style);
                if x + w * 0.5 >= self.mouse[0] {
                    self.caret = if mask {
                        s.char_indices()
                            .nth((index + skip) / "•".len())
                            .map_or(s.len(), |v| v.0)
                    } else {
                        index + skip
                    };
                    break;
                }
                x += w;
            }
        }
    }
}

/// Reveal the first hit even if it starts beyond the visible column.
pub fn matched_text(
    mono: &mut crate::mono::Mono,
    p: &mut Painter,
    area: R,
    value: &str,
    style: Text,
    pattern: Option<&regex::Regex>,
    t: Theme,
) {
    let Some(re) = pattern else {
        mono.text(p, area, value, style);
        return;
    };
    let Some(first) = re.find(value) else {
        mono.text(p, area, value, style);
        return;
    };
    let mut start = 0;
    let mut r = area;
    if p.measure(&value[..first.end()], style) > area.w {
        start = first.start();
        let mut budget = area.w * 0.20;
        for (i, ch) in value[..start].char_indices().rev() {
            budget -= p.measure(ch.encode_utf8(&mut [0; 4]), style);
            if budget < 0. {
                break;
            }
            start = i;
        }
        if start > 0 {
            p.text(R::new(r.x, r.y, 16., r.h), "…", Text::new(13., t.muted));
            r.x += 16.;
            r.w = (r.w - 16.).max(0.);
        }
    }
    let mut x = r.x;
    let mut from = start;
    for m in re
        .find_iter(value)
        .filter(|m| m.start() >= start && !m.is_empty())
        .take(80)
    {
        x += p.measure(&value[from..m.start()], style);
        if x >= r.right() {
            break;
        }
        let w = p.measure(m.as_str(), style).min(r.right() - x);
        if w > 0. {
            p.rounded(
                R::new(x, r.y + 2., w, r.h - 4.),
                2.,
                mix(t.background, ink(t, GOLD), 0.40),
            );
        }
        from = m.end();
        x += w;
    }
    mono.text(p, r, &value[start..], style);
}
