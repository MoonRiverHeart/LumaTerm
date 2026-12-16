use crate::{terminal::Journal, widgets::*};
use luma_ui::{Text, Ui, mix};

impl Journal {
    pub fn navigate(&mut self, key: &str) -> bool {
        let current = self.peek.or(self.selected).unwrap_or(self.unit);
        let next = match key {
            "\x1b[A" => self.rows.iter().rev().find(|r| r.heading && r.id < current),
            "\x1b[B" => self.rows.iter().find(|r| r.heading && r.id > current),
            "\r" if self.peek.is_some() => {
                self.jump = self.peek;
                return true;
            }
            _ => return false,
        };
        self.timeline = true;
        self.peek = Some(next.map_or(current, |r| r.id));
        self.reveal = true;
        true
    }
    pub fn locate(&mut self, visible: &[usize], cap: usize) {
        let Some(id) = self.jump.take() else {
            return;
        };
        if let Some(pos) = visible.iter().position(|&i| self.rows[i].unit == id) {
            self.selected = Some(id);
            self.peek = None;
            self.folded.remove(&id);
            self.scroll = visible.len().saturating_sub(cap + pos);
        }
    }
    pub fn rail(&mut self, ui: &mut Ui, area: R, mouse: [f32; 2], visible: &[usize]) -> bool {
        let t = ui.theme;
        let commands: Vec<_> = self.rows.iter().filter(|row| row.heading).collect();
        let list = R::new(area.x + 9., area.y + 39., area.w - 14., area.h - 75.);
        let cap = (list.h / 51.) as usize;
        let current = self.peek.or(self.selected).unwrap_or(self.unit);
        if self.reveal {
            if let Some(i) = commands.iter().position(|r| r.id == current) {
                self.timeline_scroll = i.saturating_sub(cap / 2);
            }
            self.reveal = false;
        }
        if self.peek.is_none()
            && self.selected.is_none()
            && self.timeline_scroll == 0
            && !list.contains(mouse)
        {
            self.timeline_scroll = commands.len().saturating_sub(cap);
        }
        rule(ui, R::new(area.x, area.y, 1., area.h));
        bold(
            ui,
            R::new(area.x + 20., area.y, area.w - 20., 27.),
            &format!("时间线   {}", commands.len()),
            13.,
            t.muted,
        );
        scroll(
            ui,
            list,
            &mut self.timeline_scroll,
            commands.len(),
            cap,
            mouse,
        );
        if commands.is_empty() {
            sub(
                ui,
                R::new(list.x + 11., list.y, list.w - 12., 30.),
                "等待第一条命令",
            );
        }
        let mut clicked = false;
        for (i, command) in commands
            .iter()
            .skip(self.timeline_scroll)
            .take(cap)
            .enumerate()
        {
            let row = R::new(list.x, list.y + i as f32 * 51., list.w - 6., 50.);
            let active = current == command.id;
            let in_filter = visible.iter().any(|&idx| self.rows[idx].unit == command.id);
            let dot = row.x + 12.;
            let center = row.y + 14.;
            let start = if i == 0 { center } else { row.y };
            let bottom = if i + 1 == cap || i + 1 + self.timeline_scroll == commands.len() {
                center
            } else {
                row.bottom() + 1.
            };
            if ui.clickable(row, |p, hover, _| {
                if active || hover {
                    p.rounded(
                        R::new(row.x + 22., row.y, row.w - 22., row.h - 3.),
                        7.,
                        if active {
                            mix(t.background, t.accent, 0.09)
                        } else {
                            t.soft
                        },
                    );
                }
                p.line(&[(dot, start), (dot, bottom)], 1., t.border);
                p.circle(
                    dot,
                    center,
                    if active { 4.5 } else { 3. },
                    if active { t.accent } else { t.muted },
                );
                if !active {
                    p.circle(dot, center, 1.75, t.background);
                }
                p.text(
                    R::new(row.x + 32., row.y + 3., row.w - 38., 20.),
                    &command.time,
                    Text::new(11.5, t.muted),
                );
                p.text(
                    R::new(row.x + 32., row.y + 21., row.w - 38., 23.),
                    &command.text,
                    Text::new(
                        13.,
                        if !in_filter {
                            t.muted
                        } else if active {
                            t.accent
                        } else {
                            t.text
                        },
                    ),
                );
            }) {
                clicked = true;
                if self.peek == Some(command.id) {
                    self.jump = self.peek;
                }
                self.peek = Some(command.id);
            }
        }
        if let Some(id) = self.peek {
            if btn(
                ui,
                R::new(area.x + 19., area.bottom() - 31., area.w - 28., 30.),
                "定位   ↵",
            ) {
                self.jump = Some(id);
                clicked = true;
            }
        } else {
            sub(
                ui,
                R::new(area.x + 19., area.bottom() - 30., area.w - 20., 28.),
                "↑ ↓ 选择  ·  回车定位",
            );
        }
        clicked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_previews_then_jumps() {
        let mut log = Journal::default();
        log.command("first");
        log.record("one".into());
        log.command("second");
        log.record("two".into());
        let visible = log.visible(false, None);
        assert!(log.navigate("\x1b[A"));
        log.locate(&visible, 2);
        assert_eq!(log.scroll, 0);
        assert_eq!(log.peek, Some(1));
        log.navigate("\r");
        log.locate(&visible, 2);
        assert_eq!(log.scroll, 2);
        assert_eq!(log.selected, Some(1));
    }
}
