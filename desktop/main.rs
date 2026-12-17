#![cfg_attr(windows, windows_subsystem = "windows")]
#![forbid(unsafe_code)]
mod app;
mod archive;
mod chrome;
mod colors;
mod command;
mod config;
mod files;
mod filters;
mod lanes;
mod library;
mod motion;
#[cfg(test)]
mod perf;
mod reading;
mod recordings;
mod resume;
mod rich;
#[cfg(test)]
mod scrolling_tests;
mod session;
mod switcher;
mod symbols;
mod telnet;
mod terminal;
mod timeline;
mod views;
mod widgets;
mod workspace;
mod wrapping;

use app::{App, Confirm, Page};
use luma_ui::{Context, Event, Pixmap};
use softbuffer::Surface;
use std::{num::NonZeroU32, rc::Rc, time::Instant};
use terminal::Mode;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize},
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, ModifiersState, NamedKey},
    window::{Icon, Window, WindowId},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Display {
    win: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    pix: Option<Pixmap>,
    ime: bool,
    occluded: bool,
    cursor: Option<[f32; 4]>,
}
struct Desktop {
    app: App,
    display: Option<Display>,
    ui: Context,
    mods: ModifiersState,
    err: Option<Box<dyn std::error::Error>>,
    last_click: Option<(Instant, [f32; 2])>,
}

fn app_icon() -> Option<Icon> {
    #[cfg(windows)]
    {
        use winit::platform::windows::IconExtWindows;
        // Resource 1 contains the multi-resolution icon embedded by build.rs.
        if let Ok(icon) = Icon::from_resource(1, None) {
            return Some(icon);
        }
    }
    let rgba = image::load_from_memory(include_bytes!("icons/LumaTerm.png"))
        .ok()?
        .into_rgba8();
    let (width, height) = rgba.dimensions();
    Icon::from_rgba(rgba.into_raw(), width, height).ok()
}

fn main() -> Result<()> {
    let events = EventLoop::<()>::with_user_event().build()?;
    let mut app = App::load(events.create_proxy());
    let local = std::env::args().any(|s| s == "--local");
    app.startup(local);
    if let Err(err) = app.restore_workspace() {
        app.notice(format!("未能恢复上次会话 · {err}"));
    }
    if local
        && app.tabs.get(app.active).is_none_or(|t| {
            t.profile.protocol != config::Protocol::Local
                || matches!(t.status, terminal::Status::Closed(_))
        })
    {
        app.local();
    }
    let mut desktop = Desktop {
        app,
        display: None,
        ui: Context::default(),
        mods: ModifiersState::empty(),
        err: None,
        last_click: None,
    };
    events.run_app(&mut desktop)?;
    desktop.app.flush();
    if desktop.err.is_none() {
        desktop.app.save_workspace()?;
    }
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

        let scale = w.scale_factor() as f32;
        self.app.poll();
        let previous = self.app.view_id();
        if self.app.overlay() && self.app.chrome.snapshot.is_none() {
            self.app.chrome.snapshot = backdrop(pix);
        }
        let mut again = self.ui.render(pix, scale, |ui| self.app.view(ui));
        // Click handlers may replace the current view half way through a frame.
        // Commit the next complete layout before presenting to the window.
        if again || previous != self.app.view_id() {
            if self.app.overlay() && self.app.chrome.snapshot.is_none() {
                self.app.chrome.snapshot = backdrop(pix);
            }
            again = self.ui.render(pix, scale, |ui| self.app.view(ui));
        }
        if !self.app.overlay() {
            self.app.chrome.snapshot = None;
        }
        if let Some(op) = self.app.chrome.op.take() {
            match op {
                chrome::WindowOp::Min => w.set_minimized(true),
                chrome::WindowOp::Zoom => w.set_maximized(!w.is_maximized()),
            }
        }
        let mut frame = display.surface.buffer_mut()?;
        copy_pixels(&mut frame, pix);
        w.pre_present_notify();
        frame.present()?;
        let ime = self.app.raw() || !self.app.editor.focus.is_empty();
        if display.ime != ime {
            w.set_ime_allowed(ime);
            display.ime = ime;
            display.cursor = None;
        }
        if ime {
            let r = self.app.editor.ime_pos;
            let pos = [r.x, r.y, r.w, r.h];
            if display.cursor != Some(pos) {
                w.set_ime_cursor_area(LogicalPosition::new(r.x, r.y), LogicalSize::new(r.w, r.h));
                display.cursor = Some(pos);
            }
        }
        if self.app.quit {
            events.exit();
        }
        if again {
            w.request_redraw();
        }
        let timer = self.ui.redraw_after();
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
        if app.chrome.splash.is_some() {
            app.chrome.splash = None;
            return Ok(());
        }
        if app.chrome.inspect.is_some() {
            if matches!(key, Key::Named(NamedKey::Escape)) {
                app.chrome.inspect = None;
            }
            return Ok(());
        }
        if app.chrome.help.is_some()
            || app.chrome.welcome
            || app.chrome.marker.is_some()
            || app.chrome.secret.is_some()
        {
            return match key {
                Key::Named(NamedKey::Escape) => app.key("\x1b"),
                Key::Named(NamedKey::Enter) => app.key("\r"),
                Key::Named(NamedKey::Backspace) => app.key("\x7f"),
                Key::Character(ch) if (ctrl || cmd) && ch.eq_ignore_ascii_case("v") => app.paste(),
                _ => {
                    if let Some(text) = typed {
                        app.key(text)
                    } else {
                        Ok(())
                    }
                }
            };
        }
        if *key == Key::Named(NamedKey::F1) && !app.overlay() && !app.raw() {
            app.chrome.help = Some(0);
            return Ok(());
        }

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
                    "b" => {
                        app.cycle_side();
                        return Ok(());
                    }
                    "q" => {
                        app.request_close();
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
            if *name == F8
                && app.page == Page::Session
                && !app.overlay()
                && app.tabs[app.active].mode == Mode::Logs
                && !app.tabs[app.active].log.expanded
            {
                app.editor.focus("");
                if !app.tabs[app.active].log.problem(shift) {
                    app.notice("实时区没有告警或错误");
                }
                return Ok(());
            }
            if app.page == Page::Session
                && !app.switcher.open
                && app.confirm.is_none()
                && app.tabs[app.active].mode == Mode::Logs
                && (*name == F3 || (*name == Enter && shift && app.editor.focus == "filter"))
            {
                app.tabs[app.active].log.find_next(shift);
                return Ok(());
            }
            let s = match name {
                Enter if shift && app.editing_command() => "\n",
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
            WindowEvent::CloseRequested => self.app.request_close(),
            WindowEvent::RedrawRequested => return self.frame(events),
            WindowEvent::CursorMoved { position, .. } => {
                let pos = position.to_logical::<f32>(win.scale_factor());
                self.app.editor.mouse = [pos.x, pos.y];
                if !self.app.bars.motion(pos.y)
                    && !self.ui.event(Event::Move(pos.x, pos.y))
                    && !self.app.selecting
                {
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
                    let [x, y] = self.app.editor.mouse;
                    let size = win.inner_size().to_logical::<f32>(win.scale_factor());
                    if !self.app.overlay() && x >= 0. && y >= 0. {
                        use winit::window::ResizeDirection::*;
                        let edge = match (x < 5., x > size.width - 5., y < 5., y > size.height - 5.)
                        {
                            (true, _, true, _) => Some(NorthWest),
                            (_, true, true, _) => Some(NorthEast),
                            (true, _, _, true) => Some(SouthWest),
                            (_, true, _, true) => Some(SouthEast),
                            (true, _, _, _) => Some(West),
                            (_, true, _, _) => Some(East),
                            (_, _, true, _) => Some(North),
                            (_, _, _, true) => Some(South),
                            _ => None,
                        };
                        if !win.is_maximized()
                            && let Some(edge) = edge
                        {
                            let _ = win.drag_resize_window(edge);
                            return Ok(());
                        }
                        if y < chrome::HEIGHT && x > 229. && x < size.width - 228. {
                            let now = Instant::now();
                            let dbl = self.last_click.replace((now, [x, y])).is_some_and(
                                |(when, [a, b])| {
                                    now.duration_since(when).as_millis() < 420
                                        && (x - a).abs() + (y - b).abs() < 7.
                                },
                            );
                            if dbl {
                                win.set_maximized(!win.is_maximized());
                                self.last_click = None;
                            } else {
                                let _ = win.drag_window();
                            }
                            return Ok(());
                        }
                    }
                    if self.app.bars.press([x, y]) {
                        self.ui.event(Event::Leave);
                        win.request_redraw();
                        return Ok(());
                    }
                    if !self.app.overlay()
                        && !self.app.chrome.welcome
                        && self.app.chrome.splash.is_none()
                        && self.app.grid.contains(self.app.editor.mouse)
                        && self.app.confirm.is_none()
                    {
                        self.app.select(true);
                    }
                    self.ui.event(Event::Down);
                } else {
                    self.app.selecting = false;
                    if self.app.bars.release() {
                        let [x, y] = self.app.editor.mouse;
                        self.ui.event(Event::Move(x, y));
                    } else {
                        self.ui.event(Event::Up);
                    }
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
            WindowEvent::Focused(true) => self.app.chrome.inactive = false,
            WindowEvent::Focused(false) => {
                self.app.chrome.inactive = true;
                if let Some(t) = self.app.tabs.get_mut(self.app.active) {
                    t.log.hover.clear();
                }
                self.app.editor.mouse = [-1., -1.];
                self.mods = ModifiersState::empty();
                self.app.selecting = false;
                self.app.bars.cancel();
                self.ui.event(Event::Blur);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.app.bars.dragging() {
                    return Ok(());
                }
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
                let res = if self.app.editing_command() {
                    self.app.edit_command(&text, true)
                } else {
                    self.app.key(&text)
                };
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
            WindowEvent::Resized(_) => self.app.chrome.zoomed = win.is_maximized(),
            WindowEvent::Occluded(value) => {
                self.display.as_mut().unwrap().occluded = value;
                if value {
                    self.app.poll();
                    return Ok(());
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {}
            _ => return Ok(()),
        }
        win.request_redraw();
        Ok(())
    }
    fn open(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let icon = app_icon();
        let attrs = Window::default_attributes()
            .with_window_icon(icon.clone())
            .with_title("LumaTerm")
            .with_decorations(false)
            .with_inner_size(LogicalSize::new(1180, 768))
            .with_min_inner_size(LogicalSize::new(920, 690));
        #[cfg(windows)]
        let attrs = {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs.with_taskbar_icon(icon)
        };
        let win = Rc::new(events.create_window(attrs)?);
        let ctx = softbuffer::Context::new(win.clone())?;
        let surface = Surface::new(&ctx, win.clone())?;
        win.request_redraw();
        self.display = Some(Display {
            win,
            surface,
            pix: None,
            ime: false,
            occluded: false,
            cursor: None,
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
            if display.occluded {
                self.app.poll();
                self.app.flush();
            } else {
                display.win.request_redraw();
            }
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

fn copy_pixels(frame: &mut [u32], pix: &Pixmap) {
    for (dst, p) in frame.iter_mut().zip(pix.data().as_chunks::<4>().0) {
        *dst = u32::from_be_bytes(*p) >> 8;
    }
}

// A dimmed modal only needs a low-resolution background. On a 4K display
// keep this under four MiB instead of retaining a second 32 MiB surface.
fn backdrop(pix: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (pix.width() as usize, pix.height() as usize);
    let step = (((w * h) as f64 / 1_048_576.).sqrt().ceil() as usize).max(1);
    let width = w.div_ceil(step);
    let mut image = Pixmap::new(width as u32, h.div_ceil(step) as u32)?;
    let source = pix.data().as_chunks::<4>().0;
    for (row, pixels) in image
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .chunks_mut(width)
        .enumerate()
    {
        let start = row * step * w;
        for (to, from) in pixels
            .iter_mut()
            .zip(source[start..start + w].iter().step_by(step))
        {
            for i in 0..3 {
                to[i] = (u16::from(from[i]) * 108 / 255) as u8;
            }
            to[3] = 255;
        }
    }
    Some(image)
}

#[test]
fn application_icon_loads_without_external_files() {
    assert!(app_icon().is_some());
    #[cfg(windows)]
    {
        use winit::platform::windows::IconExtWindows;
        // The PNG fallback must not mask a missing EXE resource.
        assert!(Icon::from_resource(1, None).is_ok());
    }
}
