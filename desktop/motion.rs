// Animate the presentation, never the PTY dimensions or hit targets.
use crate::{
    app::{App, Page},
    terminal::Mode,
};
use std::time::{Duration, Instant};

#[derive(PartialEq, Eq, Clone, Copy)]
pub struct View {
    page: Page,
    session: Option<(usize, Mode, bool)>,
    archive: Option<i64>,
    preview: bool,
    switcher: bool,
    history: bool,
    light: bool,
}
impl App {
    pub fn view_id(&self) -> View {
        View {
            page: self.page,
            session: self
                .tabs
                .get(self.active)
                .filter(|_| self.page == Page::Session)
                .map(|t| (self.active, t.mode, t.mode == Mode::Logs && t.log.timeline)),
            archive: self.archive.query.session,
            preview: self.preview.is_some(),
            switcher: self.switcher.open,
            history: self.pin_history,
            light: self.config.light,
        }
    }
}

#[derive(Default)]
pub struct Transition {
    last: Option<View>,
    start: Option<Instant>,
}
impl Transition {
    pub fn amount(&mut self, app: &App) -> u32 {
        let next = app.view_id();
        if self.last.replace(next).is_some_and(|v| v != next) {
            self.start = Some(Instant::now());
        }
        if !app.config.animations {
            self.start = None;
        }
        let Some(start) = self.start else {
            return 0;
        };
        let t = start.elapsed().as_secs_f32() / Duration::from_millis(145).as_secs_f32();
        if t >= 1. {
            self.start = None;
            return 0;
        }
        (104. * (1. - t).powi(2)).round() as u32
    }
}
pub fn fade(rgb: u32, base: u32, amount: u32) -> u32 {
    let rb = ((rgb & 0xff00ff) * (256 - amount) + (base & 0xff00ff) * amount) >> 8;
    let g = ((rgb & 0xff00) * (256 - amount) + (base & 0xff00) * amount) >> 8;
    rb & 0xff00ff | g & 0xff00
}
