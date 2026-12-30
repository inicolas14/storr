//! How long drawing takes. Run with `cargo test --release --test frame_time -- --ignored`.

mod common;

use std::time::Instant;

use common::*;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use storr::ui::app::{App, Key, Mark};
use storr::ui::draw::draw;
use storr::ui::palette::Palette;

#[test]
#[ignore = "only meaningful with --release"]
fn a_frame_takes_under_5_ms() {
    let drives = vec![drive("C:", 1 << 40), drive("D:", 1 << 40)];
    let (mut app, scans) = app_with(settings(), drives);
    app.resize(211, 52);
    app.press(Key::Open);
    let files = |prefix: &str, size: u64| {
        let name = |i| format!("{prefix} number {i} with a long name.bin");
        (0..100)
            .map(|i| file(&name(i), size + i))
            .collect::<Vec<_>>()
    };
    let mut top = files("file", 100 << 30);
    top[99] = folder("folder", 1);
    scans.list(0, top);
    scans.list(1, files("inner", 1 << 30));
    wait(&mut app);
    assert_eq!(app.tiles().len(), 100);

    measure("still", &mut app, 0.0);
    app.press(Key::SwitchSize);
    // Nearly no time passes, so everything keeps moving while this is measured.
    measure("moving", &mut app, 1e-5);
    wait(&mut app);
    while app
        .tiles()
        .iter()
        .find(|t| Some(t.key) == app.selected())
        .unwrap()
        .name
        != "folder"
    {
        app.press(Key::Right);
        app.press(Key::Down);
        let last = app.tiles().last().unwrap().rect.target();
        app.click((last.x / 2.0) as u16 + 1, (last.y / 2.0) as u16 + 1);
    }
    app.press(Key::Open);
    app.tick(0.08);
    assert!(app.zoom().is_some());
    measure("zooming", &mut app, 1e-5);

    wait(&mut app);
    while app.marked().0 < 40 {
        let next = app.tiles().iter().find(|tile| tile.mark == Mark::No);
        let r = next.unwrap().rect.target();
        app.click((r.x / 2.0) as u16 + 1, (r.y / 2.0) as u16 + 1);
        app.press(Key::Mark);
    }
    app.press(Key::Review);
    app.tick(0.08);
    measure("reviewing", &mut app, 1e-5);
}

fn measure(what: &str, app: &mut App, step: f64) {
    const FRAMES: u32 = 200;
    let palette = Palette::new(None, false);
    let mut terminal = Terminal::new(TestBackend::new(211, 57)).unwrap();
    let start = Instant::now();
    for frame in 0..FRAMES {
        app.tick(step);
        let clock = f64::from(frame);
        terminal
            .draw(|f| draw(app, &palette, clock, f.buffer_mut()))
            .unwrap();
    }
    let each = start.elapsed().as_secs_f64() * 1000.0 / f64::from(FRAMES);
    println!("{what}: {each:.2} ms");
    assert!(each < 5.0, "{what}: {each:.2} ms");
}
