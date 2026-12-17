use crate::{
    config::{self, Auth, Config, Entry, Profile, Protocol},
    session::Secret,
    terminal::{Mode, Status, Tab},
    widgets::{Editor, R, copy},
};
use anyhow::{Context, Result, ensure};
use std::{path::PathBuf, time::Instant};
use winit::event_loop::EventLoopProxy;

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Page {
    Home,
    Form,
    Session,
    Commands,
    History,
    Staging,
    Recordings,
    Settings,
}
#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Confirm {
    Close(usize),
    CloseLane,
    Clean(bool),
    Delete(usize),
    Clear,
    Quit,
    Forget,
    ForgetKey(usize),
    RemoveArchive(i64),
    Import,
}
#[derive(Default)]
pub struct Form {
    pub profile: Profile,
    pub secret: Secret,
    pub port: String,
    pub index: Option<usize>,
}
pub struct App {
    pub chrome: crate::chrome::Chrome,
    pub switcher: crate::switcher::Switcher,
    pub sidebar_capacity: usize,
    pub reveal_tab: bool,
    pub mono: crate::symbols::Mono,
    pub keywords: crate::rich::Keywords,
    pub keyword_style: usize,
    pub picker: Option<crate::colors::Picker>,
    pub config: Config,
    pub path: Option<PathBuf>,
    pub wake: Option<EventLoopProxy<()>>,
    pub tabs: Vec<Tab>,
    pub archive: crate::archive::Archive,
    pub active: usize,
    pub page: Page,
    pub editor: Editor,
    pub form: Form,
    pub query: String,
    pub scroll: usize,
    pub tab_scroll: usize,
    pub template: Entry,
    pub edit_template: Option<usize>,
    pub show_template: bool,
    pub toast: Option<(String, Instant)>,
    pub confirm: Option<Confirm>,
    pub quit: bool,
    pub grid: R,
    pub bars: luma_ui::Scrollbars,
    pub selecting: bool,
    pub detail: Option<usize>,
    pub detail_scroll: usize,
    pub pin_history: bool,
    pub history_scroll: usize,
    pub history_query: String,
    pub dirty: bool,
}

impl App {
    pub fn new(config: Config, path: Option<PathBuf>, wake: Option<EventLoopProxy<()>>) -> Self {
        Self {
            chrome: Default::default(),
            switcher: Default::default(),
            sidebar_capacity: 0,
            reveal_tab: false,
            archive: path
                .as_ref()
                .map(|p| {
                    crate::archive::Archive::open(
                        p.with_file_name("sessions.sqlite3"),
                        wake.clone(),
                        &config.connections,
                    )
                })
                .unwrap_or_default(),
            mono: Default::default(),
            keywords: crate::rich::Keywords::new(&config.log_keywords),
            keyword_style: 0,
            picker: None,
            config,
            path,
            wake,
            tabs: vec![],
            active: 0,
            page: Page::Home,
            editor: Editor::default(),
            form: Form::default(),
            query: String::new(),
            scroll: 0,
            tab_scroll: 0,
            template: Entry::default(),
            edit_template: None,
            show_template: false,
            toast: None,
            confirm: None,
            quit: false,
            grid: R::default(),
            bars: Default::default(),
            selecting: false,
            detail: None,
            detail_scroll: 0,
            pin_history: false,
            history_scroll: 0,
            history_query: String::new(),
            dirty: false,
        }
    }
    pub fn load(wake: EventLoopProxy<()>) -> Self {
        let result = config::path().and_then(|path| Ok((Config::load(&path)?, path)));
        match result {
            Ok((cfg, path)) => Self::new(cfg, Some(path), Some(wake)),
            Err(e) => {
                let mut app = Self::new(Config::default(), None, Some(wake));
                app.notice(format!("配置读取失败，已暂停自动保存 · {e}"));
                app
            }
        }
    }
    pub fn notice(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }
    pub fn check(&mut self, r: Result<()>) {
        if let Err(e) = r {
            self.notice(format!("{e:#}"));
        }
    }
    pub fn save(&mut self) {
        self.dirty = true;
    }
    pub fn flush(&mut self) {
        if std::mem::take(&mut self.dirty)
            && let Some(path) = &self.path
            && let Err(e) = self.config.save(path, false)
        {
            self.notice(format!("未保存 · {e}"));
        }
    }
    pub fn poll(&mut self) {
        if let Some(message) = self.archive.poll() {
            self.notice(message);
        }
        let can_focus =
            self.page == Page::Session && !self.overlay() && self.editor.focus.is_empty();
        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            let prompted = tab.retry_input.is_some();
            let update = tab.poll();
            if !prompted && tab.retry_input.is_some() && idx == self.active && can_focus {
                self.editor.focus("retry_secret");
            }
            if self.page == Page::Session && idx == self.active && !self.switcher.open {
                tab.unread = 0;
            }
            if let Some(msg) = update {
                self.toast = Some((msg, Instant::now()));
            }
            for term in tab.others.iter_mut().chain([&mut tab.current]) {
                if let Some(exit) = term.parser.callbacks_mut().exit.take()
                    && let Some((time, at)) = term.running.take()
                    && let Some(entry) = self.config.history.iter_mut().find(|e| {
                        e.time == time && e.host == term.profile.name && e.exit_code.is_none()
                    })
                {
                    entry.exit_code = Some(exit);
                    entry.duration = format!("{:.2}s", at.elapsed().as_secs_f64());
                    self.dirty = true;
                }
            }
        }
    }
    pub fn page(&mut self, page: Page) {
        self.bars.cancel();
        self.picker = None;
        if page != Page::Session {
            self.remember_draft();
        }
        for t in &mut self.tabs {
            t.log.hover.clear();
            t.log.peek = None;
        }
        self.chrome.levels = false;
        self.reveal_tab = page == Page::Session;
        self.page = page;
        self.editor.focus("");
        self.query.clear();
        self.scroll = 0;
        self.detail = None;
        self.show_template = false;
        self.grid = R::default();
        self.selecting = false;
        self.confirm = None;
        if page != Page::Form {
            self.form = Form::default();
        }
    }
    pub fn form(&mut self, p: Profile, index: Option<usize>) {
        self.page(Page::Form);
        let port = if p.port == 0 {
            p.protocol.port()
        } else {
            p.port
        };
        self.form = Form {
            profile: p,
            index,
            port: port.to_string(),
            ..Form::default()
        };
        self.editor.focus(
            if index.is_some()
                && self.form.profile.protocol == Protocol::Ssh
                && self.form.profile.auth != Auth::Agent
            {
                "secret"
            } else {
                "host"
            },
        );
    }
    pub fn submit(&mut self, open: bool) -> Result<()> {
        let mut p = self.form.profile.clone();
        p.port = if self.form.port.trim().is_empty() {
            0
        } else {
            self.form
                .port
                .trim()
                .parse()
                .context("端口应为 0 到 65535 的整数")?
        };
        p.normalize()?;
        if p.remember && self.form.secret.is_empty() {
            ensure!(
                self.form.index.is_some_and(|i| {
                    let saved = &self.config.connections[i];
                    saved.remember && saved.account() == p.account()
                }),
                "请填写要记住的密码"
            );
        }
        if !open && p.remember && !self.form.secret.is_empty() {
            p.keyring()?
                .set_password(&self.form.secret)
                .context("无法保存到系统钥匙串")?;
        }
        if let Some(index) = self.form.index {
            let old = &self.config.connections[index];
            if old.remember && (!p.remember || old.account() != p.account()) {
                forget(old)?;
            }
            self.config.connections[index] = p.clone();
        } else {
            self.config.connections.push(p.clone());
        }
        self.save();
        if open {
            let secret = std::mem::take(&mut self.form.secret);
            self.open(p, secret);
        } else {
            self.page(Page::Home);
        }
        Ok(())
    }
    pub fn connect_profile(&mut self, index: usize) {
        let p = self.config.connections[index].clone();
        if p.protocol == Protocol::Ssh && p.auth != Auth::Agent && !p.remember {
            self.form(p, Some(index));
        } else {
            self.open(p, Secret::default());
        }
    }
    fn open(&mut self, p: Profile, secret: Secret) {
        self.remember_draft();
        let mut tab = Tab::with_history(p, self.config.long_scrollback);
        let mut ordinal = 1;
        while self.tabs.iter().any(|t| t.title == tab.title) {
            ordinal += 1;
            tab.title = format!("{} · {ordinal}", tab.profile.name);
        }
        let fp = self
            .config
            .fingerprints
            .get(&tab.profile.endpoint())
            .cloned();
        tab.start(secret, fp, self.wake.clone());
        if self.config.record_output {
            tab.log.recording = self.archive.record_profile(&tab.title, &tab.profile);
        }
        self.active = self.tabs.len();
        self.tabs.push(tab);
        self.tab_scroll = self.active.saturating_sub(4);
        self.page(Page::Session);
    }
    pub fn local(&mut self) {
        self.open(Profile::local(), Secret::default());
    }

    pub fn reconnect(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if !matches!(tab.status, Status::Closed(_)) {
            return;
        }
        // A profile may have been deleted or "remember password" disabled
        // while this tab was open. Do not repopulate a forgotten keyring entry.
        if tab.profile.remember
            && !self.config.connections.iter().any(|p| {
                p.remember && p.protocol == Protocol::Ssh && p.account() == tab.profile.account()
            })
        {
            tab.profile.remember = false;
        }
        let known = self
            .config
            .fingerprints
            .get(&tab.profile.endpoint())
            .cloned();
        tab.current.reconnect(known, self.wake.clone());
        self.bars.cancel();
        self.grid = R::default();
        self.selecting = false;
        self.editor.focus(if tab.retry_input.is_some() {
            "retry_secret"
        } else {
            ""
        });
    }

    fn clear_credentials(&mut self, endpoint: Option<&str>) {
        for tab in &mut self.tabs {
            for term in tab.others.iter_mut().chain([&mut tab.current]) {
                if endpoint.is_none_or(|e| e == term.profile.endpoint()) {
                    term.clear_credentials();
                }
            }
        }
    }

    pub fn close(&mut self, i: usize) {
        self.tabs.remove(i);
        self.reveal_tab = true;
        if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        if self.page == Page::Session && self.tabs.is_empty() {
            self.page(Page::Home);
        }
        self.editor.focus("");
    }
    pub fn confirm(&mut self, action: Confirm) -> Result<()> {
        self.confirm = None;
        match action {
            Confirm::Quit => self.quit = true,
            Confirm::RemoveArchive(id) => {
                ensure!(
                    !self
                        .tabs
                        .iter()
                        .any(|t| t.log.recording.as_ref().is_some_and(|r| r.id == id)),
                    "请先关闭该会话"
                );
                self.archive.remove(id);
            }
            Confirm::Close(i) => self.close(i),
            Confirm::CloseLane => {
                self.tabs[self.active].close_lane();
                self.editor.focus("");
            }
            Confirm::Clean(all) => {
                let keep = self
                    .tabs
                    .iter()
                    .filter_map(|t| t.log.recording.as_ref().map(|r| r.id))
                    .collect();
                self.archive.clean(keep, all);
            }
            Confirm::Delete(i) => {
                let p = &self.config.connections[i];
                if p.remember {
                    forget(p)?;
                }
                let endpoint = p.endpoint();
                self.clear_credentials(Some(&endpoint));
                self.config.connections.remove(i);
                self.page(Page::Home);
            }
            Confirm::Clear => match self.page {
                Page::History => self.config.history.retain(|v| v.pinned),
                Page::Staging => self.config.staging.clear(),
                _ => {}
            },
            Confirm::Forget => {
                self.clear_credentials(None);
                for p in &mut self.config.connections {
                    if p.remember {
                        forget(p)?;
                        p.remember = false;
                    }
                }
            }
            Confirm::ForgetKey(i) => {
                let endpoint = self.config.connections[i].endpoint();
                self.clear_credentials(Some(&endpoint));
                self.config.fingerprints.remove(&endpoint);
            }
            Confirm::Import => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file()
                {
                    let bytes = std::fs::read(path)?;
                    let mut next = Config {
                        fingerprints: self.config.fingerprints.clone(),
                        ..Config::default()
                    };
                    next.import(&bytes)?;
                    for p in self.config.connections.iter().filter(|p| p.remember) {
                        forget(p)?;
                    }
                    // Output recording is a local privacy choice; importing an
                    // unrelated workspace must not silently turn it on or off.
                    next.record_output = self.config.record_output;
                    next.restore_sessions = self.config.restore_sessions;
                    // Imported endpoints must never opt into a future connection.
                    next.reconnect_remote = false;
                    next.wallpaper = self.config.wallpaper.clone();
                    self.keywords = crate::rich::Keywords::new(&next.log_keywords);
                    self.clear_credentials(None);
                    self.config = next;
                    self.keyword_style = 0;
                    self.page(Page::Home);
                    self.notice("已导入个人配置");
                }
            }
        }
        self.save();
        Ok(())
    }
    pub fn execute(&mut self, cmd: &str) -> Result<()> {
        let entry = self
            .tabs
            .get_mut(self.active)
            .context("请先打开终端")?
            .execute(cmd)?;
        if self.config.history_enabled && !cmd.starts_with(' ') {
            self.config.history.insert(0, entry);
            self.config.history.truncate(2000);
            self.save();
        }
        self.editor.focus("draft");
        Ok(())
    }
    pub fn choices(&self) -> Vec<String> {
        let tab = &self.tabs[self.active];
        let q = tab
            .draft_backup
            .as_ref()
            .unwrap_or(&tab.draft)
            .to_lowercase();
        let mut seen = std::collections::HashSet::new();
        self.config
            .history
            .iter()
            .chain(&self.config.commands)
            .filter(|e| e.command.to_lowercase().contains(&q) || e.name.to_lowercase().contains(&q))
            .filter(|e| seen.insert(&e.command))
            .take(200)
            .map(|e| e.command.clone())
            .collect()
    }
    pub fn template_save(&mut self) -> Result<()> {
        ensure!(!self.template.command.trim().is_empty(), "请输入命令");
        if self.template.name.trim().is_empty() {
            self.template.name = crate::command::preview(&self.template.command).into_owned();
        }
        let item = std::mem::take(&mut self.template);
        if let Some(i) = self.edit_template.take() {
            self.config.commands[i] = item;
        } else {
            self.config.commands.insert(0, item);
        }
        self.show_template = false;
        self.editor.focus("");
        self.save();
        Ok(())
    }
    pub fn set_mode(&mut self, mode: Mode) {
        self.bars.cancel();
        let tab = &mut self.tabs[self.active];
        tab.log.hover.clear();
        tab.log.peek = None;
        tab.mode = mode;
        tab.log.expanded = false;
        self.editor.focus("");
        self.grid = R::default();
        if mode == Mode::Files && !tab.files.started {
            tab.files.started = true;
            let remote = if tab.profile.remote_path.is_empty() {
                ".".into()
            } else {
                tab.profile.remote_path.clone().into()
            };
            tab.files.panes[0].path = config::home();
            tab.files.panes[1].path = remote;
            for i in 0..2 {
                let _ = tab.current.request(crate::files::Request::List(
                    i == 1,
                    tab.current.files.panes[i].path.clone(),
                ));
            }
        }
    }
    pub fn copy(&mut self, s: String) {
        match copy(&mut self.editor.clipboard, s) {
            Ok(_) => self.notice("已复制"),
            Err(e) => self.notice(e.to_string()),
        }
    }
    pub fn paste(&mut self) -> Result<()> {
        if self.editor.clipboard.is_none() {
            self.editor.clipboard = Some(arboard::Clipboard::new()?);
        }
        let s = self.editor.clipboard.as_mut().unwrap().get_text()?;
        if self.editing_command() {
            // Treat even a single CR or Tab as text, never a key binding.
            return self.edit_command(&s, true);
        }
        if self.raw() {
            ensure!(s.len() <= 1024 * 1024, "剪贴板文本超过 1 MiB");
            let tab = &mut self.tabs[self.active];
            ensure!(!s.contains(['\x1b', '\0']), "已拦截包含控制序列的粘贴");
            if tab.parser.screen().bracketed_paste() {
                tab.interact(tab.current.encode(&format!("\x1b[200~{s}\x1b[201~")))?;
            } else {
                ensure!(!s.contains(['\r', '\n']), "当前终端不支持安全的多行粘贴");
                tab.interact(tab.current.encode(&s))?;
            }
        } else if self.editor.focus == "log_keywords" {
            self.key(&s.replace(['\r', '\n', '\t'], ","))?;
        } else {
            self.key(&s.replace(['\r', '\n', '\t'], " "))?;
        }
        Ok(())
    }
    pub fn raw(&self) -> bool {
        self.page == Page::Session
            && !self.overlay()
            && !self.chrome.welcome
            && self.chrome.splash.is_none()
            && !self.switcher.open
            && self.editor.focus.is_empty()
            && self.tabs[self.active].mode == Mode::Screen
            && self.tabs[self.active].status == Status::Live
    }
    pub fn key(&mut self, key: &str) -> Result<()> {
        if self.confirm.is_some() {
            if key == "\x1b" {
                self.confirm = None;
            }
            return Ok(());
        }
        if self.chrome.inspect.is_some() {
            return Ok(());
        }
        if self.chrome.splash.take().is_some() {
            return Ok(());
        }
        if self.chrome.welcome {
            if matches!(key, "\r" | "\x1b") {
                self.config.guided = true;
                self.chrome.welcome = false;
                self.save();
            }
            return Ok(());
        }
        if self.chrome.help.is_some() {
            if key == "\x1b" {
                self.chrome.help = None;
            }
            return Ok(());
        }
        if self.chrome.secret.is_some() {
            match key {
                "\x1b" => {
                    self.chrome.secret = None;
                    self.editor.focus("");
                }
                "\r" => {
                    let s = self.chrome.secret.take().unwrap();
                    self.add_lane(s);
                }
                _ => self.editor.edit(self.chrome.secret.as_mut().unwrap(), key),
            }
            return Ok(());
        }
        if self.chrome.marker.is_some() {
            match key {
                "\x1b" => {
                    self.chrome.marker = None;
                    self.editor.focus("");
                }
                "\r" => self.save_marker(false),
                _ => self
                    .editor
                    .edit(&mut self.chrome.marker.as_mut().unwrap().2, key),
            }
            return Ok(());
        }
        if self.switcher.open {
            self.switch_key(key);
            return Ok(());
        }
        if self.page == Page::Session && self.editor.focus == "retry_secret" {
            match key {
                "\x1b" => {
                    self.tabs[self.active].retry_input = None;
                    self.editor.focus("");
                }
                "\r" => self.reconnect(),
                _ => {
                    if let Some(secret) = &mut self.tabs[self.active].retry_input {
                        self.editor.edit(secret, key);
                    }
                }
            }
            return Ok(());
        }
        if self.page == Page::Session && self.tabs[self.active].log.expanded {
            if key == "\x1b" {
                self.tabs[self.active].log.expanded = false;
            }
            return Ok(());
        }
        if self.raw() {
            let t = &mut self.tabs[self.active];
            let mut bytes = t.encode(key);
            if t.parser.screen().application_cursor()
                && matches!(
                    key,
                    "\x1b[A" | "\x1b[B" | "\x1b[C" | "\x1b[D" | "\x1b[H" | "\x1b[F"
                )
            {
                bytes[1] = b'O';
            }
            return t.interact(bytes);
        }
        if self.page == Page::Session
            && self.tabs[self.active].mode == Mode::Logs
            && self.editor.focus.is_empty()
        {
            let log = &mut self.tabs[self.active].log;
            if key == "\x1b" && (log.more || self.chrome.levels) {
                log.more = false;
                self.chrome.levels = false;
                return Ok(());
            }
            if log.navigate(key) {
                return Ok(());
            }
            if key == "\x1b" && log.peek.take().is_some() {
                return Ok(());
            }
        }
        if key == "\x1b" {
            if self.picker.take().is_some() {
                self.editor.focus("");
                return Ok(());
            }
            if self.page == Page::Recordings && self.archive.actions {
                self.archive.actions = false;
            } else if self.page == Page::Recordings && self.archive.detail.is_some() {
                self.archive.detail = None;
            } else if self.page == Page::Recordings
                && (self.archive.query.session.is_some() || self.archive.query.bucket.is_some())
                && self.editor.focus.is_empty()
            {
                self.archive.up();
            } else if self.show_template {
                self.show_template = false;
            } else if self.detail.is_some() {
                self.detail = None;
            } else if self.page == Page::Form {
                self.page(Page::Home);
            } else if self.editor.focus.is_empty() && self.page == Page::Session {
                self.set_mode(Mode::Screen);
            }
            self.editor.focus("");
            return Ok(());
        }
        let id = self.editor.focus;
        if id == "draft"
            && matches!(key, "\x1b[A" | "\x1b[B" | "\t")
            && (self.tabs[self.active].suggest.is_some()
                || !self.editor.command.multiline(&self.tabs[self.active].draft))
        {
            let mut items = self.choices();
            if items.is_empty() && key != "\t" {
                items = self
                    .config
                    .history
                    .iter()
                    .take(200)
                    .map(|e| e.command.clone())
                    .collect();
            }
            let tab = &mut self.tabs[self.active];
            if !items.is_empty() {
                let next = if key == "\x1b[B" {
                    tab.suggest
                        .and_then(|i| i.checked_sub(1))
                        .map(|i| i.min(items.len() - 1))
                } else if key == "\t" {
                    Some(tab.suggest.unwrap_or(0).min(items.len() - 1))
                } else {
                    Some(tab.suggest.map_or(0, |i| (i + 1).min(items.len() - 1)))
                };
                if let Some(index) = next {
                    tab.current
                        .draft_backup
                        .get_or_insert_with(|| tab.current.draft.clone());
                    tab.draft = items[index].clone();
                } else if let Some(old) = tab.draft_backup.take() {
                    tab.draft = old;
                }
                tab.suggest = next;
                if key == "\t" {
                    tab.suggest = None;
                    tab.draft_backup = None;
                }
                self.editor.focus("draft");
            }
            return Ok(());
        }
        if self.editing_command() && key != "\r" && key != "\x1b[Z" {
            return self.edit_command(key, false);
        }
        if matches!(key, "\t" | "\x1b[Z") {
            self.editor.cycle(key != "\t");
            return Ok(());
        }
        if key == "\r" {
            match (self.page, id) {
                (Page::Recordings, "record_query" | "from_time" | "to_time") => {
                    self.archive.query.start = None;
                    self.archive.reload();
                }
                (Page::Form, _) => self.submit(true)?,
                (Page::Session, "filter") => self.tabs[self.active].log.find_next(false),
                (Page::Session, "draft") => self.execute(&self.tabs[self.active].draft.clone())?,
                (Page::Commands, _) if self.show_template => self.template_save()?,
                _ => self.editor.focus(""),
            }
            return Ok(());
        }
        let p = &mut self.form.profile;
        let target = match id {
            "name" => &mut p.name,
            "host" => &mut p.host,
            "port" => &mut self.form.port,
            "user" => &mut p.username,
            "secret" => &mut *self.form.secret,
            "key" => &mut p.key_path,
            "group" => &mut p.group,
            "remote" => &mut p.remote_path,
            "record_query" => &mut self.archive.search,
            "from_time" => &mut self.archive.from,
            "to_time" => &mut self.archive.to,
            "query" => {
                self.scroll = 0;
                &mut self.query
            }
            "title" => &mut self.template.name,
            "category" => &mut self.template.group,
            "hex" => {
                let Some(picker) = &mut self.picker else {
                    return Ok(());
                };
                self.editor.edit(&mut picker.hex, key);
                picker.hex.truncate(picker.hex.floor_char_boundary(16));
                picker.edit();
                return Ok(());
            }
            "log_keywords" => &mut self.config.log_keywords[self.keyword_style],
            "pin" => {
                self.history_scroll = 0;
                &mut self.history_query
            }
            "filter" => {
                let log = &mut self.tabs[self.active].log;
                log.change_filter();
                &mut log.query
            }
            "left" | "right" => {
                let pane = &mut self.tabs[self.active].files.panes[(id == "right") as usize];
                pane.scroll = 0;
                &mut pane.query
            }
            _ => return Ok(()),
        };
        self.editor.edit(target, key);
        if self.page == Page::Settings && id == "log_keywords" {
            self.keywords = crate::rich::Keywords::new(&self.config.log_keywords);
            self.save();
        }
        Ok(())
    }
}
fn forget(p: &Profile) -> Result<()> {
    match p.keyring()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luma_ui::{Context, Event, Pixmap};
    #[test]
    fn frame_covers_every_edge_at_fractional_scale_and_changes_on_blur() {
        let mut app = App::new(Config::default(), None, None);
        let mut ui = Context::default();
        for scale in [1., 1.25, 2.] {
            let width = (920. * scale) as u32;
            let height = (690. * scale) as u32;
            let mut image = Pixmap::new(width, height).unwrap();
            app.chrome.inactive = false;
            ui.render(&mut image, scale, |ui| app.view(ui));
            let edge = image.pixel(0, 10).unwrap();
            assert_ne!(image.pixel(6, 10), Some(edge));
            for (x, y) in [(width - 1, 50), (100, 0), (50, height - 1)] {
                assert_eq!(image.pixel(x, y), Some(edge));
            }
            app.chrome.inactive = true;
            ui.render(&mut image, scale, |ui| app.view(ui));
            assert_ne!(image.pixel(0, 10), Some(edge));
        }
    }

    #[test]
    fn navigation_and_ime_on_native_form() {
        let mut app = App::new(Config::default(), None, None);
        let mut ui = Context::default();
        let mut image = Pixmap::new(1180, 768).unwrap();
        ui.render(&mut image, 1., |ui| app.view(ui));
        for e in [Event::Move(390., 169.), Event::Down, Event::Up] {
            ui.event(e);
        }
        for _ in 0..2 {
            ui.render(&mut image, 1., |ui| app.view(ui));
        }
        assert!(app.page == Page::Form);
        assert_eq!(app.editor.focus, "host");
        app.key("example.org").unwrap();
        app.key("\t").unwrap();
        app.key("\t").unwrap();
        app.key("测试").unwrap();
        app.key("\x1b[D").unwrap();
        app.key("界").unwrap();
        assert_eq!(app.form.profile.name, "测界试");
        app.form.profile.username = "test".into();
        app.key("\t").unwrap();
        app.editor.focus("secret");
        app.key("testSecret").unwrap();
        app.submit(false).unwrap();
        let saved = serde_json::to_string(&app.config).unwrap();
        assert!(saved.contains("example.org") && !saved.contains("testSecret"));
    }
    #[test]
    fn history_recalls_then_restores_draft_and_tabs_are_independent() {
        let mut app = App::new(Config::default(), None, None);
        app.tabs = vec![Tab::new(Profile::local()), Tab::new(Profile::local())];
        app.page(Page::Session);
        app.editor.focus("draft");
        app.config.history.push(Entry {
            command: "echo first".into(),
            ..Entry::default()
        });
        app.key("fir").unwrap();
        app.key("\x1b[A").unwrap();
        assert_eq!(app.tabs[0].draft, "echo first");
        app.key("\x1b[B").unwrap();
        assert_eq!(app.tabs[0].draft, "fir");
        assert!(app.tabs[1].draft.is_empty());
        app.close(0);
        app.close(0);
        assert!(app.page == Page::Home);
    }
}
