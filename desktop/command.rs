//! Command drafts are edited locally. Only explicit submission writes to the PTY.
use crate::{
    app::{App, Page},
    symbols::Mono,
    widgets::{Editor, R},
};
use anyhow::{Result, ensure};
use luma_ui::{
    Scrollbars, Text, Ui, mix,
    rich::{Grid, RichText, Style, cell_width, ranges},
};
use std::{borrow::Cow, ops::Range};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

const SIZE: f32 = 14.;
const HEIGHT: f32 = 22.;
const VISIBLE: usize = 6;

pub fn normalize(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        text.into()
    }
}

pub fn validate(text: &str) -> Result<()> {
    ensure!(
        !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t')),
        "命令包含不支持的控制字符"
    );
    Ok(())
}

/// The final newline acts as Submit. Keep it in history and exports, but
/// avoid adding an empty heading row below the last command.
pub fn display(text: &str, heading: bool) -> &str {
    if heading {
        text.strip_suffix('\n').unwrap_or(text)
    } else {
        text
    }
}

/// Make hidden lines explicit in one-line suggestions and timeline entries.
pub fn preview(text: &str) -> Cow<'_, str> {
    if !text.contains(['\r', '\n', '\t']) {
        return text.into();
    }
    let text = normalize(text);
    let n = text.lines().count();
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .replace('\t', "    ");
    if n > 1 {
        format!("{n} 行 · {line}").into()
    } else {
        line.into()
    }
}

#[derive(Default)]
pub struct Cursor {
    columns: usize,
    first: usize,
    preferred: Option<usize>,
    reveal: bool,
}

impl Cursor {
    pub fn multiline(&self, text: &str) -> bool {
        text.contains('\n') || (self.columns != 0 && column(text) > self.columns)
    }

    pub fn reset(&mut self) {
        self.preferred = None;
        self.reveal = true;
    }
}

fn width(glyph: &str) -> usize {
    if glyph == "\t" { 4 } else { glyph.width() }
}

fn column(text: &str) -> usize {
    text.graphemes(true).map(width).sum()
}

fn byte_at(text: &str, x: f32) -> usize {
    let mut at = 0.;
    for (i, glyph) in text.grapheme_indices(true) {
        let size = width(glyph) as f32;
        if x < at + size * 0.5 {
            return i;
        }
        at += size;
    }
    text.len()
}

impl App {
    pub fn editing_command(&self) -> bool {
        !self.overlay()
            && match (self.page, self.editor.focus) {
                (Page::Session, "draft") => self.tabs.get(self.active).is_some_and(|tab| {
                    !tab.log.expanded && tab.mode != crate::terminal::Mode::Files
                }),
                (Page::Commands, "cmd") => self.show_template,
                _ => false,
            }
    }

    pub fn edit_command(&mut self, key: &str, paste: bool) -> Result<()> {
        let (text, editor) = if self.editor.focus == "draft" {
            let lane = &mut self.tabs[self.active].current;
            lane.suggest = None;
            lane.draft_backup = None;
            (&mut lane.draft, &mut self.editor)
        } else {
            (&mut self.template.command, &mut self.editor)
        };
        let caret = text.floor_char_boundary(editor.caret.min(text.len()));
        let view = &mut editor.command;
        if paste || key.contains(['\n', '\t']) || !key.contains(char::is_control) {
            let value = normalize(key);
            validate(&value)?;
            let old = if editor.all { 0 } else { text.len() };
            ensure!(
                value.len() <= 16384usize.saturating_sub(old),
                "命令不能超过 16 KiB"
            );
            if value.is_empty() {
                return Ok(());
            }
            let to = if editor.all {
                0..text.len()
            } else {
                caret..caret
            };
            editor.caret = to.start + value.len();
            text.replace_range(to, &value);
            view.reset();
        } else if matches!(key, "\x1b[A" | "\x1b[B" | "\x1b[5~" | "\x1b[6~") {
            let rows = ranges(
                text,
                if view.columns == 0 {
                    usize::MAX
                } else {
                    view.columns
                },
            );
            let row = row_at(&rows, caret);
            let x = *view
                .preferred
                .get_or_insert_with(|| column(&text[rows[row].start..caret]));
            let delta = match key {
                "\x1b[A" => -1,
                "\x1b[B" => 1,
                "\x1b[5~" => -(VISIBLE as isize),
                _ => VISIBLE as isize,
            };
            let dest = row.saturating_add_signed(delta).min(rows.len() - 1);
            editor.caret = position(text, &rows, dest, x as f32);
            view.reveal = true;
        } else if matches!(key, "\x1b[H" | "\x1b[F") {
            editor.caret = if key == "\x1b[H" {
                text[..caret].rfind('\n').map_or(0, |i| i + 1)
            } else {
                text[caret..].find('\n').map_or(text.len(), |i| caret + i)
            };
            view.reset();
        } else {
            view.reset();
            editor.edit(text, key);
            return Ok(());
        }
        editor.all = false;
        editor.ime.clear();
        Ok(())
    }
}

fn row_at(rows: &[Range<usize>], caret: usize) -> usize {
    rows.partition_point(|r| r.start <= caret).saturating_sub(1)
}

fn position(text: &str, rows: &[Range<usize>], row: usize, x: f32) -> usize {
    let range = &rows[row];
    let line = &text[range.clone()];
    let i = byte_at(line, x);
    // At a soft break the end offset belongs to the following visual row.
    if i == line.len() && rows.get(row + 1).is_some_and(|r| r.start == range.end) {
        range.start
            + line
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
    } else {
        range.start + i
    }
}

/// Byte ranges are shared by drawing, hit testing, and cursor navigation.
pub struct Layout {
    rows: Vec<Range<usize>>,
    columns: usize,
}

impl Layout {
    pub fn new(text: &str, width: f32) -> Self {
        let columns = (((width - 30.) / cell_width(SIZE)) as usize).max(1);
        Self {
            rows: ranges(text, columns),
            columns,
        }
    }

    pub fn height(&self) -> f32 {
        18. + self.rows.len().min(VISIBLE) as f32 * HEIGHT
    }

    pub fn draw(
        &self,
        ui: &mut Ui,
        rect: R,
        (id, text): (&'static str, &str),
        editor: &mut Editor,
        bars: &mut Scrollbars,
        mono: &mut Mono,
    ) {
        editor.fields.push(id);
        let active = editor.focus == id;
        let t = ui.theme;
        let view = &mut editor.command;
        let cap = self.rows.len().min(VISIBLE);
        let caret = text.floor_char_boundary(editor.caret.min(text.len()));
        let row = row_at(&self.rows, caret);
        if active && (view.reveal || view.columns != self.columns) {
            view.first = view.first.clamp((row + 1).saturating_sub(cap), row);
            view.reveal = false;
        }
        view.columns = self.columns;
        let area = rect.inset(5.);
        bars.list(ui, area, &mut view.first, self.rows.len(), cap);
        let inner = rect.inset(12.);
        let cw = cell_width(SIZE);
        let grid = Grid {
            size: SIZE,
            base: Style::normal(t.text),
            background: t.background,
            highlight: t.accent,
        };
        let rich = RichText::default();
        let clicked = ui.clickable(rect, |p, hover, _| {
            p.rounded(
                rect,
                8.,
                if active {
                    t.accent
                } else if hover {
                    t.muted
                } else {
                    t.border
                },
            );
            p.rounded(rect.inset(1.), 7., t.background);
            for (j, part) in self.rows.iter().enumerate().skip(view.first).take(cap) {
                let y = rect.y + 9. + (j - view.first) as f32 * HEIGHT;
                let line = R::new(inner.x, y, inner.w, HEIGHT);
                if active && editor.all {
                    let w = (cw * column(&text[part.clone()]) as f32 + 3.).min(inner.w);
                    p.rounded(
                        R::new(line.x, line.y, w, line.h),
                        2.,
                        mix(t.background, t.accent, 0.3),
                    );
                }
                if text.is_empty() && (!active || editor.ime.is_empty()) {
                    let hint = if active {
                        "输入命令   Shift + Enter 换行"
                    } else {
                        "输入命令"
                    };
                    p.text(line, hint, Text::new(13.5, t.muted));
                } else {
                    rich.draw(p, mono, line, text, part.clone(), grid);
                }
                if active && row == j {
                    let x = line.x + cw * column(&text[part.start..caret]) as f32;
                    editor.ime_pos = R::new(x, line.cy() - 9., 1.5, 18.);
                    p.rounded(editor.ime_pos, 0., t.accent);
                    if !editor.ime.is_empty() {
                        let style = Text::new(SIZE, t.accent);
                        let left = (x + 2.)
                            .min(line.right() - p.measure(&editor.ime, style))
                            .max(line.x);
                        let overlay = R::new(left, y, line.right() - left, HEIGHT);
                        p.rounded(overlay, 0., t.background);
                        p.text(overlay, &editor.ime, style);
                    }
                }
            }
        });
        if clicked {
            let j = (((editor.mouse[1] - rect.y - 9.) / HEIGHT) as usize).min(cap - 1);
            let caret = position(
                text,
                &self.rows,
                view.first + j,
                (editor.mouse[0] - inner.x) / cw,
            );
            editor.focus(id);
            editor.caret = caret;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{Config, Entry, Profile},
        terminal::{Status, Tab},
    };
    use luma_ui::{Context, Event, Pixmap};

    fn workspace() -> App {
        let mut app = App::new(Config::default(), None, None);
        let mut tab = Tab::new(Profile::local());
        tab.status = Status::Live;
        app.tabs.push(tab);
        app.page(Page::Session);
        app.editor.focus("draft");
        app
    }

    #[test]
    fn clipboard_is_text_even_when_it_contains_only_a_submit_key() {
        let mut app = workspace();
        app.edit_command("echo 考试", true).unwrap();
        app.edit_command("\r", true).unwrap();
        app.edit_command("  one\r\n\t二\r\n\rthree\n", true)
            .unwrap();
        let expected = "echo 考试\n  one\n\t二\n\nthree\n";
        assert_eq!(app.tabs[0].draft, expected);
        assert_eq!(preview(expected), "5 行 · echo 考试");
        assert!(app.config.history.is_empty());
        assert!(app.tabs[0].log.headings.is_empty());
        app.key("\x01").unwrap();
        for rejected in ["\0", "\x1b[201~", "\x03", &"a".repeat(16385)] {
            assert!(app.edit_command(rejected, true).is_err());
            assert_eq!(app.tabs[0].draft, expected);
        }
        // No connection: failed submissions never discard the draft.
        assert!(app.key("\r").is_err());
        assert_eq!(app.tabs[0].draft, expected);
        assert!(app.config.history.is_empty());
    }

    #[test]
    fn arrows_move_by_display_column_and_backspace_joins_lines() {
        let mut app = workspace();
        app.config.history.push(Entry {
            command: "old".into(),
            ..Default::default()
        });
        for key in ["考试abc", "\n", "a", "\n", "1234"] {
            app.key(key).unwrap();
        }
        app.key("\x1b[A").unwrap();
        assert_eq!(&app.tabs[0].draft[..app.editor.caret], "考试abc\na");
        app.key("\x1b[A").unwrap();
        assert_eq!(&app.tabs[0].draft[..app.editor.caret], "考试");
        app.key("\x1b[B").unwrap();
        app.key("\x1b[H").unwrap();
        app.key("\x7f").unwrap();
        assert_eq!(app.tabs[0].draft, "考试abca\n1234");
        app.key("\x1b[F").unwrap();
        app.key("\x1b[3~").unwrap();
        assert_eq!(app.tabs[0].draft, "考试abca1234");
        app.key("\x1b[A").unwrap();
        assert_eq!(app.tabs[0].draft, "old");
    }

    #[test]
    fn wrapped_editor_scrolls_hits_unicode_and_keeps_ime_at_the_caret() {
        let mut app = workspace();
        let mut ctx = Context::default();
        let mut pixels = Pixmap::new(1180, 768).unwrap();
        let mut paint = |app: &mut App, ctx: &mut Context| {
            ctx.render(&mut pixels, 1., |ui| app.view(ui));
        };
        paint(&mut app, &mut ctx);
        let old = app.grid;
        app.edit_command("考试aa\nb\nc\nd\ne\nf\ng\nh", true)
            .unwrap();
        paint(&mut app, &mut ctx);
        assert_eq!(app.editor.command.first, 2);
        assert!(app.grid.h < old.h);
        let bar = app
            .bars
            .tracks()
            .iter()
            .find(|track| track.hit.y > app.grid.bottom())
            .unwrap();
        assert!(app.bars.press([bar.hit.cx(), bar.top + 1.]));
        app.bars.motion(0.);
        app.bars.release();
        paint(&mut app, &mut ctx);
        assert_eq!(app.editor.command.first, 0);
        let x = app.editor.ime_pos.x + cell_width(SIZE);
        let y = app.editor.ime_pos.cy() - 5. * HEIGHT;
        app.editor.mouse = [x, y];
        for event in [Event::Move(x, y), Event::Down, Event::Up] {
            ctx.event(event);
        }
        paint(&mut app, &mut ctx);
        paint(&mut app, &mut ctx);
        assert_eq!(app.editor.caret, "考".len());
        assert!((app.editor.ime_pos.x - x).abs() < 0.1);
        app.key("中").unwrap();
        assert!(app.tabs[0].draft.starts_with("考中试"));
        let wrapped = Layout::new("考试e\u{301}ab", 30. + 4. * cell_width(SIZE));
        assert_eq!(wrapped.height(), 62.);
        assert_eq!(wrapped.rows[1].start, "考试".len());
    }

    #[test]
    fn multiline_templates_save_as_one_recallable_command() {
        let mut app = workspace();
        app.page(Page::Commands);
        app.show_template = true;
        app.editor.focus("cmd");
        app.edit_command("echo first\r\necho second", true).unwrap();
        app.key("\r").unwrap();
        assert_eq!(app.config.commands.len(), 1);
        app.page(Page::Session);
        app.editor.focus("draft");
        app.key("first").unwrap();
        app.key("\t").unwrap();
        assert_eq!(app.tabs[0].draft, "echo first\necho second");
        assert!(app.tabs[0].log.rows.is_empty());
    }
}
