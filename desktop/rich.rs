//! Presentation hints only. Never interpret log output as instructions.
use crate::{mono::Mono, widgets::*};
use luma_ui::{Color, Painter, Text, Theme, mix};
use regex::Regex;
use std::sync::LazyLock;
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Plain,
    Code,
    Json,
    Table,
    Pair,
    Heading,
    Add,
    Remove,
    Log,
    Stack,
    Columns,
}
impl Kind {
    pub fn badge(self) -> Option<&'static str> {
        Some(match self {
            Self::Code => "CODE",
            Self::Json => "JSON",
            Self::Columns | Self::Table => "TABLE",
            Self::Pair => "FIELD",
            Self::Heading => "TITLE",
            Self::Add => "+",
            Self::Remove => "−",
            Self::Stack => "STACK",
            _ => return None,
        })
    }
    pub fn color(self, t: Theme) -> Color {
        match self {
            Self::Remove | Self::Stack => ink(t, RED),
            Self::Add | Self::Json => ink(t, 0x9bb8ac),
            Self::Pair | Self::Table | Self::Columns => ink(t, GOLD),
            _ => t.accent,
        }
    }
}
#[derive(Default)]
pub struct Context {
    file: bool,
    fenced: bool,
    diff: bool,
}
impl Context {
    pub fn command(&mut self, line: &str) {
        let mut parts = line.split_whitespace();
        let name = parts.next().unwrap_or("");
        self.file = matches!(
            name,
            "cat" | "head" | "tail" | "bat" | "type" | "Get-Content"
        ) && parts.any(|v| {
            matches!(
                v.rsplit('.').next(),
                Some(
                    "rs" | "py"
                        | "sh"
                        | "c"
                        | "cpp"
                        | "h"
                        | "java"
                        | "js"
                        | "go"
                        | "ts"
                        | "tsx"
                        | "sql"
                        | "css"
                        | "html"
                        | "rb"
                        | "php"
                        | "cs"
                )
            )
        });
        self.fenced = false;
        self.diff = line.starts_with("git diff") || name == "diff";
    }
    pub fn classify(&mut self, line: &str) -> Kind {
        let s = line.trim();
        if s.starts_with("~~~") || s.starts_with("\x60\x60\x60") {
            self.fenced = !self.fenced;
            return Kind::Code;
        }
        if self.file || self.fenced {
            return Kind::Code;
        }
        if s.starts_with("diff --git ") || s.starts_with("@@ ") {
            self.diff = true;
            return Kind::Code;
        }
        if self.diff && line.starts_with('+') {
            return Kind::Add;
        }
        if self.diff && line.starts_with('-') {
            return Kind::Remove;
        }
        detect(line)
    }
}
static LOG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:\[\d{2}[:/-]|\d{4}-\d\d-\d\d|\d\d:\d\d:\d\d|\[?(?:INFO|DEBUG|NOTICE|WARN(?:ING)?|ERR(?:OR)?|FATAL|TRACE|PANIC)\b)").unwrap()
});
static CODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:pub |fn |let |func |var |const |def |import |from \S+ import |class |struct |enum |use |return[ ;]|print\(|println!|if[ (]|match |for[ (]|while[ (]|async |function |export |package |#include|#!|//|/\*|select .+ from |insert into |update .+ set |create table |</?[a-z]+[ >])").unwrap()
});
pub fn detect(line: &str) -> Kind {
    let s = line.trim();
    if s.is_empty() || s.bytes().all(|b| b.is_ascii_digit()) {
        return Kind::Plain;
    }
    if s.starts_with('{')
        || s.starts_with("[{")
        || s.starts_with("[\"")
        || s.starts_with('"') && s.contains("\":")
        || matches!(s, "}" | "}," | "]" | "],")
        || s.starts_with('[')
            && s.ends_with(']')
            && s.len() <= 16384
            && serde_json::from_str::<serde_json::Value>(s).is_ok()
    {
        return Kind::Json;
    }
    if s.starts_with("at ")
        || s.starts_with("Traceback (")
        || s.starts_with("File \"")
        || s.starts_with("Caused by:")
    {
        return Kind::Stack;
    }
    if LOG.is_match(s) {
        return Kind::Log;
    }
    if s.starts_with("# ") || s.starts_with("##") {
        return Kind::Heading;
    }
    if line.starts_with("+ ") || line.starts_with("+++") {
        return Kind::Add;
    }
    if line.starts_with("--- ") || line.starts_with("- ") {
        return Kind::Remove;
    }
    if CODE.is_match(s)
        || s.ends_with(';')
        || s.ends_with(" {")
        || s.contains("=>")
        || s.contains("::")
    {
        return Kind::Code;
    }
    if s.matches('|').count() >= 2 && !s.contains("||") {
        return Kind::Table;
    }
    if let Some((k, v)) = s.split_once(['=', ':', '：'])
        && !v.trim().is_empty()
        && !v.starts_with("//")
        && !k.is_empty()
        && k.len() <= 48
        && k.chars().all(|c| c.is_alphanumeric() || " .-_".contains(c))
    {
        return Kind::Pair;
    }
    if s.contains('\t') || s.match_indices("  ").nth(1).is_some() {
        return Kind::Columns;
    }
    Kind::Plain
}
static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?x)
    //[^\n]* | \#[^\n]* | "(?:\\.|[^"\\])*" | '(?:\\.|[^'\\])*' |
    [a-zA-Z_][a-zA-Z0-9_]* | -?\d+(?:\.\d+)? | \s+ | .
"#,
    )
    .unwrap()
});
fn keyword(word: &str) -> bool {
    matches!(
        word,
        "as" | "async"
            | "await"
            | "break"
            | "catch"
            | "class"
            | "const"
            | "def"
            | "else"
            | "enum"
            | "except"
            | "export"
            | "fn"
            | "for"
            | "from"
            | "func"
            | "function"
            | "if"
            | "impl"
            | "import"
            | "in"
            | "let"
            | "match"
            | "mod"
            | "mut"
            | "new"
            | "pub"
            | "return"
            | "self"
            | "static"
            | "struct"
            | "try"
            | "type"
            | "use"
            | "var"
            | "while"
            | "SELECT"
            | "FROM"
            | "WHERE"
            | "JOIN"
            | "ORDER"
            | "BY"
            | "INSERT"
            | "INTO"
            | "AS"
            | "LIMIT"
            | "UPDATE"
            | "SET"
    )
}
pub struct Render<'a> {
    pub mono: &'a mut Mono,
    pub theme: Theme,
    pub size: f32,
    pub search: Option<&'a Regex>,
}
impl Render<'_> {
    pub fn draw(&mut self, p: &mut Painter, area: R, value: &str, kind: Kind) {
        if area.w < 1. {
            return;
        }
        let t = self.theme;
        let size = self.size;
        let style = Text::new(size, t.text);
        if let Some(re) = self.search
            && re.is_match(value)
        {
            matched_text(p, area, value, style, Some(re), t);
            return;
        }
        match kind {
            Kind::Plain => p.text(area, value, style),
            Kind::Heading => p.text(
                area,
                value.trim_start_matches('#').trim_start(),
                Text::new(size, t.accent).bold(),
            ),
            Kind::Table => {
                let row = value.trim().trim_matches('|');
                if row.chars().all(|v| " |:-+".contains(v)) {
                    p.rounded(R::new(area.x, area.cy(), area.w, 1.), 0., t.border);
                    return;
                }
                let cols = row.split('|').count();
                if cols > 10 || area.w < cols as f32 * 50. {
                    self.syntax(p, area, value, Kind::Columns);
                    return;
                }
                let step = area.w / cols as f32;
                for (i, col) in row.split('|').enumerate() {
                    let x = area.x + step * i as f32;
                    if i > 0 {
                        p.rounded(R::new(x - 7., area.y + 2., 1., area.h - 4.), 0., t.border);
                    }
                    let col = col.trim();
                    let style = if i == 0 {
                        Text::new(size, t.accent).bold()
                    } else if col.parse::<f64>().is_ok() {
                        Text::new(size, ink(t, GOLD)).right()
                    } else {
                        style
                    };
                    p.text(R::new(x, area.y, step - 16., area.h), col, style);
                }
            }
            Kind::Pair => {
                if let Some((key, val)) = value.split_once([':', '：', '=']) {
                    let offset = (area.w * 0.36).min(200.);
                    if p.measure(key, style) + 10. < offset {
                        p.text(
                            R::new(area.x, area.y, offset - 6., area.h),
                            key.trim(),
                            Text::new(size, t.accent),
                        );
                        p.text(
                            R::new(area.x + offset, area.y, area.w - offset, area.h),
                            val.trim_start(),
                            style,
                        );
                        return;
                    }
                }
                p.text(area, value, style);
            }
            _ => self.syntax(p, area, value, kind),
        }
    }
    fn syntax(&mut self, p: &mut Painter, area: R, line: &str, kind: Kind) {
        let t = self.theme;
        let fs = (self.size - 0.5).max(11.);
        let cw = (fs * 0.605).round();
        let mut x = area.x;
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
        let line = &line[..line.floor_char_boundary(8192)];
        let ellipsis = unicode_width::UnicodeWidthStr::width(line) as f32 * cw > area.w;
        let edge = if ellipsis {
            area.right() - 16.
        } else {
            area.right()
        };
        if ellipsis {
            p.text(
                R::new(edge, area.y, 16., area.h),
                "…",
                Text::new(13., t.muted),
            );
        }
        for token in TOKENS.find_iter(line) {
            let v = token.as_str();
            let after = line[token.end()..].trim_start();
            let mut bold = false;
            let color = if matches!(kind, Kind::Add | Kind::Remove) {
                kind.color(t)
            } else if kind == Kind::Columns {
                t.text
            } else if v.starts_with("//") || v.starts_with('#') {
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
                    ink(t, GOLD)
                }
            } else if kind == Kind::Log
                && matches!(
                    v,
                    "ERROR" | "WARN" | "INFO" | "DEBUG" | "TRACE" | "FATAL" | "WARNING"
                )
            {
                bold = true;
                match v {
                    "ERROR" | "FATAL" => ink(t, RED),
                    "WARN" | "WARNING" => ink(t, GOLD),
                    _ => t.accent,
                }
            } else if keyword(v) || after.starts_with(['(', '=', '!']) {
                bold = keyword(v);
                t.accent
            } else if v.len() == 1 && "{}():,;[].<>".contains(v) {
                t.muted
            } else {
                t.text
            };
            for ch in v.chars() {
                let w = if ch == '\t' {
                    4
                } else {
                    ch.width().unwrap_or(1)
                };
                let width = w as f32 * cw;
                if x + width > edge {
                    return;
                }
                if !ch.is_whitespace() && w > 0 {
                    self.mono.draw(
                        p,
                        R::new(x, area.y, width, area.h),
                        ch.encode_utf8(&mut [0; 4]),
                        fs,
                        color,
                        bold,
                    );
                }
                x += width;
            }
        }
    }
}
pub fn format_detail(raw: &str, kind: Kind) -> String {
    if kind != Kind::Json
        || raw.len() > 65536
        || serde_json::from_str::<serde_json::Value>(raw).is_err()
    {
        return raw.into();
    }
    // Keep the input order, duplicate fields and number spelling. Re-serializing
    // a JSON map would be lossy for diagnostic output.
    let mut out = String::new();
    let (mut quoted, mut escaped, mut depth) = (false, false, 0usize);
    let newline = |out: &mut String, n: usize| {
        out.push('\n');
        out.push_str(&"  ".repeat(n));
    };
    for ch in raw.chars() {
        if quoted {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
        } else {
            match ch {
                '"' => {
                    quoted = true;
                    out.push(ch);
                }
                '[' | '{' => {
                    depth += 1;
                    out.push(ch);
                    newline(&mut out, depth);
                }
                ']' | '}' => {
                    depth = depth.saturating_sub(1);
                    newline(&mut out, depth);
                    out.push(ch);
                }
                ',' => {
                    out.push(',');
                    newline(&mut out, depth);
                }
                ':' => out.push_str(": "),
                ch if ch.is_whitespace() => (),
                _ => out.push(ch),
            }
        }
        if out.len() > 512 * 1024 {
            return raw.into();
        }
    }
    out
}

impl crate::app::App {
    pub fn inspect_line(&mut self, ui: &mut luma_ui::Ui, b: R) {
        let t = ui.theme;
        let (value, kind, first) = self.chrome.inspect.as_mut().unwrap();
        let width = (b.w - 140.).min(800.);
        let formatted = format_detail(value, *kind);
        let lines = crate::library::wrap(&formatted, ((width - 54.) / 9.) as usize);
        let height = (lines.len() as f32 * 26. + 93.).clamp(151., b.h - 118.);
        let r = R::new(b.cx() - width / 2., b.cy() - height / 2., width, height);
        panel(ui, r);
        bold(
            ui,
            R::new(r.x + 24., r.y + 16., 180., 34.),
            kind.badge().unwrap_or("输出详情"),
            17.,
            t.accent,
        );
        if btn(
            ui,
            R::new(r.right() - 165., r.y + 14., 100., 34.),
            "复制原文",
        ) {
            let raw = value.clone();
            self.copy(raw);
            return;
        }
        if icon_btn(ui, R::new(r.right() - 54., r.y + 14., 34., 34.), "close") {
            self.chrome.inspect = None;
            return;
        }
        let body = R::new(r.x + 23., r.y + 65., r.w - 46., r.h - 86.);
        let count = (body.h / 26.) as usize;
        scroll(ui, body, first, lines.len(), count, self.editor.mouse);
        for (i, v) in lines.iter().skip(*first).take(count).enumerate() {
            Render {
                mono: &mut self.mono,
                theme: t,
                size: 15.,
                search: None,
            }
            .draw(
                &mut ui.paint,
                R::new(body.x, body.y + i as f32 * 26., body.w - 6., 26.),
                v,
                *kind,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diverse_outputs() {
        for (s, k) in [
            (r#"{"value":42}"#, Kind::Json),
            ("let x = 3;", Kind::Code),
            ("INFO: received", Kind::Log),
            ("2026-12-16 14:31:15 WARN x", Kind::Log),
            ("Host: localhost", Kind::Pair),
            ("| 主机 | 状态 |", Kind::Table),
            ("  at main.rs:1", Kind::Stack),
            ("通常的输出", Kind::Plain),
            ("https://localhost/", Kind::Plain),
        ] {
            assert_eq!(detect(s), k, "{s}");
        }
        let mut ctx = Context::default();
        ctx.command("cat main.rs");
        assert_eq!(ctx.classify("    }"), Kind::Code);
        ctx.command("git diff");
        assert_eq!(ctx.classify("+added"), Kind::Add);
        let s = r#"{"中文":[true,2]}"#;
        assert!(format_detail(s, Kind::Json).contains('\n'));
        assert_eq!(format_detail("{malformed", Kind::Json), "{malformed");
        assert!(TOKENS.is_match("let x"));
        let pretty = format_detail(r#"{"z":1.20,"a":"{ x, y }","z":1e3}"#, Kind::Json);
        assert!(
            pretty.contains(r#""z": 1.20"#)
                && pretty.contains(r#""z": 1e3"#)
                && pretty.contains("{ x, y }")
        );
    }
}
