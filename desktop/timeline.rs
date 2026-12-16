use crate::{terminal::Journal, widgets::*};
use luma_ui::{Text, Ui, mix};
use std::time::{Duration, Instant};

/// Only an actual pointer hover can produce a tooltip. Keyboard preview
/// and selected unit are separate and never hold a popup open.
#[derive(Default)]
pub struct Hover {
    entry: Option<(u64, Instant)>,
    dismissed: bool,
}
impl Hover {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    fn update(&mut self, target: Option<u64>, clicked: bool, now: Instant) -> Option<Duration> {
        let Some(id) = target else {
            self.clear();
            return None;
        };
        if self.entry.is_none_or(|(previous, _)| previous != id) {
            self.entry = Some((id, now));
            self.dismissed = false;
        }
        self.dismissed |= clicked;
        if self.dismissed {
            return None;
        }
        Some(
            Duration::from_millis(320).saturating_sub(now.saturating_duration_since(self.entry?.1)),
        )
    }
}
pub struct Tip {
    pub id: u64,
    y: f32,
}
impl Journal {
    pub fn navigate(&mut self, key: &str) -> bool {
        match key {
            "\x1b[5~" => self.read.page -= 1,
            "\x1b[6~" => self.read.page += 1,
            "\x1b[H" => self.read.top = self.rows.front().map(|r| r.id),
            "\x1b[F" => self.follow(),
            "\r" if self.peek.is_some() => self.jump = self.peek,
            "\x1b[A" | "\x1b[B" => {
                let current = self.peek.or(self.selected).unwrap_or(self.unit);
                let mut headings = self.rows.iter().filter(|r| r.heading);
                let next = if key == "\x1b[A" {
                    headings.rfind(|r| r.id < current)
                } else {
                    headings.find(|r| r.id > current)
                };
                if let Some(id) = next.map(|r| r.id).or_else(|| {
                    self.rows
                        .iter()
                        .find(|r| r.id == current && r.heading)
                        .map(|r| r.id)
                }) {
                    self.timeline = true;
                    self.peek = Some(id);
                    self.reveal = true;
                }
            }
            _ => return false,
        }
        true
    }
    /// Expand first and only then calculate the position in the new layout.
    /// Keep an excluded command reachable without losing the old search.
    pub fn locate(&mut self, visible: &[usize]) -> bool {
        let Some(id) = self.jump.take() else {
            return false;
        };
        if !self.rows.iter().any(|r| r.id == id && r.heading) {
            return false;
        }
        let mut changed = self.folded.remove(&id);
        if !self.query.is_empty() || self.filter != 0 {
            let shown = visible
                .iter()
                .filter(|&&idx| self.rows[idx].unit == id)
                .count();
            let total = self.rows.iter().filter(|row| row.unit == id).count();
            if shown != total {
                self.read.resume_filter = Some((
                    std::mem::take(&mut self.query),
                    std::mem::take(&mut self.filter),
                ));
                changed = true;
            }
        }
        self.peek = None;
        self.selected = Some(id);
        self.read.top = Some(id);
        self.read.hit = None;
        self.read.step = 0;
        self.read.page = 0;
        changed
    }
    pub fn rail(
        &mut self,
        ui: &mut Ui,
        area: R,
        mouse: [f32; 2],
        visible: &[usize],
    ) -> (bool, Option<Tip>) {
        let t = ui.theme;
        let commands: Vec<_> = self.rows.iter().filter(|row| row.heading).collect();
        let list = R::new(area.x + 9., area.y + 39., area.w - 14., area.h - 75.);
        let cap = (list.h / 51.) as usize;
        let current = self.peek.or(self.selected).unwrap_or(self.unit);
        if self.reveal {
            if let Some(i) = commands.iter().position(|r| r.id == current) {
                if i < self.timeline_scroll {
                    self.timeline_scroll = i;
                } else if i >= self.timeline_scroll + cap {
                    self.timeline_scroll = (i + 1).saturating_sub(cap);
                }
            }
            self.reveal = false;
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
                "暂无命令",
            );
        }
        let mut clicked = false;
        let mut hovered = None;
        for (i, cmd) in commands
            .iter()
            .skip(self.timeline_scroll)
            .take(cap)
            .enumerate()
        {
            let row = R::new(list.x, list.y + i as f32 * 51., list.w - 6., 50.);
            let active = current == cmd.id;
            let in_filter = visible
                .binary_search_by_key(&cmd.id, |&idx| self.rows[idx].unit)
                .is_ok();
            let dot = row.x + 12.;
            let center = row.y + 14.;
            let start = if i == 0 { center } else { row.y };
            let bottom = if i + 1 == cap || i + 1 + self.timeline_scroll == commands.len() {
                center
            } else {
                row.bottom() + 1.
            };
            if ui.clickable(row, |p, h, _| {
                if h {
                    hovered = Some(Tip {
                        id: cmd.id,
                        y: row.cy(),
                    });
                }
                if active || h {
                    p.rounded(
                        R::new(row.x + 22., row.y, row.w - 22., row.h - 3.),
                        7.,
                        if active {
                            mix(t.background, t.accent, 0.15)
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
                    &cmd.time,
                    Text::new(11.5, t.muted),
                );
                let color = if !in_filter {
                    t.muted
                } else if active {
                    t.accent
                } else {
                    t.text
                };
                p.text(
                    R::new(row.x + 32., row.y + 21., row.w - 38., 23.),
                    &cmd.text,
                    Text::new(13., color),
                );
            }) {
                clicked = true;
                self.jump = Some(cmd.id);
            }
        }
        if self.peek.is_some() {
            if btn(
                ui,
                R::new(area.x + 19., area.bottom() - 31., area.w - 28., 30.),
                "定位   ↵",
            ) {
                self.jump = self.peek;
                clicked = true;
            }
        } else {
            sub(
                ui,
                R::new(area.x + 19., area.bottom() - 30., area.w - 20., 28.),
                "↑ ↓ 预览  ·  点击定位",
            );
        }
        let wait = self
            .hover
            .update(hovered.as_ref().map(|h| h.id), clicked, Instant::now());
        if let Some(wait) = wait {
            if wait.is_zero() {
                return (clicked, hovered);
            }
            ui.request_redraw_after(wait);
        }
        (clicked, None)
    }
    pub fn tooltip(&self, ui: &mut Ui, area: R, tip: Tip) {
        let Some(cmd) = self.rows.iter().find(|r| r.id == tip.id) else {
            return;
        };
        let t = ui.theme;
        let w = (area.w - 18.).clamp(150., 390.);
        let mut lines = crate::library::wrap(&cmd.text, ((w - 30.) / 9.) as usize);
        if lines.len() > 4 {
            lines.truncate(4);
            lines[3].push('…');
        }
        let h = 49. + lines.len() as f32 * 21.;
        let a = R::new(
            area.right() - w - 7.,
            (tip.y - h / 2.).clamp(area.y, (area.bottom() - h).max(area.y)),
            w,
            h,
        );
        panel(ui, a);
        let n = self
            .rows
            .iter()
            .filter(|r| r.unit == cmd.id && !r.heading)
            .count();
        sub(
            ui,
            R::new(a.x + 14., a.y + 9., w - 28., 22.),
            &format!("{}    ·    {} 行输出", cmd.time, n),
        );
        for (i, line) in lines.iter().enumerate() {
            text(
                ui,
                R::new(a.x + 14., a.y + 35. + i as f32 * 21., w - 28., 21.),
                line,
                13.,
                t.text,
            );
        }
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
        let visible = log.results(false).unwrap().rows;
        assert!(log.navigate("\x1b[A"));
        log.locate(&visible);
        assert_eq!(log.read.top, None);
        assert_eq!(log.peek, Some(1));
        log.navigate("\r");
        log.locate(&visible);
        assert_eq!(log.first_row(&visible, 2, 0), 0);
        assert_eq!(log.selected, Some(1));
    }
    #[test]
    fn tooltip_is_pointer_scoped_and_click_suppresses_it() {
        let mut hover = Hover::default();
        let now = Instant::now();
        let later = now + Duration::from_millis(500);
        assert!(hover.update(Some(8), false, now).unwrap() > Duration::ZERO);
        assert_eq!(hover.update(Some(8), false, later), Some(Duration::ZERO));
        assert_eq!(hover.update(None, false, later), None);
        assert!(hover.entry.is_none());
        assert_eq!(hover.update(Some(8), true, later), None);
        assert_eq!(
            hover.update(Some(8), false, later + Duration::from_secs(1)),
            None
        );
    }
    #[test]
    fn click_expands_prior_to_seeking_and_filter_can_be_restored() {
        let mut log = Journal::default();
        log.command("first");
        for i in 0..30 {
            log.record(format!("one {i}"));
        }
        log.command("second");
        log.folded.insert(1);
        log.query = "second".into();
        let results = log.results(true).unwrap();
        log.jump = Some(1);
        assert!(log.locate(&results.rows));
        assert_eq!(log.selected, Some(1));
        assert!(!log.folded.contains(&1));
        let results = log.results(true).unwrap();
        assert_eq!(log.first_row(&results.rows, 5, 0), 0);
        assert_eq!(results.rows.len(), 32);
        assert_eq!(log.read.resume_filter, Some(("second".into(), 0)));
    }

    #[test]
    fn luma_single_click_reopens_and_anchors_the_right_block() {
        use luma_ui::{Context, Event, Pixmap};
        let mut log = Journal::default();
        log.command("build");
        log.record("output".into());
        log.command("check");
        for i in 0..40 {
            log.record(format!("item {i}"));
        }
        log.command("done");
        log.folded.insert(3);
        let mut ui = Context::default();
        let mut pixels = Pixmap::new(240, 360).unwrap();
        let area = R::new(0., 0., 240., 360.);
        let visible = log.results(false).unwrap().rows;
        ui.render(&mut pixels, 1., |ui| {
            log.rail(ui, area, [0., 0.], &visible);
        });
        for event in [Event::Move(90., 102.), Event::Down, Event::Up] {
            ui.event(event);
        }
        ui.render(&mut pixels, 1., |ui| {
            let (clicked, tip) = log.rail(ui, area, [90., 102.], &visible);
            assert!(clicked && tip.is_none());
        });
        assert!(log.locate(&visible));
        let expanded = log.results(false).unwrap();
        assert_eq!(log.selected, Some(3));
        assert_eq!(expanded.rows.len(), 44);
        let first = log.first_row(&expanded.rows, 8, 0);
        assert_eq!(log.rows[expanded.rows[first]].text, "check");
        ui.event(Event::Leave);
        ui.render(&mut pixels, 1., |ui| {
            let (_, tip) = log.rail(ui, area, [-1., -1.], &expanded.rows);
            assert!(tip.is_none());
        });
        assert!(log.hover.entry.is_none());
        assert_eq!(log.selected, Some(3));
    }
}
