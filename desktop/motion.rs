// Animate the presentation, never the PTY dimensions or hit targets.
use crate::{
    app::{App, Page},
    terminal::Mode,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(PartialEq, Eq, Clone, Copy)]
pub struct View {
    page: Page,
    session: Option<(usize, Mode, bool)>,
    archive: (bool, Option<i64>),
    switcher: bool,
    history: bool,
    variant: usize,
    modal: bool,
    sidebar: usize,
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
            archive: (
                self.archive.query.bucket.is_some(),
                self.archive.query.session,
            ),
            switcher: self.switcher.open,
            history: self.pin_history,
            variant: self.config.palette,
            modal: self.overlay(),
            sidebar: self.config.sidebar,
        }
    }
}

// Position keys keep transitions local when lists or toolbars change length.
#[derive(Default)]
struct Motion {
    enabled: bool,
    active: HashMap<[i32; 4], Tween>,
}
struct Tween {
    value: [f32; 2],
    time: Instant,
}
thread_local! { static MOTION:RefCell<Motion>=RefCell::default(); }
pub fn begin(enabled: bool) {
    MOTION.with_borrow_mut(|m| {
        m.enabled = enabled;
        m.active
            .retain(|_, v| enabled && v.time.elapsed() < Duration::from_secs(2));
    });
}
pub fn control(ui: &mut luma_ui::Ui, r: luma_ui::Rect, state: (bool, bool)) -> (f32, f32) {
    let goal = [state.0 as u8 as f32, state.1 as u8 as f32];
    MOTION.with_borrow_mut(|m| {
        if !m.enabled {
            return (goal[0], goal[1]);
        }
        let key = [r.x, r.y, r.w, r.h].map(|v| v.round() as i32);
        if !state.0 && !state.1 && !m.active.contains_key(&key) {
            return (0., 0.);
        }
        let now = Instant::now();
        let v = m.active.entry(key).or_insert(Tween {
            value: [0., 0.],
            time: now,
        });
        let dt = now.duration_since(v.time).as_secs_f32().clamp(0.001, 0.036);
        v.time = now;
        for (i, target) in goal.into_iter().enumerate() {
            let d = target - v.value[i];
            if d.abs() > 0.015 {
                v.value[i] += d * (1. - (-dt * if i == 0 { 27. } else { 50. }).exp());
                ui.request_redraw_after(Duration::from_millis(16));
            } else {
                v.value[i] = target;
            }
        }
        let [a, b] = v.value;
        if a == 0. && b == 0. {
            m.active.remove(&key);
        }
        (a, b)
    })
}
