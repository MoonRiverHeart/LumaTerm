#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]
mod ai;
mod app;
mod archive;
mod config;
mod files;
mod library;
mod mono;
mod motion;
mod reading;
mod recordings;
mod session;
mod switcher;
mod telnet;
mod terminal;
mod timeline;
mod views;
mod widgets;
mod workspace;

use app::{App, Confirm, Page};
use luma_ui::{Context, Event, Pixmap};
use softbuffer::Surface;
use std::{num::NonZeroU32, rc::Rc, time::Instant};
use terminal::{Mode, Status};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize},
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, ModifiersState, NamedKey},
    window::{Window, WindowId},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Display {
    win: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    pix: Option<Pixmap>,
    ime: bool,
}
struct Desktop {
    app: App,
    display: Option<Display>,
    ui: Context,
    mods: ModifiersState,
    err: Option<Box<dyn std::error::Error>>,
    transition: motion::Transition,
}

fn main() -> Result<()> {
    let events = EventLoop::<()>::with_user_event().build()?;
    let mut app = App::load(events.create_proxy());
    if std::env::args().any(|s| s == "--local") {
        app.local();
    }
    let mut desktop = Desktop {
        app,
        display: None,
        ui: Context::default(),
        mods: ModifiersState::empty(),
        err: None,
        transition: Default::default(),
    };
    events.run_app(&mut desktop)?;
    desktop.app.flush();
    desktop.err.map_or(Ok(()), Err)
}
impl Desktop {
    fn frame(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let display = self.display.as_mut().unwrap();
        let w = &display.win;
        let size = w.inner_size();
        let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return Ok(());
        };
        if u64::from(size.width) * u64::from(size.height) > 128 * 1024 * 1024 {
            return Err("窗口像素数过大".into());
        }
        if display
            .pix
            .as_ref()
            .is_none_or(|p| p.width() != size.width || p.height() != size.height)
        {
            display.surface.resize(width, height)?;
            display.pix = Some(Pixmap::new(size.width, size.height).ok_or("窗口尺寸无效")?);
        }
        let pix = display.pix.as_mut().unwrap();
        let previous = self.app.view_id();
        let mut again = self
            .ui
            .render(pix, w.scale_factor() as f32, |ui| self.app.view(ui));
        if self.app.view_id() != previous {
            again |= self
                .ui
                .render(pix, w.scale_factor() as f32, |ui| self.app.view(ui));
        }
        let fade = self.transition.amount(&self.app);
        let base = widgets::palette(self.app.config.light).background;
        let mut frame = display.surface.buffer_mut()?;
        for (dst, p) in frame.iter_mut().zip(pix.pixels()) {
            let rgb = u32::from_be_bytes([0, p.red(), p.green(), p.blue()]);
            *dst = if fade == 0 {
                rgb
            } else {
                motion::fade(rgb, base, fade)
            };
        }
        w.pre_present_notify();
        frame.present()?;
        let ime = self.app.raw() || !self.app.editor.focus.is_empty();
        if display.ime != ime {
            w.set_ime_allowed(ime);
            display.ime = ime;
        }
        if ime {
            let r = self.app.editor.ime_pos;
            w.set_ime_cursor_area(LogicalPosition::new(r.x, r.y), LogicalSize::new(r.w, r.h));
        }
        if self.app.quit {
            events.exit();
        }
        if again {
            w.request_redraw();
        }
        let timer = self
            .ui
            .redraw_after()
            .into_iter()
            .chain((fade > 0).then_some(std::time::Duration::from_millis(16)))
            .min();
        events.set_control_flow(
            timer
                .map(|d| ControlFlow::WaitUntil(Instant::now() + d))
                .unwrap_or(ControlFlow::Wait),
        );
        Ok(())
    }
    fn key(&mut self, key: &Key, typed: Option<&str>) -> anyhow::Result<()> {
        let app = &mut self.app;
        let ctrl = self.mods.control_key();
        let cmd = self.mods.super_key();
        let shift = self.mods.shift_key();
        if let Key::Character(ch) = key
            && (ctrl || cmd)
            && app.confirm.is_none()
        {
            let letter = ch.to_ascii_lowercase();
            if (shift || cmd) && letter == "p" {
                app.show_switcher();
                return Ok(());
            }
            if (shift || cmd) && !app.switcher.open {
                match letter.as_str() {
                    "f" if app.page == Page::Recordings => {
                        app.archive.detail = None;
                        app.editor.focus("record_query");
                        return Ok(());
                    }
                    "q" => {
                        app.confirm = Some(Confirm::Quit);
                        return Ok(());
                    }
                    "n" => {
                        app.form(Default::default(), None);
                        return Ok(());
                    }
                    "t" => {
                        app.local();
                        return Ok(());
                    }
                    "w" if app.page == Page::Session => {
                        app.confirm = Some(Confirm::Close(app.active));
                        return Ok(());
                    }
                    "f" if app.page == Page::Session => {
                        app.set_mode(Mode::Logs);
                        app.editor.focus("filter");
                        return Ok(());
                    }
                    "k" if app.page == Page::Session => {
                        app.editor.focus("draft");
                        return Ok(());
                    }
                    "c" if app.raw() => {
                        app.copy_screen();
                        return Ok(());
                    }
                    _ => {}
                }
            }
            if letter == "v" && (!app.raw() || shift || cmd) {
                return app.paste();
            }
            if letter.len() == 1 && matches!(letter.as_bytes()[0],b'a'..=b'z'|b'['..=b'_') {
                return app.key(&((letter.as_bytes()[0] & 31) as char).to_string());
            }
            return Ok(());
        }
        if ctrl
            && *key == Key::Named(NamedKey::Tab)
            && !app.switcher.open
            && !app.tabs.is_empty()
            && app.confirm.is_none()
        {
            let n = app.tabs.len();
            let next = (if shift {
                app.active + n - 1
            } else {
                app.active + 1
            }) % n;
            app.switch_to(next);
            return Ok(());
        }
        if let Key::Named(name) = key {
            use NamedKey::*;
            if app.page == Page::Session
                && !app.switcher.open
                && app.confirm.is_none()
                && app.preview.is_none()
                && app.tabs[app.active].mode == Mode::Logs
                && (*name == F3 || (*name == Enter && shift && app.editor.focus == "filter"))
            {
                app.tabs[app.active].log.find_next(shift);
                return Ok(());
            }
            let s = match name {
                Enter => "\r",
                Backspace => "\x7f",
                Tab if shift => "\x1b[Z",
                Tab => "\t",
                Escape => "\x1b",
                ArrowUp => "\x1b[A",
                ArrowDown => "\x1b[B",
                ArrowLeft => "\x1b[D",
                ArrowRight => "\x1b[C",
                Home => "\x1b[H",
                End => "\x1b[F",
                Insert => "\x1b[2~",
                Delete => "\x1b[3~",
                PageUp => "\x1b[5~",
                PageDown => "\x1b[6~",
                Space => " ",
                F1 => "\x1bOP",
                F2 => "\x1bOQ",
                F3 => "\x1bOR",
                F4 => "\x1bOS",
                F5 => "\x1b[15~",
                F6 => "\x1b[17~",
                F7 => "\x1b[18~",
                F8 => "\x1b[19~",
                F9 => "\x1b[20~",
                F10 => "\x1b[21~",
                F11 => "\x1b[23~",
                F12 => "\x1b[24~",
                _ => return Ok(()),
            };
            return app.key(s);
        }
        if let Some(text) = typed {
            if self.mods.alt_key() && app.raw() {
                return app.key(&format!("\x1b{text}"));
            }
            app.key(text)?;
        }
        Ok(())
    }
    fn handle(&mut self, events: &ActiveEventLoop, event: WindowEvent) -> Result<()> {
        let Some(display) = &self.display else {
            return Ok(());
        };
        let win = display.win.clone();
        match event {
            WindowEvent::Destroyed => {
                events.exit();
                return Ok(());
            }
            WindowEvent::CloseRequested => {
                if self
                    .app
                    .tabs
                    .iter()
                    .any(|t| !matches!(t.status, Status::Closed(_)))
                {
                    self.app.confirm = Some(Confirm::Quit);
                } else {
                    events.exit();
                }
            }
            WindowEvent::RedrawRequested => return self.frame(events),
            WindowEvent::CursorMoved { position, .. } => {
                let pos = position.to_logical::<f32>(win.scale_factor());
                self.app.editor.mouse = [pos.x, pos.y];
                if !self.ui.event(Event::Move(pos.x, pos.y)) && !self.app.selecting {
                    return Ok(());
                }
                if self.app.selecting {
                    self.app.select(false);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if state.is_pressed() {
                    if !self.app.switcher.open
                        && self.app.grid.contains(self.app.editor.mouse)
                        && self.app.confirm.is_none()
                    {
                        self.app.select(true);
                    }
                    self.ui.event(Event::Down);
                } else {
                    self.app.selecting = false;
                    self.ui.event(Event::Up);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } if self.app.raw() => {
                if self.app.tabs[self.app.active]
                    .selection
                    .is_some_and(|(a, b)| a != b)
                {
                    self.app.copy_screen();
                } else {
                    let res = self.app.paste();
                    self.app.check(res);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if let Some(t) = self.app.tabs.get_mut(self.app.active) {
                    t.log.hover.clear();
                }
                self.app.editor.mouse = [-1., -1.];
                self.ui.event(Event::Leave);
            }
            WindowEvent::Focused(false) => {
                if let Some(t) = self.app.tabs.get_mut(self.app.active) {
                    t.log.hover.clear();
                }
                self.app.editor.mouse = [-1., -1.];
                self.mods = ModifiersState::empty();
                self.app.selecting = false;
                self.ui.event(Event::Blur);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let v = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => {
                        p.to_logical::<f32>(win.scale_factor()).y / 35.
                    }
                };
                self.ui.event(Event::Scroll(v));
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.mods = mods.state();
                return Ok(());
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                self.app.editor.ime.clear();
                let res = self.app.key(&text);
                self.app.check(res);
            }
            WindowEvent::Ime(Ime::Preedit(text, _)) => self.app.editor.ime = text,
            WindowEvent::Ime(Ime::Disabled) => self.app.editor.ime.clear(),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state.is_pressed() => {
                let result = self.key(&event.logical_key, event.text.as_deref());
                self.app.check(result);
            }
            WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. }
            | WindowEvent::Occluded(false) => {}
            _ => return Ok(()),
        }
        win.request_redraw();
        Ok(())
    }
    fn open(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let attrs = Window::default_attributes()
            .with_title("LumaTerm")
            .with_inner_size(LogicalSize::new(1180, 768))
            .with_min_inner_size(LogicalSize::new(894, 636));
        let win = Rc::new(events.create_window(attrs)?);
        let ctx = softbuffer::Context::new(win.clone())?;
        let surface = Surface::new(&ctx, win.clone())?;
        win.request_redraw();
        self.display = Some(Display {
            win,
            surface,
            pix: None,
            ime: false,
        });
        Ok(())
    }
}
impl ApplicationHandler<()> for Desktop {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.display.is_none()
            && let Err(e) = self.open(events)
        {
            self.err = Some(e);
            events.exit();
        }
    }
    fn user_event(&mut self, _: &ActiveEventLoop, _: ()) {
        if let Some(display) = &self.display {
            display.win.request_redraw();
        }
    }
    fn new_events(&mut self, events: &ActiveEventLoop, cause: StartCause) {
        if matches!(cause, StartCause::ResumeTimeReached { .. }) {
            events.set_control_flow(ControlFlow::Wait);
            self.user_event(events, ());
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Err(e) = self.handle(events, event) {
            self.err = Some(e);
            events.exit();
        }
    }
}
