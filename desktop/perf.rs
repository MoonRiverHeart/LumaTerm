//! Repeatable CPU timings without a compositor, network, or user's configuration.
use crate::{
    app::{App, Page},
    config::{Config, Profile},
    terminal::{Mode, Status, Tab},
};
use luma_ui::{Context, Pixmap};
use std::{hint::black_box, time::Instant};

#[test]
#[ignore = "run with --release --ignored --nocapture"]
fn scroll_and_ingest() {
    let mut app = App::new(Config::default(), None, None);
    let mut tab = Tab::new(Profile::local());
    tab.status = Status::Live;
    let start = Instant::now();
    for i in 0..50000 {
        if i % 50 == 0 {
            tab.log.command("cat server.log");
        }
        let level = if i % 7 == 0 { "WARN" } else { "INFO" };
        tab.feed(
            format!("09:21:10 {level} gateway /service/{i} status=200 elapsed=28ms\r\n").as_bytes(),
        );
    }
    println!(
        "ingest 50000 lines: {:.2} ms",
        start.elapsed().as_secs_f64() * 1000.
    );
    assert_eq!(
        tab.log.rows.back().unwrap().text,
        "09:21:10 INFO gateway /service/49999 status=200 elapsed=28ms"
    );
    app.tabs.push(tab);
    app.page(Page::Session);
    let mut ctx = Context::default();
    let mut pixels = Pixmap::new(1180, 768).unwrap();
    let mut frame = vec![0u32; 1180 * 768];
    for (name, mode, query) in [
        ("terminal", Mode::Screen, ""),
        ("logs", Mode::Logs, ""),
        ("filtered", Mode::Logs, "warn"),
    ] {
        app.set_mode(mode);
        let tab = &mut app.tabs[0];
        tab.log.query = query.into();
        let mut timings = vec![];
        for step in 0..200 {
            let tab = &mut app.tabs[0];
            if mode == Mode::Screen {
                tab.parser.screen_mut().set_scrollback(step * 3);
            } else {
                tab.log.read.top = Some(tab.log.rows[step * 3].id);
            }
            let now = Instant::now();
            app.poll();
            ctx.render(&mut pixels, 1., |ui| app.view(ui));
            crate::copy_pixels(&mut frame, &pixels);
            black_box(&frame);
            if step >= 20 {
                timings.push(now.elapsed().as_secs_f64() * 1000.);
            }
        }
        timings.sort_by(f64::total_cmp);
        println!(
            "{name} render: median {:.3} ms, p95 {:.3} ms",
            timings[90], timings[171]
        );
    }
}

#[test]
fn backdrop_handles_partial_tiles() {
    let image = Pixmap::new(1921, 1081).unwrap();
    let overlay = crate::backdrop(&image).unwrap();
    assert_eq!((overlay.width(), overlay.height()), (961, 541));
    assert!(overlay.data().len() <= 4 * 1024 * 1024);
    assert!(overlay.pixels().iter().all(|p| p.alpha() == 255));
}
