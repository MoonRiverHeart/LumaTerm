use crate::{
    app::{App, Page},
    config::{Config, Profile},
    terminal::{Mode, Status, Tab},
};
use luma_ui::{Context, Event, Pixmap};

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
    let bar = app.bars.tracks()[0];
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
    assert!(!app.bars.dragging());
    app.set_mode(Mode::Logs);
    frame(&mut app);
    assert_eq!(app.bars.tracks().len(), 2);
    let bar = app
        .bars
        .tracks()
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
        assert_eq!(app.bars.tracks().is_empty(), folded);
    }
}
