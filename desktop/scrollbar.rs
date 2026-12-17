//! Pointer capture belongs to the window. Use the last displayed tracks on
//! mouse-down, even when press, move and release arrive between two frames.
use crate::widgets::{R, fill};
use luma_ui::{Ui, mix};

#[derive(Clone, Copy)]
struct Track {
    hit: R,
    top: f32,
    height: f32,
}

#[derive(Clone, Copy)]
struct Drag {
    hit: R,
    // Keep the point that was grabbed under the pointer if output grows.
    grab: f32,
    y: f32,
    released: bool,
}

#[derive(Default)]
pub struct Scrollbars {
    tracks: Vec<Track>,
    drag: Option<Drag>,
    mouse: [f32; 2],
}

impl Scrollbars {
    pub fn begin(&mut self, mouse: [f32; 2]) {
        self.mouse = mouse;
        self.tracks.clear();
    }

    pub fn press(&mut self, point: [f32; 2]) -> bool {
        let Some(track) = self.tracks.iter().rev().find(|t| t.hit.contains(point)) else {
            return false;
        };
        let grab = (point[1] - track.top) / track.height;
        self.drag = Some(Drag {
            hit: track.hit,
            grab: if (0.0..=1.0).contains(&grab) {
                grab
            } else {
                0.5
            },
            y: point[1],
            released: false,
        });
        true
    }

    pub fn motion(&mut self, y: f32) -> bool {
        if let Some(drag) = &mut self.drag
            && !drag.released
        {
            drag.y = y;
            return true;
        }
        false
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some_and(|d| !d.released)
    }

    pub fn release(&mut self) -> bool {
        if let Some(drag) = &mut self.drag {
            drag.released = true;
            return true;
        }
        false
    }

    pub fn cancel(&mut self) {
        self.drag = None;
        self.tracks.clear();
    }

    /// Standard lists use a top-relative visible row. Logs and terminals
    /// translate this position to their own anchor or scrollback offset.
    pub fn list(&mut self, ui: &Ui, area: R, first: &mut usize, total: usize, cap: usize) {
        if area.contains(self.mouse) && self.drag.is_none() {
            *first = first.saturating_add_signed((-ui.scroll_delta() * 3.).round() as isize);
        }
        *first = self.position(area, *first, total, cap);
    }

    pub fn position(&mut self, area: R, first: usize, total: usize, cap: usize) -> usize {
        let max = total.saturating_sub(cap);
        let mut first = first.min(max);
        if max == 0 || cap == 0 || area.h < 12. {
            return first;
        }
        // The visual thumb stays thin. The wider hit area includes the gutter.
        let hit = R::new(area.right() - 8., area.y, 12., area.h);
        let height = (area.h * cap as f32 / total as f32)
            .max(22.)
            .min(area.h - 8.);
        let travel = area.h - height;
        if let Some(drag) = self.drag.filter(|d| d.hit == hit) {
            let fraction = ((drag.y - area.y - drag.grab * height) / travel).clamp(0., 1.);
            first = (fraction as f64 * max as f64).round() as usize;
        }
        let top = area.y + travel * first as f32 / max as f32;
        self.tracks.push(Track { hit, top, height });
        first
    }

    pub fn paint(&mut self, ui: &mut Ui) {
        self.drag = self
            .drag
            .filter(|d| !d.released && self.tracks.iter().any(|t| t.hit == d.hit));
        let t = ui.theme;
        for track in &self.tracks {
            let mut hover = false;
            // Register last so nearby rows don't take hover over the thumb.
            ui.clickable(track.hit, |_, h, _| hover = h);
            let active = self.drag.is_some_and(|d| d.hit == track.hit);
            let (over, down) = crate::motion::control(ui, track.hit, (hover || active, active));
            let width = 4. + 3. * over;
            let x = track.hit.cx() - width / 2.;
            if over > 0.01 {
                fill(
                    ui,
                    R::new(x, track.hit.y, width, track.hit.h),
                    width / 2.,
                    mix(t.background, t.border, 0.42 * over),
                );
            }
            let color = mix(mix(t.border, t.muted, 0.32 + 0.5 * over), t.accent, down);
            fill(
                ui,
                R::new(x, track.top, width, track.height),
                width / 2.,
                color,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::{App, Page},
        config::{Config, Profile},
        terminal::{Mode, Status, Tab},
    };
    use luma_ui::{Context, Event, Pixmap};

    #[test]
    fn thumb_grab_offset_release_and_track_click() {
        let mut bars = Scrollbars::default();
        let a = R::new(5., 50., 280., 500.);
        let b = R::new(305., 50., 100., 500.);
        assert_eq!(bars.position(a, 40, 100, 20), 40);
        assert_eq!(bars.position(b, 0, 40, 10), 0);
        assert!(!bars.press([270., 260.]));
        assert!(bars.press([283., 260.]));
        bars.begin([0., 0.]);
        assert_eq!(bars.position(a, 40, 100, 20), 40);
        assert!(bars.motion(360.));
        assert!(bars.release()); // no frame between move and up
        assert!(!bars.motion(3.));
        bars.begin([0., 0.]);
        assert_eq!(bars.position(b, 0, 40, 10), 0);
        assert_eq!(bars.position(a, 40, 100, 20), 60);
        assert!(bars.press([283., 50.]));
        bars.begin([0., 0.]);
        assert_eq!(bars.position(a, 60, 100, 20), 0);
        assert!(bars.motion(800.));
        assert_eq!(bars.position(a, 0, 100, 20), 80);
        bars.cancel();
        assert!(!bars.motion(0.));
        assert_eq!(bars.position(a, 5, 8, 10), 0);
        assert!(!bars.press([283., 255.]));
    }

    #[test]
    fn terminal_and_log_drag_independently_at_fractional_dpi() {
        let mut app = App::new(Config::default(), None, None);
        let mut tab = Tab::new(Profile::local());
        tab.status = Status::Live;
        for i in 0..60 {
            tab.log.command(&format!("command {i}"));
            tab.feed(b"line\r\noutput\r\n");
        }
        app.tabs.push(tab);
        app.page(Page::Session);
        let mut ctx = Context::default();
        let mut image = Pixmap::new(1475, 960).unwrap();
        let mut frame = |app: &mut App| {
            ctx.render(&mut image, 1.25, |ui| app.view(ui));
        };
        frame(&mut app);
        let bar = app.bars.tracks[0];
        assert!(app.bars.press([bar.hit.cx(), bar.top + 4.]));
        app.bars.motion(0.);
        frame(&mut app);
        let screen = app.tabs[0].parser.screen();
        assert_eq!(screen.scrollback(), screen.scrollback_len());
        assert!(screen.scrollback() > 0);
        app.bars.motion(770.);
        app.bars.release();
        frame(&mut app);
        assert_eq!(app.tabs[0].parser.screen().scrollback(), 0);
        assert!(app.bars.drag.is_none());
        app.set_mode(Mode::Logs);
        frame(&mut app);
        assert_eq!(app.bars.tracks.len(), 2);
        let bar = app
            .bars
            .tracks
            .iter()
            .min_by_key(|b| b.hit.x as i32)
            .copied()
            .unwrap();
        let timeline = app.tabs[0].log.timeline_scroll;
        assert!(app.bars.press([bar.hit.cx(), bar.top + 5.]));
        app.bars.motion(0.);
        frame(&mut app);
        assert_eq!(app.tabs[0].log.read.top, Some(1));
        assert_eq!(app.tabs[0].log.timeline_scroll, timeline);
        app.bars.motion(800.);
        app.bars.release();
        frame(&mut app);
        assert!(app.tabs[0].log.read.top.is_none());
        assert!(!app.selecting);
    }

    #[test]
    fn sticky_command_can_be_folded_and_opened_again() {
        let mut app = App::new(Config::default(), None, None);
        let mut tab = Tab::new(Profile::local());
        tab.status = Status::Live;
        tab.log.command("seq 1 1000");
        for i in 0..80 {
            tab.log.record(i.to_string());
        }
        app.tabs.push(tab);
        app.page(Page::Session);
        app.set_mode(Mode::Logs);
        let mut ctx = Context::default();
        let mut image = Pixmap::new(1180, 768).unwrap();
        ctx.render(&mut image, 1., |ui| app.view(ui));
        for folded in [true, false] {
            for e in [Event::Move(398., 176.), Event::Down, Event::Up] {
                ctx.event(e);
            }
            for _ in 0..2 {
                ctx.render(&mut image, 1., |ui| app.view(ui));
            }
            assert_eq!(app.tabs[0].log.folded.contains(&1), folded);
            assert_eq!(app.bars.tracks.is_empty(), folded);
        }
    }
}
