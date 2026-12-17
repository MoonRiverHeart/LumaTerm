use super::{
    Keywords, Kind, TOKENS,
    contrast::readable,
    keyword,
    keywords::{Hint, hints},
};
use crate::colors::{Colors, Role};
use crate::{
    mono::{Face, Mono},
    terminal::Span,
    widgets::*,
    workspace::ansi,
};
use luma_ui::{Color, Painter, Text, Theme, mix};
use regex::Regex;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub fn cell_width(size: f32) -> f32 {
    ((size - 0.5).max(11.) * 0.605).round()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Style {
    fg: Color,
    bg: Option<Color>,
    face: Face,
    underline: bool,
}

impl Style {
    fn normal(fg: Color) -> Self {
        Self {
            fg,
            bg: None,
            face: Face::default(),
            underline: false,
        }
    }
    fn bold(fg: Color) -> Self {
        let mut style = Self::normal(fg);
        style.face.bold = true;
        style
    }
    fn italic(fg: Color) -> Self {
        let mut style = Self::normal(fg);
        style.face.italic = true;
        style
    }
    fn underlined(fg: Color) -> Self {
        Self {
            underline: true,
            ..Self::normal(fg)
        }
    }
    fn custom(group: usize, t: Theme, colors: &Colors) -> Self {
        let color = colors.keyword(group, t);
        match group {
            1 => Self::italic(color),
            3 => Self::underlined(color),
            _ => Self::bold(color),
        }
    }
    fn hint(hint: Hint, t: Theme, colors: &Colors) -> Self {
        match hint {
            Hint::Failure => Self::bold(colors.level(2, t)),
            Hint::Success => Self::bold(colors.get(Role::Success, ink(t, 0x9bb8ac))),
            Hint::Warning => Self::bold(colors.level(1, t)),
            Hint::Tip => Self::italic(t.accent),
            Hint::Link => Self::underlined(colors.get(Role::Link, t.accent)),
            Hint::Location => Self::normal(mix(t.accent, t.text, 0.22)),
            Hint::Measure => Self::normal(colors.get(Role::Number, ink(t, GOLD))),
        }
    }
    fn terminal(span: &Span, t: Theme) -> Self {
        let mut fg = ansi(span.fg, t.text);
        let mut bg = ansi(span.bg, t.background);
        if span.inverse {
            std::mem::swap(&mut fg, &mut bg);
        }
        if span.dim {
            fg = mix(fg, bg, 0.38);
        }
        Self {
            fg: readable(fg, bg, span.dim),
            bg: (span.inverse || span.bg != vt100::Color::Default).then_some(bg),
            face: Face {
                bold: span.bold,
                italic: span.italic,
            },
            underline: span.underline,
        }
    }
}

struct Run {
    range: Range<usize>,
    style: Style,
}

/// Frame-local scratch space. Use one per visible list. The source rows,
/// theme and search expression remain fixed during that list's paint pass.
/// Keep only the most recent row so consecutive wraps reuse its tokenization.
#[derive(Default)]
pub struct Highlights<'k> {
    colors: Colors,
    keywords: Option<&'k Keywords>,
    custom: Vec<Run>,
    key: Option<(usize, usize, Kind)>,
    syntax: Vec<Run>,
    matches: Vec<Range<usize>>,
}

impl<'k> Highlights<'k> {
    pub fn new(keywords: &'k Keywords) -> Self {
        Self {
            keywords: Some(keywords),
            ..Self::default()
        }
    }

    pub fn colors(mut self, colors: Colors) -> Self {
        self.colors = colors;
        self
    }
    fn prepare(&mut self, line: &str, kind: Kind, theme: Theme, search: Option<&Regex>) {
        let key = (line.as_ptr().addr(), line.len(), kind);
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        self.matches.clear();
        if let Some(re) = search {
            for m in re.find_iter(line).filter(|m| !m.is_empty()) {
                if let Some(last) = self.matches.last_mut()
                    && last.end == m.start()
                {
                    last.end = m.end();
                } else {
                    self.matches.push(m.range());
                }
            }
        }
        self.syntax.clear();
        self.custom.clear();
        if kind == Kind::Raw {
            return;
        }
        if let Some(keywords) = self.keywords {
            for (range, group) in keywords.find(line) {
                let style = Style::custom(group, theme, &self.colors);
                if let Some(last) = self.custom.last_mut()
                    && last.range.end == range.start
                    && last.style == style
                {
                    last.range.end = range.end;
                } else {
                    self.custom.push(Run { range, style });
                }
            }
        }
        match kind {
            Kind::Plain => {
                for (range, hint) in hints(line) {
                    self.syntax.push(Run {
                        range,
                        style: Style::hint(hint, theme, &self.colors),
                    });
                }
            }
            Kind::Pair => {
                if let Some(i) = line.find([':', '：', '=']) {
                    self.syntax.push(Run {
                        range: 0..i,
                        style: Style::normal(theme.accent),
                    });
                }
            }
            Kind::Code | Kind::Log | Kind::Json | Kind::Stack => {
                for token in TOKENS.find_iter(line) {
                    let style = syntax(line, token, kind, theme, &self.colors);
                    if style != Style::normal(theme.text) {
                        self.syntax.push(Run {
                            range: token.range(),
                            style,
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

fn syntax(line: &str, token: regex::Match<'_>, kind: Kind, t: Theme, colors: &Colors) -> Style {
    let v = token.as_str();
    let after = line[token.end()..].trim_start();
    let mut bold = false;
    let color = if v.starts_with("//") || v.starts_with('#') {
        t.muted
    } else if v.starts_with(['"', '\'']) {
        if after.starts_with(':') {
            t.accent
        } else {
            ink(t, 0x9bb8ac)
        }
    } else if v.starts_with(|c: char| c.is_ascii_digit())
        || matches!(v, "true" | "false" | "null" | "None" | "True" | "False")
    {
        if kind == Kind::Log && token.start() < 23 && line.contains(':') {
            t.muted
        } else {
            colors.get(Role::Number, ink(t, GOLD))
        }
    } else if kind == Kind::Log
        && matches!(
            v,
            "ERROR" | "WARN" | "INFO" | "DEBUG" | "TRACE" | "FATAL" | "WARNING"
        )
    {
        bold = true;
        match v {
            "ERROR" | "FATAL" => colors.level(2, t),
            "WARN" | "WARNING" => colors.level(1, t),
            "DEBUG" => colors.get(Role::Debug, t.accent),
            "TRACE" => colors.get(Role::Trace, t.accent),
            _ => colors.get(Role::Info, t.accent),
        }
    } else if keyword(v) || after.starts_with(['(', '=', '!']) {
        bold = keyword(v);
        colors.get(Role::Code, t.accent)
    } else if v.len() == 1 && "{}():,;[].<>".contains(v) {
        t.muted
    } else {
        t.text
    };
    Style {
        face: Face {
            bold,
            italic: false,
        },
        ..Style::normal(color)
    }
}

pub struct Render<'a, 'k> {
    pub mono: &'a mut Mono,
    pub theme: Theme,
    pub size: f32,
    pub search: Option<&'a Regex>,
    pub highlights: &'a mut Highlights<'k>,
}

impl Render<'_, '_> {
    pub fn draw_command(&mut self, p: &mut Painter, area: R, value: &str, range: Range<usize>) {
        self.draw_range(p, area, value, Kind::Heading, range, &[]);
    }

    /// The slice is a visual line, but all offsets (including search matches
    /// and ANSI runs) stay relative to the original logical row.
    pub fn draw_range(
        &mut self,
        p: &mut Painter,
        area: R,
        value: &str,
        kind: Kind,
        range: Range<usize>,
        spans: &[Span],
    ) {
        let Some(part) = value.get(range.clone()) else {
            return;
        };
        if area.w < 1. || part.is_empty() {
            return;
        }
        let t = self.theme;
        // A styled row already has an intentional palette. Leave unstyled
        // gaps in that row in the terminal default colour too.
        let kind = if spans.is_empty() { kind } else { Kind::Raw };
        self.highlights.prepare(value, kind, t, self.search);
        if part.len() == value.len()
            && self.highlights.matches.is_empty()
            && self.highlights.custom.is_empty()
            && self.aligned(p, area, value, kind)
        {
            return;
        }
        if matches!(kind, Kind::Add | Kind::Remove | Kind::Code | Kind::Json) {
            p.rounded(
                area,
                2.,
                mix(
                    t.background,
                    kind.color(t),
                    if matches!(kind, Kind::Add | Kind::Remove) {
                        0.095
                    } else {
                        0.033
                    },
                ),
            );
        }
        let base = match kind {
            Kind::Heading => Style::bold(self.highlights.colors.get(Role::Command, t.accent)),
            Kind::Add | Kind::Remove => Style::normal(kind.color(t)),
            _ => Style::normal(t.text),
        };
        let cw = cell_width(self.size);
        let fs = (self.size - 0.5).max(11.);
        let mut x = area.x;
        let runs = &self.highlights.syntax;
        let custom = &self.highlights.custom;
        let hits = &self.highlights.matches;
        let mut mark = custom.partition_point(|s| s.range.end <= range.start);
        let mut active_style = None;
        let mut run = runs.partition_point(|s| s.range.end <= range.start);
        let mut native = spans.partition_point(|s| s.end <= range.start);
        let mut hit = hits.partition_point(|s| s.end <= range.start);
        let mut draw = |i: usize, glyph: &str, columns: usize| {
            if columns == 0 || x >= area.right() {
                return;
            }
            let start = i + range.start;
            while runs.get(run).is_some_and(|s| s.range.end <= start) {
                run += 1;
            }
            while custom.get(mark).is_some_and(|s| s.range.end <= start) {
                mark += 1;
            }
            while spans.get(native).is_some_and(|s| s.end <= start) {
                native += 1;
                active_style = None;
            }
            while hits.get(hit).is_some_and(|s| s.end <= start) {
                hit += 1;
            }
            let style = if let Some(s) = spans.get(native).filter(|s| s.start <= start) {
                *active_style.get_or_insert_with(|| Style::terminal(s, t))
            } else if let Some(s) = custom
                .get(mark)
                .filter(|s| s.range.start < start + glyph.len())
            {
                s.style
            } else if let Some(s) = runs.get(run).filter(|s| s.range.start <= start) {
                s.style
            } else {
                base
            };
            let w = (columns as f32 * cw).min(area.right() - x);
            let r = R::new(x, area.y, w, area.h);
            if let Some(bg) = style.bg {
                p.rounded(r, 0., bg);
            }
            let mut fg = style.fg;
            if hits.get(hit).is_some_and(|s| s.start < start + glyph.len()) {
                let bg = mix(style.bg.unwrap_or(t.background), ink(t, GOLD), 0.40);
                p.rounded(R::new(x, r.y + 2., w, r.h - 4.), 0., bg);
                fg = readable(fg, bg, false);
            }
            if glyph != " " && glyph != "\t" {
                self.mono.draw_styled(p, r, glyph, fs, fg, style.face);
            }
            if style.underline {
                p.rounded(R::new(x, r.bottom() - 2., w, 1.), 0., style.fg);
            }
            x += w;
        };
        if part.is_ascii() {
            for (i, byte) in part.bytes().enumerate() {
                draw(i, &part[i..i + 1], if byte == b'\t' { 4 } else { 1 });
            }
        } else {
            for (i, glyph) in part.grapheme_indices(true) {
                draw(i, glyph, if glyph == "\t" { 4 } else { glyph.width() });
            }
        }
    }

    // Keep the compact aligned table/key-value layout only when all columns
    // fit. Wider rows use the same cell grid as their continuations.
    fn aligned(&mut self, p: &mut Painter, area: R, value: &str, kind: Kind) -> bool {
        let t = self.theme;
        let size = self.size;
        let style = Text::new(size, t.text);
        match kind {
            Kind::Table => {
                let row = value.trim().trim_matches('|');
                if row.chars().all(|v| " |:-+".contains(v)) {
                    p.rounded(R::new(area.x, area.cy(), area.w, 1.), 0., t.border);
                    return true;
                }
                let cols = row.split('|').count();
                if cols > 10 || area.w < cols as f32 * 50. {
                    return false;
                }
                let step = area.w / cols as f32;
                let cells = row.split('|').enumerate().map(|(i, col)| {
                    let col = col.trim();
                    let style = if i == 0 {
                        Text::new(size, t.accent).bold()
                    } else if col.parse::<f64>().is_ok() {
                        Text::new(size, ink(t, GOLD)).right()
                    } else {
                        style
                    };
                    (i, col, style)
                });
                if cells
                    .clone()
                    .any(|(_, col, style)| p.measure(col, style) + 16. > step)
                {
                    return false;
                }
                for (i, col, style) in cells {
                    let x = area.x + step * i as f32;
                    if i > 0 {
                        p.rounded(R::new(x - 7., area.y + 2., 1., area.h - 4.), 0., t.border);
                    }
                    self.mono
                        .text(p, R::new(x, area.y, step - 16., area.h), col, style);
                }
                true
            }
            Kind::Pair => {
                let Some((key, val)) = value.split_once([':', '：', '=']) else {
                    return false;
                };
                let offset = (area.w * 0.36).min(200.);
                if p.measure(key, style) + 10. >= offset || p.measure(val, style) > area.w - offset
                {
                    return false;
                }
                self.mono.text(
                    p,
                    R::new(area.x, area.y, offset - 6., area.h),
                    key.trim(),
                    Text::new(size, t.accent),
                );
                self.mono.text(
                    p,
                    R::new(area.x + offset, area.y, area.w - offset, area.h),
                    val.trim_start(),
                    style,
                );
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luma_ui::{Context, Pixmap};

    #[test]
    fn terminal_palette_and_flags_match_the_grid() {
        let t = palette(0);
        let span = Span {
            fg: vt100::Color::Idx(1),
            bg: vt100::Color::Rgb(10, 20, 30),
            bold: true,
            italic: true,
            underline: true,
            inverse: true,
            dim: true,
            ..Span::default()
        };
        let style = Style::terminal(&span, t);
        let red = ansi(span.fg, t.text);
        assert_eq!(style.fg, readable(mix(0x0a141e, red, 0.38), red, true));
        assert_eq!(style.bg, Some(red));
        assert!(style.face.bold && style.face.italic && style.underline);
    }

    #[test]
    fn user_marks_do_not_change_raw_text_or_disable_search() {
        let keywords = Keywords::new(&[
            "设备".into(),
            "connection reset".into(),
            "延迟".into(),
            "HTTP 503".into(),
        ]);
        let mut h = Highlights::new(&keywords);
        let t = log_theme(palette(0));
        let line = "设备 失败 Connection reset 延迟 HTTP 503";
        let re = Regex::new("503").unwrap();
        h.prepare(line, Kind::Plain, t, Some(&re));
        assert_eq!(h.syntax.len(), 1);
        assert_eq!(&line[h.syntax[0].range.clone()], "失败");
        assert_eq!(h.custom.len(), 4);
        assert!(h.custom[0].style.face.bold);
        assert!(h.custom[1].style.face.italic);
        assert_eq!(h.custom[2].style.fg, ink(t, GOLD));
        assert!(h.custom[3].style.underline);
        h.prepare(line, Kind::Log, t, Some(&re));
        assert_eq!(h.custom.len(), 4);
        h.prepare(line, Kind::Raw, t, Some(&re));
        assert!(h.syntax.is_empty() && h.custom.is_empty());
        assert_eq!(&line[h.matches[0].clone()], "503");
    }

    #[test]
    fn personal_phrase_styles_continue_across_visual_lines() {
        let keywords = Keywords::new(&[
            String::new(),
            String::new(),
            String::new(),
            "connection reset".into(),
        ]);
        let mut h = Highlights::new(&keywords);
        let t = log_theme(palette(0));
        let line = "  connection reset  ";
        let mut mono = Mono::default();
        let mut ctx = Context::default();
        let mut pixels = Pixmap::new(90, 48).unwrap();
        ctx.render(&mut pixels, 1., |ui| {
            ui.clear(t.background);
            let mut renderer = Render {
                mono: &mut mono,
                theme: t,
                size: 15.,
                search: None,
                highlights: &mut h,
            };
            for (i, range) in crate::wrapping::ranges(line, 10).into_iter().enumerate() {
                renderer.draw_range(
                    &mut ui.paint,
                    R::new(0., i as f32 * 24., 90., 24.),
                    line,
                    Kind::Plain,
                    range,
                    &[],
                );
            }
        });
        // The underline begins and ends exactly where the phrase does.
        let expected = ink(t, RED).to_be_bytes();
        for (x, y) in [(18, 22), (89, 22), (0, 46), (71, 46)] {
            let i = (y * 90 + x) * 4;
            assert_eq!(&pixels.data()[i..i + 3], &expected[1..]);
        }
    }

    #[test]
    fn native_style_and_search_extend_across_wraps() {
        let line = "  考试  ";
        let t = palette(0);
        let search = Regex::new(" 考试 ").unwrap();
        let spans = [Span {
            start: 1,
            end: line.len() - 1,
            fg: vt100::Color::Rgb(255, 0, 0),
            bg: vt100::Color::Rgb(0, 10, 50),
            bold: true,
            underline: true,
            ..Span::default()
        }];
        let keywords = Keywords::new(&[String::new(), String::new(), String::new(), "考试".into()]);
        let mut highlights = Highlights::new(&keywords);
        let mut mono = Mono::default();
        let mut ctx = Context::default();
        let mut pixels = Pixmap::new(36, 48).unwrap();
        ctx.render(&mut pixels, 1., |ui| {
            ui.clear(t.background);
            let mut render = Render {
                mono: &mut mono,
                theme: t,
                size: 15.,
                search: Some(&search),
                highlights: &mut highlights,
            };
            for (i, range) in crate::wrapping::ranges(line, 4).into_iter().enumerate() {
                render.draw_range(
                    &mut ui.paint,
                    R::new(0., i as f32 * 24., 36., 24.),
                    line,
                    Kind::Add,
                    range,
                    &spans,
                );
            }
        });
        let color = |x, y| {
            let i: usize = (y * 36usize + x) * 4;
            u32::from_be_bytes([
                0,
                pixels.data()[i],
                pixels.data()[i + 1],
                pixels.data()[i + 2],
            ])
        };
        assert!(highlights.custom.is_empty());
        // Default cells keep the terminal palette even in a detected diff.
        assert_eq!(color(2, 0), t.background);
        assert_eq!(color(33, 24), t.background);
        // Sample spaces so glyph metrics of the host font cannot affect this check.
        for (x, y) in [(13, 0), (22, 24)] {
            assert_eq!(color(x, y), 0x000a32);
            assert_eq!(color(x, y + 2), mix(0x000a32, ink(t, GOLD), 0.40));
            assert_eq!(color(x, y + 22), 0xff0000);
        }
    }

    #[test]
    fn long_json_token_preserves_color_and_late_match() {
        let t = palette(0);
        let line = format!("{{\"key\":\"{}尾声\"}}", "a".repeat(10000));
        let search = Regex::new("a尾声").unwrap();
        let mut highlights = Highlights::default();
        highlights.prepare(&line, Kind::Json, t, Some(&search));
        let tail = line.find('尾').unwrap();
        let token = highlights
            .syntax
            .iter()
            .find(|s| s.range.contains(&tail))
            .unwrap();
        assert_eq!(token.style.fg, ink(t, 0x9bb8ac));
        assert_eq!(highlights.matches.len(), 1);
        assert_eq!(&line[highlights.matches[0].clone()], "a尾声");
    }
}
