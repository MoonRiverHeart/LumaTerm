use crate::{
    app::{App, Page},
    config::{Profile, Protocol},
    terminal::Status,
    widgets::*,
};
use luma_ui::{Text, Ui, mix};

#[derive(Default)]
pub struct Switcher {
    pub open: bool,
    query: String,
    selected: usize,
    first: usize,
    capacity: usize,
    prior: (&'static str, usize, bool),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Session(usize),
    Saved(usize),
    Local,
    New,
}
struct Choice {
    target: Target,
    title: String,
    description: String,
    tag: &'static str,
}

fn describe(p: &Profile) -> String {
    let endpoint = match p.protocol {
        Protocol::Local => "系统 Shell".into(),
        Protocol::Telnet => p.endpoint(),
        Protocol::Ssh => p.account(),
    };
    format!("{}   ·   {}   {}", p.protocol.label(), endpoint, p.group)
}
impl App {
    pub fn remember_draft(&mut self) {
        if self.page == Page::Session
            && self.preview.is_none()
            && let Some(tab) = self.tabs.get_mut(self.active)
        {
            tab.draft_cursor =
                (self.editor.focus == "draft").then_some((self.editor.caret, self.editor.all));
        }
    }
    pub fn switch_to(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.page == Page::Session && self.switcher.open {
            self.dismiss_switcher();
        }
        self.remember_draft();
        self.active = i;
        self.page(Page::Session);
        if let Some((caret, all)) = self.tabs[i].draft_cursor {
            self.editor.focus("draft");
            self.editor.caret = caret;
            self.editor.all = all;
        }
        self.tabs[i].unread = 0;
    }
    pub fn show_switcher(&mut self) {
        if self.switcher.open {
            self.dismiss_switcher();
            return;
        }
        self.switcher = Switcher {
            open: true,
            capacity: 6,
            prior: (self.editor.focus, self.editor.caret, self.editor.all),
            ..Default::default()
        };
        self.editor.focus("switch");
        self.selecting = false;
    }
    pub fn dismiss_switcher(&mut self) {
        let (id, caret, all) = self.switcher.prior;
        self.switcher.open = false;
        self.editor.focus(id);
        self.editor.caret = caret;
        self.editor.all = all;
    }
    fn choices_for_switcher(&self) -> Vec<Choice> {
        let query = self.switcher.query.trim().to_lowercase();
        let terms = query.split_whitespace().collect::<Vec<_>>();
        let mut rows = Vec::new();
        let mut add = |target, title: String, description: String, tag: &'static str| {
            let text = format!("{title} {description} {tag}").to_lowercase();
            if terms.iter().all(|q| text.contains(q)) {
                rows.push(Choice {
                    target,
                    title,
                    description,
                    tag,
                });
            }
        };
        for (i, t) in self.tabs.iter().enumerate() {
            let label = match t.status {
                Status::Closed(_) => "已断开",
                Status::Connecting => "连接中",
                Status::Verify(_) => "待确认",
                Status::Live if i == self.active && self.page == Page::Session => "当前",
                Status::Live => "会话",
            };
            add(
                Target::Session(i),
                t.title.clone(),
                describe(&t.profile),
                label,
            );
        }
        for (i, p) in self.config.connections.iter().enumerate() {
            add(Target::Saved(i), p.name.clone(), describe(p), "已保存");
        }
        add(
            Target::Local,
            "本地终端".into(),
            "打开新的系统 Shell".into(),
            "新建",
        );
        add(
            Target::New,
            "新建连接".into(),
            "SSH / SFTP 或 Telnet".into(),
            "新建",
        );
        rows
    }
    fn choose(&mut self, target: Target) {
        self.dismiss_switcher();
        match target {
            Target::Session(i) => self.switch_to(i),
            Target::Saved(i) => self.connect_profile(i),
            Target::Local => self.local(),
            Target::New => self.form(Profile::default(), None),
        }
    }
    pub fn switch_key(&mut self, key: &str) {
        match key {
            "\x1b" => self.dismiss_switcher(),
            "\r" => {
                if let Some(row) = self.choices_for_switcher().get(self.switcher.selected) {
                    self.choose(row.target);
                }
            }
            "\x1b[A" | "\x1b[B" | "\t" | "\x1b[Z" => {
                let n = self.choices_for_switcher().len();
                if n == 0 {
                    return;
                }
                let sw = &mut self.switcher;
                let back = matches!(key, "\x1b[A" | "\x1b[Z");
                sw.selected = (sw.selected + if back { n - 1 } else { 1 }) % n;
                reveal(&mut sw.first, sw.selected, sw.capacity);
            }
            _ => {
                self.editor.edit(&mut self.switcher.query, key);
                self.switcher.selected = 0;
                self.switcher.first = 0;
            }
        }
    }
    pub fn draw_switcher(&mut self, ui: &mut Ui, screen: R) {
        let t = ui.theme;
        let choices = self.tabs.len() + self.config.connections.len() + 2;
        let cap = (((screen.h - 205.) / 56.) as usize)
            .clamp(3, 8)
            .min(choices.max(3));
        let height = 153. + 56. * cap as f32;
        let width = (screen.w - 80.).min(608.);
        let rect = R::new(
            screen.cx() - width / 2.,
            (screen.h - height) * 0.39,
            width,
            height,
        );
        panel(ui, rect);
        let a = rect.inset(17.);
        bold(
            ui,
            R::new(a.x + 3., a.y, a.w - 42., 27.),
            "快速切换",
            17.,
            t.text,
        );
        if icon_btn(ui, R::new(a.right() - 28., a.y, 28., 28.), "close") {
            self.dismiss_switcher();
            return;
        }
        let rows = self.choices_for_switcher();
        let sw = &mut self.switcher;
        self.editor.field(
            ui,
            "switch",
            R::new(a.x, a.y + 39., a.w, 40.),
            &sw.query,
            "搜索会话、主机、用户名、分组或协议",
        );
        let list = R::new(a.x, a.y + 92., a.w, 56. * cap as f32);
        if sw.capacity != cap {
            sw.capacity = cap;
            reveal(&mut sw.first, sw.selected, cap);
        }
        scroll(ui, list, &mut sw.first, rows.len(), cap, self.editor.mouse);
        if rows.is_empty() {
            ui.paint.text(
                list,
                "没有匹配的会话或连接",
                Text::new(14., t.muted).center(),
            );
        }
        for (i, row) in rows.iter().enumerate().skip(sw.first).take(cap) {
            let b = R::new(
                list.x,
                list.y + (i - sw.first) as f32 * 56.,
                list.w - 7.,
                53.,
            );
            let active = sw.selected == i;
            if ui.clickable(b, |p, h, _| {
                if active || h {
                    p.rounded(
                        b,
                        8.,
                        if active {
                            mix(t.surface, t.accent, 0.14)
                        } else {
                            t.soft
                        },
                    );
                }
                let name = match row.target {
                    Target::Session(_) => "terminal",
                    Target::Saved(_) => "host",
                    _ => "plus",
                };
                icon(
                    p,
                    name,
                    b.x + 21.,
                    b.cy(),
                    if active { t.accent } else { t.muted },
                );
                p.text(
                    R::new(b.x + 45., b.y + 5., b.w - 135., 23.),
                    &row.title,
                    Text::new(14., t.text).bold(),
                );
                p.text(
                    R::new(b.x + 45., b.y + 27., b.w - 135., 20.),
                    &row.description,
                    Text::new(12., t.muted),
                );
                badge(
                    p,
                    R::new(b.right() - 72., b.cy() - 11., 61., 22.),
                    row.tag,
                    if active { t.accent } else { t.muted },
                    t.surface,
                );
            }) {
                self.choose(row.target);
                return;
            }
        }
        sub(
            ui,
            R::new(a.x + 4., a.bottom() - 19., a.w - 8., 24.),
            "↑ ↓ 选择      Enter 打开      Esc 返回",
        );
    }
}

pub fn reveal(first: &mut usize, index: usize, capacity: usize) {
    if index < *first {
        *first = index;
    } else if index >= *first + capacity {
        *first = (index + 1).saturating_sub(capacity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, terminal::Tab};
    #[test]
    fn keyboard_switch_preserves_each_session() {
        let mut app = App::new(Config::default(), None, None);
        app.tabs = vec![Tab::new(Profile::local()), Tab::new(Profile::local())];
        app.tabs[1].title = "测试 2".into();
        app.tabs[1].unread = 4;
        app.page(Page::Session);
        app.editor.focus("draft");
        app.key("unfinished").unwrap();
        app.key("\x1b[D").unwrap();
        app.show_switcher();
        app.key("2 测试").unwrap();
        app.key("\r").unwrap();
        assert_eq!(app.active, 1);
        assert_eq!(app.tabs[1].unread, 0);
        app.switch_to(0);
        assert_eq!(app.editor.focus, "draft");
        assert_eq!(app.tabs[0].draft, "unfinished");
        assert_eq!(app.editor.caret, 9);
        app.show_switcher();
        app.key("not found").unwrap();
        app.key("\r").unwrap();
        assert!(app.switcher.open);
        app.key("\x1b").unwrap();
        assert_eq!(app.editor.focus, "draft");
    }
    #[test]
    fn reveal_selected_outside_scrolled_sidebar() {
        let mut first = 3;
        reveal(&mut first, 9, 4);
        assert_eq!(first, 6);
        reveal(&mut first, 0, 4);
        assert_eq!(first, 0);
    }
}
