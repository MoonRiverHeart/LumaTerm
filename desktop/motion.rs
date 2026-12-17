// Animate the presentation, never the PTY dimensions or hit targets.
use crate::{
    app::{App, Page},
    terminal::Mode,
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
