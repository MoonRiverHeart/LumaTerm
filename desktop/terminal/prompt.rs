//! Recognise only what the shell paints. We never build a line editor from
//! keystrokes: history, completion, PSReadLine, and IMEs edit the VT grid.
use super::{Journal, Terminal};

/// Input events carry no text into prompt tracking.
#[derive(Clone, Copy)]
pub(super) enum Action {
    Edit,
    Submit,
    Cancel,
}

impl Action {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        match bytes {
            b"\r" | b"\n" | b"\r\n" => Self::Submit,
            b"\x03" | b"\x04" | b"\x1c" => Self::Cancel,
            _ => Self::Edit,
        }
    }
}

#[derive(Default)]
pub(super) struct Direct {
    editing: bool,
    prompt: Option<Boundary>,
    submitted: Option<Submission>,
}

struct Boundary {
    row: usize,
    prefix: String,
    right: String,
}

impl Boundary {
    fn command<'a>(&self, start: usize, line: &'a str) -> Option<&'a str> {
        if start != self.row {
            return None;
        }
        let mut echo = line.strip_prefix(&self.prefix)?.trim();
        if !self.right.is_empty()
            && let Some(typed) = echo.strip_suffix(&self.right)
            && (typed.is_empty() || typed.ends_with("  "))
        {
            echo = typed.trim_end();
        }
        if echo.is_empty() || echo.chars().all(|c| matches!(c, '*' | '•' | '●' | '·')) {
            return None;
        }
        Some(echo)
    }
}

struct Submission {
    prompt: Boundary,
    // Visible VT text, only as a fallback when ConPTY overwrites the command
    // or moves down using CUP instead of sending a line feed.
    visible: Option<String>,
}

fn sensitive(s: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphabetic()).any(|word| {
        ["password", "passphrase", "pin", "otp", "secret"]
            .iter()
            .any(|v| word.eq_ignore_ascii_case(v))
    }) || ["密码", "口令", "验证码"]
        .iter()
        .any(|sensitive| s.contains(sensitive))
}

fn shell_prompt(prefix: &str) -> bool {
    let prefix = prefix.trim();
    let Some(ch) = prefix.chars().next_back() else {
        return false;
    };
    matches!(
        ch,
        '$' | '#'
            | '%'
            | '>'
            | '❯'
            | '❱'
            | '➜'
            | '→'
            | '➤'
            | '›'
            | '»'
            | 'λ'
            | '⚡'
            | '▶'
            | '⟩'
            | '➟'
            | '➝'
            | 'ᐅ'
            | '✗'
            | '✓'
    ) || crate::symbols::private(ch)
        || prefix.starts_with(['➜', '❯', '❱', '╰'])
        || prefix
            .chars()
            .any(|ch| ('\u{e0b0}'..='\u{e0d7}').contains(&ch))
}

// Unbracketed shells can interleave output between submitted lines. Only
// match a whole block when the terminal negotiated bracketed paste.
#[derive(Clone, Copy, Default)]
pub(super) struct Echo {
    offset: usize,
    block: bool,
    redrawn: bool,
}

impl Echo {
    pub(super) fn block() -> Self {
        Self {
            block: true,
            ..Default::default()
        }
    }
    pub(super) fn more(self) -> Option<Self> {
        (self.offset != 0).then_some(self)
    }
    pub(super) fn consume(&mut self, text: &str, command: &str) -> bool {
        let body = crate::command::display(command, true);
        let remaining = &body[self.offset..];
        let line = remaining.split('\n').next().unwrap();
        let matched = if self.offset == 0 {
            is_echo(text, line)
        } else {
            text.trim_end() == line.trim_end()
        };
        if !matched {
            // Readline may repaint the highlighted paste once from the
            // prompt before echoing its last line. Require the prompt here.
            let first = body.split('\n').next().unwrap();
            if self.offset > 0
                && !self.redrawn
                && !first.is_empty()
                && text.trim_end() != first.trim_end()
                && is_echo(text, first)
            {
                self.redrawn = true;
                self.offset = first.len() + 1;
                return true;
            }
            return false;
        }
        if self.block && line.len() < remaining.len() {
            self.offset += line.len() + 1;
        } else {
            self.offset = 0;
        }
        true
    }
}

fn is_echo(text: &str, command: &str) -> bool {
    text.trim_end()
        .strip_suffix(command.trim_end())
        .is_some_and(|prefix| prefix.trim().is_empty() || shell_prompt(prefix))
}

impl Terminal {
    fn prompt_boundary(&mut self) -> Option<Boundary> {
        let screen = self.parser.screen();
        let (row, col) = screen.cursor_position();
        let marked = self
            .parser
            .callbacks()
            .command_start
            .filter(|&(at, _)| at == self.cursor_row());
        let col = marked.map_or(col, |(_, c)| c).min(self.size.0);
        let right = if marked.is_none() {
            screen
                .contents_between(row, col, row, self.size.0)
                .trim()
                .to_owned()
        } else {
            String::new()
        };
        let (start, prefix, _) = self.cursor_line_until(col);
        if sensitive(&prefix) || (marked.is_none() && !shell_prompt(&prefix)) {
            return None;
        }
        Some(Boundary {
            row: start,
            prefix,
            right,
        })
    }

    pub(super) fn observe(&mut self, action: Action, log: &mut Journal) {
        if matches!(action, Action::Cancel) || self.parser.screen().alternate_screen() {
            self.direct = Direct::default();
            return;
        }
        if !self.direct.editing {
            if matches!(action, Action::Submit) && self.parser.callbacks().command_start.is_none() {
                return;
            }
            self.direct.prompt = self.prompt_boundary();
            self.direct.editing = true;
        }
        if !matches!(action, Action::Submit) {
            return;
        }
        log.enter(self.lane);
        self.flush_blanks(log, usize::MAX);
        self.direct.editing = false;
        let Some(prompt) = self.direct.prompt.take() else {
            return;
        };
        let (_, col) = self.parser.screen().cursor_position();
        let (start, line, _) = self.cursor_line_until(col);
        let visible = prompt.command(start, &line).map(str::to_owned);
        self.direct.submitted = Some(Submission { prompt, visible });
        self.parser.callbacks_mut().command_start = None;
    }

    pub(super) fn finish_repaint(&mut self, log: &mut Journal) {
        if self.parser.screen().alternate_screen() {
            self.direct = Direct::default();
            return;
        }
        if let Some(submitted) = &self.direct.submitted
            && self.cursor_row() != submitted.prompt.row
        {
            // A soft wrap belongs to the pending command, not the next row.
            let (row, _, _) = self.cursor_line();
            self.finish_moved_prompt(log, row);
        }
    }

    pub(super) fn finish_moved_prompt(&mut self, log: &mut Journal, start: usize) {
        let Some(submitted) = &self.direct.submitted else {
            return;
        };
        let row = submitted.prompt.row;
        if start == row {
            return;
        }
        // ConPTY can finish echoing and reposition the cursor in the same
        // packet. Read the final echo from the old row before it scrolls off.
        let top = self.viewport_top();
        if start > row && row >= top {
            let screen = self.parser.screen();
            let r = (row - top) as u16;
            let mut end = r;
            while usize::from(end) + top + 1 < start && screen.row_wrapped(end) {
                end += 1;
            }
            let rendered = screen.contents_between(r, 0, end, self.size.0);
            if let Some(command) = submitted.prompt.command(row, &rendered) {
                log.direct_command(command.to_owned());
                self.direct.submitted = None;
                return;
            }
        }
        self.direct.finish(log);
    }
}

impl Direct {
    pub fn finish(&mut self, log: &mut Journal) {
        if let Some(s) = self.submitted.take()
            && let Some(cmd) = s.visible
        {
            log.direct_command(cmd);
        }
    }

    pub fn newline(&mut self, log: &mut Journal, start: usize, text: &str) -> bool {
        let Some(s) = self.submitted.take() else {
            return false;
        };
        // A fast Enter may beat the final echo. Prefer the complete, redrawn
        // line whenever it still occupies the original prompt position.
        if let Some(cmd) = s.prompt.command(start, text) {
            log.direct_command(cmd.to_owned());
            return true;
        }
        if let Some(cmd) = s.visible {
            log.direct_command(cmd);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Profile,
        terminal::{Tab, nz},
    };

    fn action(t: &mut Tab, event: Action) {
        t.current.observe(event, &mut t.log);
    }

    fn commands(t: &Tab) -> Vec<&str> {
        t.log
            .rows
            .iter()
            .filter(|l| l.heading)
            .map(|l| l.text.as_str())
            .collect()
    }

    #[cfg(windows)]
    #[test]
    fn local_conpty_powershell_direct_input_updates_timeline() {
        use crate::{session::Secret, terminal::Status};
        use std::time::{Duration, Instant};
        fn wait(t: &mut Tab, condition: impl Fn(&Tab) -> bool) {
            let start = Instant::now();
            while !condition(t) {
                t.poll();
                assert!(
                    start.elapsed() < Duration::from_secs(20),
                    "PowerShell screen {:?}, commands {:?}",
                    t.parser.screen().contents(),
                    commands(t)
                );
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        let mut t = Tab::new(Profile::local());
        t.start(Secret::default(), None, None);
        wait(&mut t, |t| {
            t.status == Status::Live && t.parser.screen().contents().trim_end().ends_with('>')
        });
        let prompt = r#"function prompt { "Luma`nPS> " }"#;
        t.execute(prompt).unwrap();
        wait(&mut t, |t| {
            t.parser
                .screen()
                .contents()
                .trim_end()
                .ends_with("Luma\nPS>")
        });
        let cmd = "Write-Output (2400 + 11)";
        t.interact(cmd.as_bytes().to_vec()).unwrap();
        wait(&mut t, |t| t.parser.screen().contents().contains(cmd));
        t.interact(vec![b'\r']).unwrap();
        wait(&mut t, |t| {
            t.parser.screen().contents().contains("2411") && t.log.headings.len() >= 2
        });
        assert_eq!(commands(&t), [prompt, cmd]);
        let block = "$lumaResult = 7000\r\nWrite-Output ($lumaResult + 43)\r\n";
        let entry = t.execute(block).unwrap();
        wait(&mut t, |t| t.parser.screen().contents().contains("7043"));
        assert_eq!(entry.command, block.replace("\r\n", "\n"));
        assert_eq!(commands(&t), [prompt, cmd, &entry.command]);
        t.interact(b"exit\r".to_vec()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "run with LUMATERM_SHELL=/bin/sh"]
    fn local_pty_direct_input_drives_timeline_without_storing_hidden_input() {
        use crate::{session::Secret, terminal::Status};
        use std::time::{Duration, Instant};

        fn wait_for(t: &mut Tab, condition: impl Fn(&Tab) -> bool) {
            let start = Instant::now();
            while !condition(t) {
                t.poll();
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "missing visible PTY echo"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        let mut t = Tab::new(Profile::local());
        t.start(Secret::default(), None, None);
        wait_for(&mut t, |t| {
            t.status == Status::Live && !t.parser.screen().contents().is_empty()
        });
        t.execute("PS1='❯'").unwrap();
        wait_for(&mut t, |t| {
            t.parser.screen().contents().trim_end().ends_with('❯')
        });
        // Submit before polling so an echo can legitimately be in flight.
        let cmd = "printf '%s\\n' 检查";
        t.interact(cmd.as_bytes().to_vec()).unwrap();
        t.interact(vec![b'\r']).unwrap();
        wait_for(&mut t, |t| {
            t.log.rows.back().is_some_and(|r| r.text == "检查")
        });
        assert_eq!(commands(&t), ["PS1='❯'", cmd]);
        assert_eq!(t.log.headings.len(), 2);
        assert_eq!(t.log.group_text(1024).unwrap(), "检查");

        t.execute(
            "stty -echo; printf 'Password: '; read ignored; stty echo; printf '\\nverified\\n'",
        )
        .unwrap();
        wait_for(&mut t, |t| {
            t.parser
                .screen()
                .contents()
                .trim_end()
                .ends_with("Password:")
        });
        t.interact(b"hidden-answer".to_vec()).unwrap();
        t.interact(vec![b'\r']).unwrap();
        wait_for(&mut t, |t| {
            t.log.rows.back().is_some_and(|r| r.text == "verified")
        });
        assert_eq!(t.log.headings.len(), 3);
        assert!(t.log.rows.iter().all(|r| !r.text.contains("hidden-answer")));
        let entry = t.execute("n=42\r\nprintf '多行-%s\\n' \"$n\"\r\n").unwrap();
        wait_for(&mut t, |t| t.log.rows.iter().any(|r| r.text == "多行-42"));
        assert_eq!(entry.command, "n=42\nprintf '多行-%s\\n' \"$n\"\n");
        assert_eq!(t.log.headings.len(), 4);
        t.interact(b"exit\r".to_vec()).unwrap();
    }

    #[test]
    fn powershell_redraw_uses_final_echo_not_prefill_or_right_prompt() {
        let mut t = Tab::new(Profile::local());
        t.feed(b"PS C:\\dev> \x1b[50G12:01\x1b[12G");
        action(&mut t, Action::Edit);
        t.feed(b"\x1b[33mgit\x1b[90m checkout\x1b[0m\x1b[15G");
        action(&mut t, Action::Submit);
        t.feed(b"\r\x1b[2KPS C:\\dev> \x1b[33mgit\x1b[0m status\r\non branch main\r\n");
        assert_eq!(commands(&t), ["git status"]);
        assert_eq!(t.log.headings.len(), 1);
        assert_eq!(t.log.group_text(1024).unwrap(), "on branch main");
    }

    #[test]
    fn multiline_powerline_and_history_do_not_need_a_space() {
        let mut t = Tab::new(Profile::local());
        t.feed("\u{e0a0} main git:(dev)\r\n╰─\u{e0b0}".as_bytes());
        action(&mut t, Action::Edit);
        t.feed("\x1b[32mecho \"考试 > $x\"\x1b[0m".as_bytes());
        action(&mut t, Action::Submit);
        t.feed("\r\n考试 > ok\r\n❯".as_bytes());
        action(&mut t, Action::Edit);
        t.feed(b"date");
        action(&mut t, Action::Submit);
        t.feed(b"\r\n12:00\r\n");
        assert_eq!(commands(&t), [r#"echo "考试 > $x""#, "date"]);
        assert_eq!(t.log.headings.len(), 3);
        assert_eq!(t.log.rows[0].label(), crate::terminal::DEFAULT_OUTPUT);
        assert_eq!(t.log.group_text(1024).unwrap(), "12:00");
    }

    #[test]
    fn osc_boundaries_use_only_visible_text_even_for_fast_enter() {
        for family in ["133", "633"] {
            let mut t = Tab::new(Profile::local());
            t.feed(format!("\x1b]{family};A\x07custom | \x1b]{family};B\x07").as_bytes());
            action(&mut t, Action::Edit);
            action(&mut t, Action::Submit);
            let echo = format!(
                "dir\x1b]{family};E;secret;not-trusted\x07\r\n\x1b]{family};C\x07report\r\n\x1b]{family};D;0\x07"
            );
            for byte in echo.bytes() {
                t.feed(&[byte]);
            }
            assert_eq!(commands(&t), ["dir"]);
            assert_eq!(t.log.group_text(1024).unwrap(), "report");
            assert_eq!(t.parser.callbacks().exit, Some(0));
        }
    }

    #[test]
    fn conpty_cursor_motion_commits_once_even_when_enter_beats_echo() {
        for bytes in [b"atus\x1b[2;1Hclean\r\n".as_slice(), b"atus\x1b[2;1Hclean"] {
            let mut t = Tab::new(Profile::local());
            t.feed(b"PS C:\\dev> ");
            action(&mut t, Action::Edit);
            t.feed(b"git st");
            action(&mut t, Action::Submit);
            t.feed(bytes);
            assert_eq!(commands(&t), ["git status"]);
            if !bytes.ends_with(b"\n") {
                t.feed(b"\r\n");
            }
            assert_eq!(t.log.group_text(1024).unwrap(), "clean");
        }
    }

    #[test]
    fn wrapped_echo_keeps_wide_glyphs_and_styled_output() {
        let mut t = Tab::new(Profile::local());
        t.size = (8, 4);
        t.parser.set_size(nz(4), nz(8));
        t.feed(b"root# ");
        action(&mut t, Action::Edit);
        t.feed("echo 考".as_bytes());
        action(&mut t, Action::Submit);
        t.feed("试\r\n\x1b[31m考试\x1b[0m\r\n".as_bytes());
        assert_eq!(commands(&t), ["echo 考试"]);
        let row = t.log.rows.back().unwrap();
        assert_eq!(row.text, "考试");
        assert_eq!(row.unit, t.log.headings[0]);
        assert_eq!(row.spans[0].fg, vt100::Color::Idx(1));
    }

    #[test]
    fn no_echo_password_prompts_control_c_and_output_do_not_create_commands() {
        for prompt in ["Password: ", "Enter PIN> ", "密码❯", ">", "ask: ", ""] {
            let mut t = Tab::new(Profile::local());
            t.feed(prompt.as_bytes());
            action(&mut t, Action::Edit);
            if !prompt.is_empty() {
                t.feed(b"*****");
            }
            action(&mut t, Action::Submit);
            t.feed(b"\r\nunexpected > text\r\n$ output\r\n");
            assert!(commands(&t).is_empty());
            t.feed(b"$ ");
            action(&mut t, Action::Edit);
            t.feed(b"cancelled");
            action(&mut t, Action::Cancel);
            t.feed(b"^C\r\n");
            assert!(commands(&t).is_empty());
        }
        let mut t = Tab::new(Profile::local());
        t.feed(b"\x1b[?1049h$ ");
        action(&mut t, Action::Edit);
        t.feed(b"vim");
        action(&mut t, Action::Submit);
        t.feed(b"\r\n\x1b[?1049l");
        assert!(commands(&t).is_empty());
    }
}
