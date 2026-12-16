use crate::{
    app::{App, Confirm},
    config::{Auth, Protocol},
    session::Secret,
    terminal::{Mode, Status, Tab, Terminal},
    widgets::*,
};
use luma_ui::Ui;

impl Tab {
    pub fn switch_lane(&mut self, id: u32) {
        if let Some(index) = self.others.iter().position(|p| p.lane == id) {
            std::mem::swap(&mut self.current, &mut self.others[index]);
            self.log.enter(self.current.lane);
            self.mode = Mode::Screen;
        }
    }
    pub fn close_lane(&mut self) {
        if let Some(previous) = self.others.pop() {
            self.current = previous;
            self.log.enter(self.current.lane);
            self.mode = Mode::Screen;
        }
    }
    pub fn any_live(&self) -> bool {
        self.others
            .iter()
            .chain([&self.current])
            .any(|lane| !matches!(lane.status, Status::Closed(_)))
    }
}
impl App {
    pub fn add_lane(&mut self, secret: Secret) {
        let tab = &mut self.tabs[self.active];
        let mut term = Terminal::new(
            tab.profile.clone(),
            tab.next_lane,
            self.config.long_scrollback,
        );
        tab.next_lane += 1;
        let known = self
            .config
            .fingerprints
            .get(&tab.profile.endpoint())
            .cloned();
        term.start(secret, known, self.wake.clone());
        let previous = std::mem::replace(&mut tab.current, term);
        tab.others.push(previous);
        tab.log.enter(tab.current.lane);
        tab.mode = Mode::Screen;
        self.editor.focus("");
        self.grid = R::default();
    }
    fn new_lane(&mut self) {
        let p = &self.tabs[self.active].profile;
        if p.protocol == Protocol::Ssh && p.auth != Auth::Agent && !p.remember {
            self.chrome.secret = Some(Secret::default());
            self.editor.focus("lane_secret");
        } else {
            self.add_lane(Secret::default());
        }
    }
    pub fn lane_bar(&mut self, ui: &mut Ui, r: R) {
        let tab = &self.tabs[self.active];
        let mut ids = tab
            .others
            .iter()
            .map(|p| p.lane)
            .chain([tab.current.lane])
            .collect::<Vec<_>>();
        ids.sort_unstable();
        let w = ((r.w - 94.) / ids.len() as f32).min(116.);
        for (i, &id) in ids.iter().enumerate() {
            let label = if w >= 78. {
                format!("终端 {id}")
            } else {
                id.to_string()
            };
            if button(
                ui,
                R::new(r.x + i as f32 * w, r.y, w - 4., 31.),
                &label,
                if id == tab.lane { 4 } else { 2 },
            ) {
                self.tabs[self.active].switch_lane(id);
                self.editor.focus("");
                self.grid = R::default();
                return;
            }
        }
        let x = r.x + ids.len() as f32 * w + 2.;
        if ids.len() < 12 && icon_btn(ui, R::new(x, r.y, 34., 31.), "plus") {
            self.new_lane();
            return;
        }
        if ids.len() > 1 && icon_btn(ui, R::new(x + 39., r.y, 34., 31.), "close") {
            self.confirm = Some(Confirm::CloseLane)
        }
    }
    pub fn lane_prompt(&mut self, ui: &mut Ui, b: R) {
        let a = R::new(b.cx() - 205., b.cy() - 92., 410., 184.);
        panel(ui, a);
        bold(
            ui,
            R::new(a.x + 24., a.y + 16., 360., 30.),
            "新终端 · SSH 认证",
            17.,
            ui.theme.text,
        );
        self.editor.field(
            ui,
            "lane_secret",
            R::new(a.x + 24., a.y + 58., 362., 40.),
            self.chrome.secret.as_deref().unwrap(),
            "密码或私钥口令",
        );
        if btn(
            ui,
            R::new(a.right() - 202., a.bottom() - 61., 84., 38.),
            "取消",
        ) {
            self.chrome.secret = None;
            self.editor.focus("");
        } else if primary(
            ui,
            R::new(a.right() - 110., a.bottom() - 61., 86., 38.),
            "连接",
        ) {
            let secret = self.chrome.secret.take().unwrap();
            self.add_lane(secret);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Profile;
    #[test]
    fn concurrent_shells_keep_separate_echo_and_share_one_log() {
        let mut t = Tab::new(Profile::local());
        t.others.push(Terminal::new(Profile::local(), 2, false));
        t.log.command("first");
        t.switch_lane(2);
        t.log.command("second");
        t.feed(b"$ second\r\nB\r\n");
        t.switch_lane(1);
        t.feed(b"$ first\r\nA\r\n");
        assert_eq!(t.log.rows.len(), 4);
        assert_eq!((t.log.rows[2].lane, t.log.rows[2].unit), (2, 2));
        assert_eq!((t.log.rows[3].lane, t.log.rows[3].unit), (1, 1));
        t.close_lane();
        assert_eq!(t.lane, 2);
        assert_eq!(t.log.rows.len(), 4);
    }
}
