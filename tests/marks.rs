//! Marking, reviewing and moving, with a clean-up that the test controls.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::*;
use storr::cleanup::Step;
use storr::entry::EntryKind;
use storr::scanner::Message;
use storr::ui::app::{App, Key, Mark, Notice, PanelState, Tile};

/// Drive `C:` with folder `a` (60, holding `a1` with 50 and file `a2`), file `b` (40) and file `c`
/// (20), completely scanned.
fn finished() -> (App, Scans, Cleanups) {
    let (app, scans, cleanups) = scanning();
    scans.send(Message::Done);
    let mut app = app;
    wait(&mut app);
    (app, scans, cleanups)
}

fn scanning() -> (App, Scans, Cleanups) {
    let drives = vec![drive("C:", 1000), drive("D:", 500)];
    let (mut app, scans, cleanups) = app_with_cleanups(settings(), &Rc::new(RefCell::new(drives)));
    app.press(Key::Open);
    scans.list(0, vec![folder("a", 1), file("b", 40), file("c", 20)]);
    scans.list(1, vec![folder("a1", 2), file("a2", 10)]);
    scans.list(2, vec![file("deep", 50)]);
    wait(&mut app);
    (app, scans, cleanups)
}

fn tile<'a>(app: &'a App, name: &str) -> &'a Tile {
    let mut tiles = app.tiles().iter();
    let tile = tiles.find(|tile| tile.name == name);
    tile.unwrap_or_else(|| panic!("no tile {name}"))
}

fn names(app: &App) -> Vec<String> {
    let names = app.tiles().iter().map(|t| t.name.to_string_lossy());
    names.map(Into::into).collect()
}

fn select(app: &mut App, name: &str) {
    let rect = tile(app, name).rect.target();
    if app.selected() != Some(tile(app, name).key) {
        app.click((rect.x / 2.0) as u16 + 1, (rect.y / 2.0) as u16 + 1);
    }
    assert_eq!(app.selected(), Some(tile(app, name).key));
}

fn mark(app: &mut App, name: &str) {
    select(app, name);
    app.press(Key::Mark);
}

/// Marks these, opens the panel and starts moving.
fn start_moving(app: &mut App, names: &[&str]) {
    names.iter().for_each(|name| mark(app, name));
    app.press(Key::Review);
    app.press(Key::Open);
    assert!(matches!(app.panel().unwrap().state, PanelState::Moving(_)));
}

fn rows(app: &App) -> Vec<String> {
    let rows = app.panel().expect("no panel").rows.iter();
    rows.map(|row| row.path.to_string_lossy().replace('\\', "/"))
        .collect()
}

#[test]
fn space_marks_and_unmarks() {
    let (mut app, ..) = finished();
    mark(&mut app, "b");
    assert_eq!(tile(&app, "b").mark, Mark::Yes);
    assert_eq!(tile(&app, "a").mark, Mark::No);
    assert_eq!((app.marked(), app.header().marked), ((1, 40), (1, 40)));
    app.press(Key::SwitchSize);
    assert_eq!(app.marked(), (1, 120));
    app.press(Key::Mark);
    assert_eq!(tile(&app, "b").mark, Mark::No);
    assert_eq!(app.marked(), (0, 0));
}

#[test]
fn marking_a_folder_covers_its_contents() {
    let (mut app, ..) = finished();
    select(&mut app, "a");
    app.press(Key::Open);
    mark(&mut app, "a1");
    mark(&mut app, "a2");
    assert_eq!(app.marked(), (2, 60));
    app.press(Key::Back);
    assert_eq!(tile(&app, "a").mark, Mark::No);
    app.press(Key::Mark);
    assert_eq!(app.marked(), (1, 60), "each byte counts once");

    app.press(Key::Open);
    assert_eq!(tile(&app, "a1").mark, Mark::Inside);
    app.press(Key::Mark);
    assert_eq!(app.message(), Some("It's in a folder you marked: a"));
    select(&mut app, "a1");
    app.press(Key::Open);
    assert_eq!(tile(&app, "deep").mark, Mark::Inside);
    assert_eq!(app.marked(), (1, 60));
}

#[test]
fn some_things_cannot_be_marked() {
    let (mut app, scans, _) = scanning();
    app.press(Key::Back);
    app.press(Key::Mark);
    assert_eq!(app.message(), Some("Open a drive to mark what's in it"));

    app.press(Key::Open);
    let mount = found("disk", EntryKind::Mount, 0, None);
    let found = vec![
        folder("mounted", 1),
        folder("unread", 2),
        folder("stay, unread", 4),
        file("stays put", 90),
        file("fine", 80),
    ];
    scans.list(0, found);
    scans.list(1, vec![file("x", 100), mount]);
    scans.list(2, vec![file("y", 70), folder("denied", 3)]);
    scans.send(failed(3, "Access is denied."));
    scans.list(4, vec![file("z", 75), folder("denied", 5)]);
    scans.send(failed(5, "Access is denied."));
    scans.send(Message::Done);
    wait(&mut app);
    for (name, reason) in [
        // Being protected says more than being unreadable.
        ("stay, unread", "This has to stay"),
        ("stays put", "This has to stay"),
        ("mounted", "Another drive is mounted in this folder"),
        ("unread", "storr couldn't read everything in this folder"),
    ] {
        mark(&mut app, name);
        assert_eq!(app.message(), Some(reason));
        assert_eq!(tile(&app, name).mark, Mark::No);
    }
    assert_eq!(app.marked(), (0, 0));
}

#[test]
fn hidden_items_are_not_marked_together() {
    let (mut app, scans, _) = finished();
    app.press(Key::Rescan);
    let many = (0..400).map(|i| file(&format!("{i}"), 10)).collect();
    scans.list(0, many);
    scans.send(Message::Done);
    wait(&mut app);
    let more = names(&app).last().unwrap().clone();
    assert!(more.ends_with(" more"));
    mark(&mut app, &more);
    assert_eq!(app.message(), Some("Open this to mark what's in it"));
    assert_eq!(app.marked().0, 0);
}

#[test]
fn marks_follow_a_growing_scan() {
    let (mut app, scans, _) = scanning();
    app.press(Key::Rescan);
    scans.list(0, vec![folder("new", 1)]);
    wait(&mut app);
    app.press(Key::Mark);
    app.press(Key::Review);
    assert_eq!(
        (app.marked(), app.panel().unwrap().rows[0].size),
        ((1, 0), 0)
    );
    scans.list(1, vec![file("big", 700)]);
    wait(&mut app);
    assert_eq!(app.marked(), (1, 700));
    assert_eq!(app.panel().unwrap().rows[0].size, 700);
}

#[test]
fn moving_waits_for_the_scan() {
    let (mut app, scans, cleanups) = scanning();
    mark(&mut app, "b");
    app.press(Key::Review);
    app.press(Key::Open);
    assert_eq!(app.message(), Some("The scan of C: is still running"));
    assert_eq!(app.panel().unwrap().state, PanelState::Review);
    assert_eq!(cleanups.count(), 0);
    scans.send(Message::Done);
    wait(&mut app);
    app.press(Key::Open);
    assert_eq!(cleanups.count(), 1);
}

/// The scan can find these after the folder was marked.
#[test]
fn folders_are_checked_again_after_the_scan() {
    let (mut app, scans, cleanups) = scanning();
    app.press(Key::Rescan);
    scans.list(0, vec![folder("a", 1), file("c", 5)]);
    wait(&mut app);
    mark(&mut app, "a");
    mark(&mut app, "c");
    scans.list(1, vec![file("x", 50), folder("denied", 2)]);
    scans.send(failed(2, "Access is denied."));
    scans.send(Message::Done);
    wait(&mut app);

    app.press(Key::Review);
    app.press(Key::Open);
    assert_eq!(cleanups.targets(), ["c"], "only what may go");
    cleanups.send(Step::Moving(0));
    cleanups.send(Step::Moved(0));
    cleanups.send(Step::Done);
    wait(&mut app);
    let panel = app.panel().unwrap();
    assert_eq!(panel.state, PanelState::Finished);
    let reason = "storr couldn't read everything in this folder";
    assert_eq!(panel.rows[0].result, Some(Err(reason.into())));
    assert_eq!(panel.rows[1].result, Some(Ok(())));
}

#[test]
fn review_lists_marks_largest_first() {
    let (mut app, scans, _) = finished();
    mark(&mut app, "c");
    mark(&mut app, "a");
    app.press(Key::Back);
    select(&mut app, "D:");
    app.press(Key::Open);
    scans.list(0, vec![file("d", 30)]);
    scans.send(Message::Done);
    wait(&mut app);
    mark(&mut app, "d");
    assert_eq!(app.marked(), (3, 110));

    app.press(Key::Review);
    assert_eq!(rows(&app), ["C:/a", "D:/d", "C:/c"]);
    let panel = app.panel().unwrap();
    assert!(panel.rows[0].is_folder && !panel.rows[1].is_folder);
    assert_eq!((panel.selected, &panel.state), (0, &PanelState::Review));

    app.press(Key::Down);
    app.press(Key::Mark);
    assert_eq!(rows(&app), ["C:/a", "C:/c"]);
    assert_eq!(tile(&app, "d").mark, Mark::No);
    assert_eq!(app.marked(), (2, 80));
    app.press(Key::Mark);
    assert_eq!(
        app.panel().unwrap().selected,
        0,
        "the last row was selected"
    );
    app.press(Key::Mark);
    assert!(app.panel().is_none());
    assert_eq!(app.marked(), (0, 0));
}

#[test]
fn review_without_marks_explains() {
    let (mut app, ..) = finished();
    app.press(Key::Review);
    assert!(app.panel().is_none());
    assert_eq!(
        app.message(),
        Some("Nothing is marked. Press Space on a tile")
    );
}

#[test]
fn what_is_moved_is_described_completely() {
    let (mut app, _scans, cleanups) = finished();
    start_moving(&mut app, &["a", "b"]);
    let started = cleanups.0.borrow();
    let targets = &started[0].targets;
    assert_eq!(targets[0].path.file_name().unwrap(), "a");
    assert_eq!(targets[0].kind, EntryKind::Dir);
    assert_eq!(
        targets[0].bytes, 180,
        "the length of files, not their space"
    );
    assert_eq!(targets[0].id, id_of("a"));
    assert_eq!(targets[1].kind, EntryKind::File);
}

#[test]
fn moving_closes_the_gap() {
    let (mut app, _scans, cleanups) = finished();
    let not_visible = app.header().not_visible;
    assert_eq!(not_visible, Some(880));
    let before = tile(&app, "c").rect.target();
    start_moving(&mut app, &["a", "b"]);
    cleanups.send(Step::Moving(0));
    wait(&mut app);
    assert_eq!(app.panel().unwrap().state, PanelState::Moving(0));
    cleanups.send(Step::Moved(0));
    app.tick(FRAME);

    assert_eq!(names(&app), ["b", "c"]);
    assert_ne!(tile(&app, "c").rect.target(), before);
    assert!(!tile(&app, "c").rect.is_still(), "slides to its new place");
    let header = app.header();
    assert_eq!((header.total, header.items), (60, 2));
    assert_eq!((header.in_bin, header.not_visible), (60, not_visible));
    assert_eq!(header.marked, (1, 40));
    assert_eq!(app.panel().unwrap().rows[0].result, Some(Ok(())));
}

#[test]
fn what_stays_is_explained() {
    let (mut app, _scans, cleanups) = finished();
    start_moving(&mut app, &["a", "b", "c"]);
    cleanups.send(Step::Moving(0));
    cleanups.send(Step::Moved(0));
    cleanups.send(Step::Moving(1));
    cleanups.send(Step::Kept(1, "In use by another program".into()));
    cleanups.send(Step::Moving(2));
    cleanups.send(Step::Moved(2));
    cleanups.send(Step::Done);
    wait(&mut app);
    let panel = app.panel().unwrap();
    assert_eq!(panel.state, PanelState::Finished);
    let reason = Some(Err("In use by another program".into()));
    assert_eq!(panel.rows[1].result, reason);
    assert_eq!(names(&app), ["b"]);
    assert_eq!(tile(&app, "b").mark, Mark::Yes);

    // Reviewing again starts afresh.
    app.press(Key::Back);
    assert!(app.panel().is_none());
    app.press(Key::Review);
    assert_eq!(rows(&app), ["C:/b"]);
    assert_eq!(app.panel().unwrap().rows[0].result, None);
}

#[test]
fn all_moved_closes_the_panel() {
    let (mut app, _scans, cleanups) = finished();
    start_moving(&mut app, &["a", "b", "c"]);
    for i in 0..3 {
        cleanups.send(Step::Moved(i));
    }
    cleanups.send(Step::Done);
    wait(&mut app);
    assert!(app.panel().is_none());
    assert_eq!(app.message(), Some("Moved 3 items to the Recycle Bin"));
    assert_eq!(app.notice(), Some(Notice::Empty));
    assert!(!app.is_busy());
}

#[test]
fn leaving_a_folder_that_was_moved() {
    let (mut app, _scans, cleanups) = finished();
    mark(&mut app, "a");
    app.press(Key::Open);
    select(&mut app, "a1");
    app.press(Key::Open);
    assert_eq!(names(&app), ["deep"]);
    app.press(Key::Review);
    app.press(Key::Open);
    cleanups.send(Step::Moved(0));
    cleanups.send(Step::Done);
    wait(&mut app);
    assert_eq!(names(&app), ["b", "c"]);
    assert_eq!(app.header().path, ["C:"]);
    assert!(app.selected().is_some());
}

#[test]
fn rescanning_forgets_marks() {
    let (mut app, scans, cleanups) = finished();
    start_moving(&mut app, &["c"]);
    cleanups.send(Step::Moved(0));
    cleanups.send(Step::Done);
    wait(&mut app);
    assert_eq!(app.header().in_bin, 20);
    mark(&mut app, "a");
    mark(&mut app, "b");
    app.press(Key::Rescan);
    assert_eq!(app.message(), Some("The rescan forgot 2 marks"));
    assert_eq!((app.marked(), app.header().in_bin), ((0, 0), 0));

    scans.list(0, vec![file("new", 5)]);
    wait(&mut app);
    mark(&mut app, "new");
    app.press(Key::Back);
    assert_eq!(app.message(), Some("Leaving the scan forgot 1 mark"));
    assert_eq!(app.marked(), (0, 0));
}

#[test]
fn marks_on_a_drive_that_is_gone_are_forgotten() {
    let drives = Rc::new(RefCell::new(vec![drive("C:", 1000), drive("D:", 500)]));
    let (mut app, scans, _) = app_with_cleanups(settings(), &drives);
    app.press(Key::Open);
    scans.list(0, vec![file("x", 5)]);
    scans.send(Message::Done);
    wait(&mut app);
    mark(&mut app, "x");
    app.press(Key::Back);
    assert_eq!(app.marked(), (1, 5));
    drives.borrow_mut().remove(0);
    app.press(Key::Rescan);
    assert_eq!(app.marked(), (0, 0));
}

#[test]
fn quitting_waits_for_the_item() {
    let (mut app, _scans, cleanups) = finished();
    start_moving(&mut app, &["a", "b"]);
    cleanups.send(Step::Moving(0));
    wait(&mut app);
    app.press(Key::Quit);
    assert!(cleanups.is_stopped());
    wait(&mut app);
    assert!(!app.wants_quit());
    assert!(app.is_busy() && app.panel().unwrap().is_stopping);
    cleanups.send(Step::Moved(0));
    cleanups.send(Step::Kept(1, "Not moved, because you stopped".into()));
    cleanups.send(Step::Done);
    wait(&mut app);
    assert!(app.wants_quit());
}

/// Otherwise storr could never be left again.
#[test]
fn a_cleanup_that_dies_does_not_go_on_forever() {
    let (mut app, _scans, cleanups) = finished();
    start_moving(&mut app, &["a", "b"]);
    cleanups.send(Step::Moved(0));
    cleanups.0.borrow_mut().clear();
    wait(&mut app);
    let panel = app.panel().unwrap();
    assert_eq!(panel.state, PanelState::Finished);
    assert!(matches!(panel.rows[1].result, Some(Err(_))));
    assert!(!app.is_busy());
}

#[test]
fn the_panel_takes_all_keys() {
    let (mut app, _scans, cleanups) = finished();
    mark(&mut app, "b");
    mark(&mut app, "a");
    app.press(Key::Review);
    let (tile, path) = (app.selected(), app.header().path);
    app.press(Key::Up);
    assert_eq!(app.panel().unwrap().selected, 0);
    app.press(Key::Down);
    app.press(Key::Down);
    assert_eq!(app.panel().unwrap().selected, 1);
    for key in [Key::Left, Key::Right, Key::SwitchSize, Key::Rescan] {
        app.press(key);
    }
    for (column, row) in [(0, 0), (99, 29), (50, 15)] {
        app.click(column, row);
        app.click(column, row);
    }
    app.climb(1);
    assert_eq!((app.selected(), app.header().path), (tile, path));
    assert!(!app.shows_file_size());
    app.press(Key::Back);
    assert!(app.panel().is_none());
    assert_eq!(app.marked().0, 2);

    app.press(Key::Review);
    app.press(Key::Open);
    cleanups.send(Step::Moving(0));
    wait(&mut app);
    app.press(Key::Mark);
    app.press(Key::Open);
    assert_eq!((app.marked().0, cleanups.count()), (2, 1));
    assert!(!cleanups.is_stopped());
    app.press(Key::Back);
    assert!(cleanups.is_stopped());
    assert!(app.panel().is_some());
}

#[test]
fn a_cleanup_that_cannot_start_says_why() {
    let (mut app, _scans, cleanups) = finished();
    mark(&mut app, "b");
    app.press(Key::Review);
    cleanups.1.set(true);
    app.press(Key::Open);
    assert_eq!(app.message(), Some("no more threads"));
    assert_eq!(app.panel().unwrap().state, PanelState::Review);
}

#[test]
fn the_panel_slides_in() {
    let (mut app, ..) = finished();
    mark(&mut app, "b");
    app.press(Key::Review);
    app.tick(FRAME);
    assert!(app.panel().unwrap().slide.value > 0.0 && app.is_busy());
    wait(&mut app);
    assert_eq!(app.panel().unwrap().slide.value, 0.0);
    assert!(!app.is_busy());
}
