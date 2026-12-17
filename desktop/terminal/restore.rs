//! Restore only rendered text. Never feed the raw transcript to a shell or
//! send historical terminal replies to the next connection.
use super::*;
use crate::archive::Resumed;

impl Journal {
    pub(crate) fn restore_floor(&self) -> u64 {
        self.rows
            .front()
            .map_or(self.next, |line| line.id.saturating_sub(1))
    }

    pub(crate) fn begin_shell(&mut self, lane: u32) {
        self.enter(lane);
        self.unit = 0;
        self.awaiting_echo = false;
        self.syntax.remove(&lane);
    }

    pub(crate) fn load_history(&mut self, history: Resumed) {
        self.query = history.query;
        self.next = history.last;
        self.markers = history.markers;
        self.truncated = history.rows.first().is_some_and(|r| r.id > 1)
            || history
                .rows
                .first()
                .zip(history.rows.get(1))
                .is_some_and(|(a, b)| a.id + 1 < b.id);
        let current = self.lane;
        let mut defaults = std::collections::HashMap::new();
        for mut row in history.rows {
            self.enter(row.lane);
            if row.unit == 0 {
                // Before 2.1.2 unassigned output had no group identifier.
                row.unit = *defaults.entry(row.lane).or_insert(row.id);
            } else {
                defaults.remove(&row.lane);
            }
            self.unit = row.unit;
            if row.starts_group() {
                self.headings.push_back(row.id);
            }
            if row.heading {
                self.syntax.entry(row.lane).or_default().command(&row.text);
            } else {
                self.counts[row.level] += 1;
            }
            self.rows.push_back(row);
        }
        self.enter(current);
        self.recording = Some(history.recording);
    }
}

impl Terminal {
    pub(crate) fn capture(&self) -> String {
        if !self.allow_snapshot {
            return String::new();
        }
        self.rendered_screen()
    }

    pub(super) fn rendered_screen(&self) -> String {
        let screen = self.parser.screen();
        if screen.alternate_screen() {
            return String::new();
        }
        let mut data = String::new();
        let mut state = Default::default();
        screen
            .write_contents_formatted_basic(
                &mut data,
                vt100::capture::BasicFormattedCaptureRange::Full(&mut state),
            )
            .expect("writing to a String cannot fail");
        data.truncate(data.trim_end_matches('\n').len());
        data
    }

    pub(crate) fn restore_screen(
        &mut self,
        size: Size,
        scroll: usize,
        data: &str,
        restarting: bool,
    ) {
        self.size = (size.0.clamp(2, 500), size.1.clamp(1, 240));
        self.parser.set_size(nz(self.size.1), nz(self.size.0));
        if data.is_empty() {
            return;
        }
        // Basic formatted captures contain only SGR and newlines. Reject
        // other controls even if a local database was manually edited.
        let mut chars = data.chars();
        while let Some(ch) = chars.next() {
            if ch == '\x1b' {
                if chars.next() != Some('[')
                    || chars.find(|c| !c.is_ascii_digit() && !matches!(c, ';' | ':')) != Some('m')
                {
                    return;
                }
            } else if ch.is_control() && ch != '\n' {
                return;
            }
        }
        for (i, line) in data.split('\n').enumerate() {
            if i > 0 {
                self.parser.process(b"\r\n");
            }
            self.parser.process(line.as_bytes());
        }
        self.parser.process(b"\x1b[0m\r\n");
        if restarting {
            self.parser
                .process("\x1b[2m── 新会话 ──\x1b[0m\r\n".as_bytes());
        }
        // New local ConPTY shells typically clear and redraw the whole
        // viewport. Move the previous screen into history before that redraw.
        let extra = if restarting
            && cfg!(windows)
            && self.profile.protocol == crate::config::Protocol::Local
        {
            self.protect_viewport()
        } else {
            0
        };
        self.line_start = self.cursor_row();
        self.parser.screen_mut().set_scrollback(if scroll > 0 {
            scroll.saturating_add(extra)
        } else {
            0
        });
    }

    fn protect_viewport(&mut self) -> usize {
        let rows = self.parser.screen().cursor_position().0;
        for _ in 1..self.size.1 {
            self.parser.process(b"\r\n");
        }
        self.parser.process(b"\x1b[H");
        usize::from(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conpty_clear_leaves_the_last_output_in_scrollback() {
        let mut t = Terminal::new(Profile::local(), 1, false);
        t.restore_screen((40, 6), 0, "one\n\x1b[32mtwo\x1b[0m", false);
        t.protect_viewport();
        t.parser.process(b"\x1b[2J\x1b[HPS> ");
        assert_eq!(t.parser.screen().contents().trim(), "PS>");
        t.parser.screen_mut().set_scrollback(2);
        assert!(t.parser.screen().contents().starts_with("one\ntwo\nPS>"));
        assert_eq!(
            t.parser.screen().cell(1, 0).unwrap().fgcolor(),
            vt100::Color::Idx(2)
        );
    }

    #[test]
    fn no_replies_or_osc_sequences_in_screen_restoration() {
        for bad in ["prefix\x1b[6n", "\x1b]52;c;abc\x07", "\x1b[2J"] {
            let mut t = Terminal::new(Profile::local(), 1, false);
            t.restore_screen((80, 25), 0, bad, true);
            assert!(t.parser.screen().contents().is_empty());
            assert!(t.parser.callbacks().reply.is_empty());
        }
    }
}
