//! Drives the interface without a terminal or a disk.

mod common;

use std::cell::RefCell;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{channel, sync_channel};

use common::*;
use storr::cleanup::{Cleanup, Step, Target};
use storr::drives::Drive;
use storr::entry::{Entry, EntryKind};
use storr::listing::Lister;
use storr::scanner::{Message, Scan, scan_with};
use storr::ui::app::{Actions, App, Key, Notice, Progress, Settings, TileKey};
use storr::ui::layout::Rect;

/// Two drives, the first of them opened, with folder `a` (60, holding `a1` with 50 and a file) and
/// file `b` (40).
fn opened() -> (App, Scans) {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 1000), drive("D:", 500)]);
    app.press(Key::Open);
    scans.list(0, vec![folder("a", 1), file("b", 40)]);
    scans.list(1, vec![folder("a1", 2), file("a2", 10)]);
    scans.list(2, vec![file("deep", 50)]);
    wait(&mut app);
    (app, scans)
}

fn finished() -> (App, Scans) {
    let (mut app, scans) = opened();
    scans.send(Message::Done);
    wait(&mut app);
    (app, scans)
}

fn names(app: &App) -> Vec<String> {
    let names = app.tiles().iter().map(|t| t.name.to_string_lossy());
    names.map(|n| n.into_owned()).collect()
}

fn selected(app: &App) -> String {
    let key = app.selected().expect("nothing is selected");
    let tile = app.tiles().iter().find(|t| t.key == key).unwrap();
    tile.name.to_string_lossy().into_owned()
}

fn path(app: &App) -> Vec<String> {
    let path = app.header().path;
    path.iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

fn target(app: &App, name: &str) -> Rect {
    let tile = app.tiles().iter().find(|t| t.name == OsStr::new(name));
    tile.unwrap().rect.target()
}

/// Clicks in the middle of a tile.
fn click(app: &mut App, name: &str) {
    let r = target(app, name);
    app.click(
        ((r.x + r.w / 2.0) / 2.0) as u16,
        ((r.y + r.h / 2.0) / 2.0) as u16,
    );
}

fn all_still(app: &App) -> bool {
    app.tiles()
        .iter()
        .all(|t| t.rect.is_still() && t.corner.is_still())
        && app.zoom().is_none()
}

#[test]
fn starts_with_drives_without_scanning() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 100), drive("D:", 300)]);
    wait(&mut app);

    assert_eq!(names(&app), ["D:", "C:"]);
    assert_eq!(app.tiles()[0].share, 0.75);
    assert_eq!(app.tiles()[0].size, 300);
    assert_eq!(path(&app), ["Drives"]);
    assert_eq!((app.header().total, app.header().items), (400, 2));
    assert_eq!(app.header().progress, Progress::None);
    assert_eq!(scans.count(), 0);
}

#[test]
fn opening_a_drive_scans_it() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 1000), drive("D:", 500)]);
    assert_eq!(selected(&app), "C:");
    app.press(Key::Open);

    assert_eq!(scans.count(), 1);
    assert_eq!(scans.0.borrow()[0].0, Path::new("C:"));
    assert_eq!(path(&app), ["C:"]);
    assert!(app.tiles().is_empty());
    assert!(app.notice().is_none(), "nothing is known yet");

    scans.list(0, vec![folder("a", 1), file("b", 40), file("c", 20)]);
    app.tick(FRAME);
    assert_eq!(names(&app)[..2], ["b", "c"]);

    scans.list(1, vec![file("big", 90)]);
    wait(&mut app);
    assert_eq!(names(&app), ["a", "b", "c"]);
    assert_eq!((app.header().total, app.header().items), (150, 3));
    assert!(app.tiles()[0].is_folder && !app.tiles()[1].is_folder);
}

#[test]
fn going_up_cancels_an_unfinished_scan() {
    let (mut app, scans) = opened();
    app.press(Key::Back);

    assert_eq!(path(&app), ["Drives"]);
    assert_eq!(selected(&app), "C:");
    assert!(scans.is_cancelled(0));

    app.press(Key::Open);
    assert_eq!(scans.count(), 2);
    assert!(app.tiles().is_empty());
}

#[test]
fn moving_around_does_not_cancel_a_scan() {
    let (mut app, scans) = opened();
    app.press(Key::Open);
    app.press(Key::Back);
    app.press(Key::Open);

    scans.list(0, vec![]); // fails if the scan was cancelled
    assert_eq!(path(&app), ["C:", "a"]);
}

#[test]
fn any_folder_in_the_path_can_be_reached() {
    let (mut app, _scans) = finished();
    app.press(Key::Open);
    app.press(Key::Open);
    assert_eq!(path(&app), ["C:", "a", "a1"]);
    app.climb(0);
    assert_eq!(path(&app), ["C:", "a", "a1"]);

    app.climb(2);
    assert!(app.zoom().is_some_and(|zoom| !zoom.inward));
    assert_eq!(
        (path(&app), selected(&app)),
        (vec!["C:".into()], "a".into())
    );

    app.press(Key::Open);
    app.climb(9); // more than there are
    assert_eq!(selected(&app), "C:");
    assert!(app.is_among_drives());
    app.climb(1);
    assert!(app.is_among_drives());
}

#[test]
fn climbing_out_cancels_an_unfinished_scan() {
    let (mut app, scans) = opened();
    app.press(Key::Open);
    app.climb(2);
    assert!(app.is_among_drives() && scans.is_cancelled(0));
}

/// The label of a drive is not part of its path.
#[test]
fn paths_start_with_the_drive_letter() {
    let system = Drive {
        root: r"C:\".into(),
        ..drive("C: System", 1000)
    };
    let (mut app, _scans) = app_with(settings(), vec![system]);
    assert_eq!(names(&app), ["C: System"]);
    app.press(Key::Open);
    assert_eq!(path(&app), ["C:"]);

    let linux = Settings {
        separator: '/',
        ..settings()
    };
    let (mut app, _scans) = app_with(linux, vec![drive("/", 1000)]);
    app.press(Key::Open);
    assert_eq!(path(&app), ["/"]);
}

#[test]
fn finished_scans_are_kept() {
    let (mut app, scans) = finished();
    let before = names(&app);
    app.press(Key::Back);
    wait(&mut app);
    app.press(Key::Open);
    wait(&mut app);

    assert_eq!(scans.count(), 1);
    assert_eq!(names(&app), before);
}

#[test]
fn selection_is_remembered() {
    let (mut app, _scans) = finished();
    assert_eq!(selected(&app), "a");
    app.press(Key::Open);
    assert_eq!(names(&app), ["a1", "a2"]);
    click(&mut app, "a2");
    assert_eq!(selected(&app), "a2");

    app.press(Key::Back);
    assert_eq!(selected(&app), "a");
    app.press(Key::Open);
    assert_eq!(selected(&app), "a2");
}

#[test]
fn selection_survives_a_growing_scan() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 1 << 40)]);
    app.press(Key::Open);
    let mut found = vec![file("x", 100), file("y", 90)];
    found.extend((1..60).map(|i| folder(&format!("later{i}"), i)));
    scans.list(0, found);
    wait(&mut app);
    click(&mut app, "y");

    scans.list(1, vec![file("big", 500)]);
    wait(&mut app);
    assert_eq!(names(&app)[..3], ["later1", "x", "y"]);
    assert_eq!(selected(&app), "y");

    // Too small to draw for a while, but not forgotten.
    app.press(Key::SwitchSize);
    for i in 2..60 {
        scans.list(i, vec![file("enormous", 1 << 30)]);
    }
    wait(&mut app);
    assert_eq!(app.selected(), Some(TileKey::More));
    app.resize(100, 31);
    assert_eq!(app.selected(), Some(TileKey::More));
}

#[test]
fn the_largest_is_selected_until_the_user_chooses() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 1 << 40)]);
    app.press(Key::Open);
    scans.list(0, vec![file("first", 100), folder("x", 1), folder("y", 2)]);
    wait(&mut app);
    assert_eq!(selected(&app), "first");
    scans.list(1, vec![file("f", 500)]);
    wait(&mut app);
    assert_eq!(selected(&app), "x");

    // Once the scan is over, nothing moves by itself.
    scans.list(2, vec![file("f", 600)]);
    scans.send(Message::Done);
    wait(&mut app);
    assert_eq!(selected(&app), "y");
    app.press(Key::SwitchSize);
    assert_eq!(selected(&app), "y");
}

#[test]
fn arrows_move_to_the_neighbour() {
    // Four equal drives: A over B on the left, C over D on the right.
    let drives = ["A:", "B:", "C:", "D:"].map(|name| drive(name, 100));
    let (mut app, _scans) = app_with(settings(), drives.into());
    let mut go = |key, expected: &str| {
        app.press(key);
        assert_eq!(selected(&app), expected);
    };
    go(Key::Left, "A:");
    go(Key::Up, "A:");
    go(Key::Right, "C:");
    go(Key::Right, "C:");
    go(Key::Down, "D:");
    go(Key::Down, "D:");
    go(Key::Left, "B:");
    go(Key::Up, "A:");

    // One drive on the left; next to it a tall one above a short one.
    let drives = vec![drive("A:", 600), drive("B:", 300), drive("C:", 100)];
    let (mut app, _scans) = app_with(settings(), drives);
    let mut go = |key, expected: &str| {
        app.press(key);
        assert_eq!(selected(&app), expected);
    };
    go(Key::Right, "B:");
    go(Key::Down, "C:");
    go(Key::Left, "A:");
}

#[test]
fn clicking_selects_then_opens() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 100), drive("D:", 100)]);
    wait(&mut app);
    click(&mut app, "D:");
    assert_eq!(selected(&app), "D:");
    assert_eq!(scans.count(), 0);

    // The last column is the gap to the right of the rightmost tile.
    app.click(99, 10);
    app.click(5000, 5000);
    assert_eq!((selected(&app).as_str(), scans.count()), ("D:", 0));

    click(&mut app, "D:");
    assert_eq!(path(&app), ["D:"]);
}

#[test]
fn keys_work_mid_animation() {
    let (mut app, _scans) = finished();
    app.press(Key::Open);
    app.tick(FRAME);
    assert!(app.zoom().is_some_and(|zoom| zoom.inward));
    app.press(Key::Open);
    assert_eq!(path(&app), ["C:", "a", "a1"]);

    app.press(Key::Back);
    app.tick(FRAME);
    assert!(app.zoom().is_some_and(|zoom| !zoom.inward));
    app.press(Key::Back);
    assert_eq!(path(&app), ["C:"]);
}

#[test]
fn zooming_starts_and_ends_at_the_tile() {
    let (mut app, _scans) = finished();
    let tile = target(&app, "a");
    app.press(Key::Open);
    let zoom = app.zoom().unwrap();
    assert_eq!(zoom.rect.now(), tile);
    assert_eq!((zoom.rect.target().w, zoom.rect.target().h), (200.0, 60.0));
    assert_eq!(zoom.others.len(), 2);
    wait(&mut app);
    assert!(app.zoom().is_none());

    app.press(Key::Back);
    assert_eq!(app.zoom().unwrap().rect.target(), tile);
}

#[test]
fn switching_size_uses_file_size() {
    let (mut app, _scans) = finished();
    app.press(Key::SwitchSize);
    assert_eq!(app.header().total, 300);
    assert!(app.header().shows_file_size);
    assert_eq!(app.tiles()[0].size, 180);

    app.press(Key::SwitchSize);
    assert_eq!(app.header().total, 100);
    assert!(!app.header().shows_file_size);
    assert_eq!(app.tiles()[0].size, 60);
}

#[test]
fn rescan_starts_over() {
    let (mut app, scans) = finished();
    app.press(Key::Open);
    app.press(Key::Rescan);

    assert_eq!(scans.count(), 2);
    assert_eq!(scans.0.borrow()[1].0, Path::new("C:"));
    assert_eq!(path(&app), ["C:"]);
    assert!(app.tiles().is_empty());

    scans.list(0, vec![file("new", 5)]);
    wait(&mut app);
    assert_eq!(names(&app), ["new"]);
    app.press(Key::Rescan);
    assert!(scans.is_cancelled(1));
}

/// Freed space must not be reported as space that storr cannot see.
#[test]
fn rescan_asks_for_used_space_again() {
    let drives = Rc::new(RefCell::new(vec![drive("C:", 1000), drive("D:", 500)]));
    let (mut app, scans) = app_with_changing(settings(), &drives);
    app.press(Key::Open);
    scans.list(0, vec![file("keep", 500), file("junk", 500)]);
    scans.send(Message::Done);
    wait(&mut app);
    assert_eq!(app.header().not_visible, None);

    drives.borrow_mut()[0].used = 500;
    app.press(Key::Rescan);
    scans.list(0, vec![file("keep", 500)]);
    scans.send(Message::Done);
    wait(&mut app);
    assert_eq!(app.header().not_visible, None);
    app.press(Key::Back);
    assert_eq!(app.header().total, 1000);
}

#[test]
fn rescan_among_drives_lists_them_again() {
    let drives = Rc::new(RefCell::new(vec![drive("C:", 300), drive("D:", 200)]));
    let (mut app, scans) = app_with_changing(settings(), &drives);
    click(&mut app, "D:");

    *drives.borrow_mut() = vec![drive("A:", 100), drive("D:", 250)];
    app.press(Key::Rescan);
    assert_eq!(names(&app), ["D:", "A:"]);
    assert_eq!((app.header().total, app.header().items), (350, 2));
    assert_eq!(selected(&app), "D:");
    assert_eq!(scans.count(), 0);

    click(&mut app, "A:");
    app.press(Key::Open);
    assert_eq!(scans.0.borrow()[0].0, Path::new("A:"));
    drives.borrow_mut().clear();
    app.press(Key::Back);
    app.press(Key::Rescan);
    assert_eq!(app.notice(), Some(Notice::NoDrives));
}

/// Going up once too often must not cost a long scan.
#[test]
fn the_starting_folder_stays_among_the_drives() {
    let start = Some(PathBuf::from("some/folder"));
    let settings = Settings {
        start,
        ..settings()
    };
    let (mut app, scans) = app_with(settings, vec![drive("C:", 1000)]);
    scans.list(0, vec![file("f", 400)]);
    scans.send(Message::Done);
    wait(&mut app);

    app.press(Key::Back);
    assert_eq!(names(&app), ["C:", "some/folder"]);
    assert_eq!(selected(&app), "some/folder");
    assert_eq!(
        app.header().total,
        1000,
        "the folder may be on one of the drives"
    );
    app.press(Key::Rescan);
    assert_eq!(names(&app), ["C:", "some/folder"]);
    app.press(Key::Open);
    assert_eq!((names(&app), scans.count()), (vec!["f".into()], 1));
}

/// A new scan can number its items differently.
#[test]
fn a_new_scan_does_not_reuse_old_selections() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 1000)]);
    app.press(Key::Open);
    scans.list(0, vec![folder("a", 1), file("b", 1)]);
    scans.list(1, vec![file("a1", 50), file("a2", 40), file("a3", 30)]);
    wait(&mut app);
    app.press(Key::Open);
    click(&mut app, "a2");
    app.press(Key::Back);
    app.press(Key::Back);

    app.press(Key::Open);
    scans.list(0, vec![folder("a", 1), file("b", 1)]);
    scans.list(1, vec![file("a1", 50), file("a3", 30), file("a2", 40)]);
    wait(&mut app);
    app.press(Key::Open);
    assert_eq!(selected(&app), "a1", "the largest, as in any new scan");
}

#[test]
fn progress_never_says_100_early() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 1000)]);
    app.press(Key::Open);
    assert_eq!(app.header().progress, Progress::Percent(0));
    scans.list(0, vec![folder("a", 1), file("f", 500)]);
    wait(&mut app);
    assert_eq!(app.header().progress, Progress::Percent(50));
    scans.list(1, vec![file("f", 900)]);
    wait(&mut app);
    assert_eq!(app.header().progress, Progress::Percent(99));
    scans.send(Message::Done);
    wait(&mut app);
    assert_eq!(app.header().progress, Progress::None);
}

#[test]
fn a_plain_folder_counts_files() {
    let start = Some(PathBuf::from("some/folder"));
    let (mut app, scans) = app_with(
        Settings {
            start,
            ..settings()
        },
        vec![drive("C:", 1000)],
    );
    scans.list(0, vec![file("a", 1), file("b", 1), folder("c", 1)]);
    wait(&mut app);
    assert_eq!(app.header().progress, Progress::Files(2));
    scans.list(1, vec![]);
    scans.send(Message::Done);
    wait(&mut app);
    assert_eq!(app.header().progress, Progress::None);
    assert_eq!(app.header().not_visible, None);
}

#[test]
fn not_visible_needs_a_finished_drive() {
    let (mut app, scans) = opened(); // finds 100 of 1000
    assert_eq!(app.header().not_visible, None);
    scans.send(Message::Done);
    wait(&mut app);
    assert_eq!(app.header().not_visible, Some(900));
    app.press(Key::Open);
    assert_eq!(app.header().not_visible, None);

    let (mut app, scans) = app_with(settings(), vec![drive("C:", 1000)]);
    app.press(Key::Open);
    scans.list(0, vec![file("f", 991)]);
    scans.send(Message::Done);
    wait(&mut app);
    assert_eq!(
        app.header().not_visible,
        None,
        "less than 1% is not worth mentioning"
    );
}

#[test]
fn unreadable_drive_says_why() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 1000)]);
    app.press(Key::Open);
    scans.send(failed(0, "Access is denied."));
    scans.send(Message::Done);
    wait(&mut app);

    let expected = Notice::Unreadable("Access is denied.".into());
    assert_eq!(app.notice(), Some(expected));
    assert_eq!(app.header().unread, 1);
}

#[test]
fn a_drive_that_is_gone_says_why_and_can_be_retried() {
    let start = |_: &Path| Err(io::Error::other("The device is not ready."));
    let mut app = App::new(settings(), actions(|| vec![drive("F:", 10)], start)).unwrap();
    app.resize(100, 30);
    app.press(Key::Open);

    let expected = Some(Notice::Unreadable("The device is not ready.".into()));
    assert_eq!(app.notice(), expected);
    assert_eq!(app.header().progress, Progress::None);
    app.press(Key::Rescan);
    assert_eq!(app.notice(), expected);
    app.press(Key::Back);
    assert_eq!(app.notice(), None);
    app.press(Key::Open);
    assert_eq!(app.notice(), expected);
}

#[test]
fn empty_folder_says_so() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 1000)]);
    app.press(Key::Open);
    scans.list(0, vec![folder("empty", 1), folder("locked", 2)]);
    wait(&mut app);
    app.resize(100, 30);
    scans.list(1, vec![]);
    scans.send(failed(2, "denied"));
    scans.send(Message::Done);
    wait(&mut app);
    // Both are empty, but that is not the same as an empty folder.
    assert_eq!(names(&app), ["empty", "locked"]);
    assert_eq!(app.notice(), None);

    app.press(Key::Rescan);
    scans.list(0, vec![folder("only", 1)]);
    scans.list(1, vec![]);
    wait(&mut app);
    app.press(Key::Open);
    assert_eq!(app.notice(), None, "it may only not have been read yet");
    scans.send(Message::Done);
    wait(&mut app);
    assert_eq!(app.notice(), Some(Notice::Empty));
}

#[test]
fn no_drives_says_so() {
    let (app, _scans) = app_with(settings(), vec![]);
    assert_eq!(app.notice(), Some(Notice::NoDrives));
}

#[test]
fn opening_a_file_explains() {
    let (mut app, _scans) = finished();
    click(&mut app, "b");
    app.press(Key::Open);
    assert_eq!(app.message(), Some("That's a file, nothing to open"));
    assert_eq!(path(&app).len(), 1);
    for _ in 0..34 {
        app.tick(0.1);
    }
    assert!(app.message().is_some());
    app.tick(0.2);
    assert_eq!(app.message(), None);
}

/// One big item and 60 folders, each a bit smaller than the one before.
fn crowded() -> (App, Scans) {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 1 << 40)]);
    app.press(Key::Open);
    let mut found = vec![file("big", 100_000)];
    found.extend((1..=60).map(|i| folder(&format!("f{i}"), i)));
    scans.list(0, found);
    for i in 1..=60 {
        scans.list(i, vec![file("inside", 200 - u64::from(i))]);
    }
    scans.send(Message::Done);
    wait(&mut app);
    (app, scans)
}

fn open_more(app: &mut App) {
    let name = names(app).into_iter().find(|name| name.starts_with('+'));
    click(app, &name.expect("everything is shown"));
    app.press(Key::Open);
    wait(app);
}

#[test]
fn more_opens_the_next_page() {
    let (mut app, _scans) = crowded();
    let first = names(&app);
    assert_eq!((app.header().page, app.header().to_scale), (1, false));

    open_more(&mut app);
    assert_eq!(app.header().page, 2);
    assert_eq!(app.message(), None);
    assert_eq!(path(&app), ["C:"]);
    assert_eq!(
        app.header().items,
        61,
        "these still describe the whole folder"
    );
    let second = names(&app);
    assert!(second.iter().all(|name| !first.contains(name)));
    assert_eq!(
        second[0],
        format!("f{}", first.len() - 1),
        "the next largest"
    );
    assert!(app.tiles()[0].share < 0.01, "of the whole folder");
    assert_eq!(selected(&app), second[0]);

    app.press(Key::Back);
    assert_eq!((app.header().page, names(&app)), (1, first));
    assert_eq!(app.selected(), Some(TileKey::More));
    app.press(Key::Back);
    assert!(app.is_among_drives());
}

#[test]
fn every_item_is_on_some_page() {
    let (mut app, _scans) = crowded();
    let mut found = Vec::new();
    for _ in 0..61 {
        let names = names(&app);
        let is_last = !names.iter().any(|name| name.starts_with('+'));
        found.extend(names.into_iter().filter(|name| !name.starts_with('+')));
        if is_last {
            break;
        }
        open_more(&mut app);
    }
    assert!(app.header().page > 2);
    found.sort();
    found.dedup();
    assert_eq!(found.len(), 61);
}

#[test]
fn going_up_returns_to_the_right_page() {
    let (mut app, _scans) = crowded();
    open_more(&mut app);
    let name = names(&app)[2].clone();
    click(&mut app, &name);
    app.press(Key::Open);
    assert_eq!((app.header().page, path(&app).len()), (1, 2));

    app.press(Key::Back);
    assert_eq!((app.header().page, selected(&app)), (2, name.clone()));

    // In a larger window it can be on another page.
    app.press(Key::Open);
    app.resize(400, 100);
    app.press(Key::Back);
    assert_eq!((app.header().page, selected(&app)), (1, name));
}

#[test]
fn pages_follow_the_window() {
    let (mut app, _scans) = crowded();
    open_more(&mut app);
    app.resize(0, 0);
    app.resize(100, 30);
    assert_eq!(app.header().page, 2);

    app.resize(400, 100);
    assert_eq!(app.header().page, 1, "everything fits on the first one");
    assert_eq!(app.tiles().len(), 61);
}

#[test]
fn drives_have_pages_too() {
    let drives = (1..=60)
        .map(|i| drive(&format!("/mnt/{i}"), 100 + i))
        .collect();
    let (mut app, _scans) = app_with(settings(), drives);
    open_more(&mut app);
    assert_eq!((app.header().page, app.is_among_drives()), (2, true));
    assert!(app.can_go_back());
    app.press(Key::Back);
    assert_eq!((app.header().page, app.can_go_back()), (1, false));
}

#[test]
fn links_and_other_drives_explain_themselves() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 1000)]);
    app.press(Key::Open);
    scans.list(0, vec![found("link", EntryKind::Link, 0, None)]);
    wait(&mut app);
    app.press(Key::Open);
    assert_eq!(
        app.message(),
        Some("That's a link, storr doesn't follow those")
    );

    app.press(Key::Rescan);
    scans.list(0, vec![found("mount", EntryKind::Mount, 0, None)]);
    wait(&mut app);
    app.press(Key::Open);
    assert_eq!(
        app.message(),
        Some("Another drive is mounted here, storr stays on this one")
    );
}

#[test]
fn starts_at_a_path() {
    let start = Some(PathBuf::from("some/folder"));
    let (mut app, scans) = app_with(
        Settings {
            start,
            ..settings()
        },
        vec![drive("C:", 1000)],
    );
    assert_eq!(scans.count(), 1);
    assert_eq!(scans.0.borrow()[0].0, Path::new("some/folder"));
    assert_eq!(path(&app), ["some/folder"]);

    app.press(Key::Back);
    assert!(scans.is_cancelled(0));

    let broken = |_: &Path| Err(io::ErrorKind::NotFound.into());
    let start = Some(PathBuf::from("missing"));
    let result = App::new(
        Settings {
            start,
            ..settings()
        },
        actions(Vec::new, broken),
    );
    assert_eq!(result.err().unwrap().kind(), io::ErrorKind::NotFound);
}

#[test]
fn starting_at_a_drive_is_like_opening_it() {
    let start = Some(PathBuf::from("D:"));
    let drives = vec![drive("C:", 1000), drive("D:", 500)];
    let (mut app, scans) = app_with(
        Settings {
            start,
            ..settings()
        },
        drives,
    );
    scans.send(Message::Done);
    wait(&mut app);
    app.press(Key::Back);
    assert_eq!(selected(&app), "D:");
    app.press(Key::Open);
    assert_eq!(scans.count(), 1);
}

#[test]
fn idle_means_no_redraw() {
    let (mut app, scans) = opened();
    assert!(app.needs_redraw() && app.needs_redraw(), "scanning");
    scans.send(Message::Done);
    wait(&mut app);
    assert!(
        app.needs_redraw(),
        "the last frame has to show the end result"
    );
    assert!(!app.needs_redraw());
    app.tick(0.25);
    assert!(!app.needs_redraw());

    app.press(Key::Right);
    assert!(app.needs_redraw());
    wait(&mut app);
    app.needs_redraw();
    assert!(!app.needs_redraw());

    app.press(Key::Open); // shows a message, which has to disappear by itself
    app.needs_redraw();
    app.tick(4.0);
    assert!(app.needs_redraw());
    assert!(!app.needs_redraw());
}

#[test]
fn a_scan_that_dies_does_not_stay_busy() {
    let (mut app, scans) = opened();
    scans.0.borrow_mut().clear(); // no `Done`, and nobody left to send it
    wait(&mut app);
    app.needs_redraw();
    assert!(!app.needs_redraw());
    assert_eq!(app.header().progress, Progress::None);
}

#[test]
fn without_motion_everything_jumps() {
    let quiet = Settings {
        motion: false,
        ..settings()
    };
    let (mut app, scans) = app_with(quiet, vec![drive("C:", 1000), drive("D:", 500)]);
    app.press(Key::Open);
    scans.list(0, vec![folder("a", 1), file("b", 40), file("c", 30)]);
    scans.list(1, vec![file("a2", 60)]);
    app.tick(FRAME);
    for key in [
        Key::Right,
        Key::Down,
        Key::Left,
        Key::SwitchSize,
        Key::Open,
        Key::Back,
    ] {
        app.press(key);
        assert!(all_still(&app), "after {key:?}");
    }
}

#[test]
fn resizing_keeps_the_selection() {
    let (mut app, _scans) = finished();
    click(&mut app, "b");
    app.press(Key::Up);
    click(&mut app, "b");
    for (columns, rows) in [(0, 0), (1, 1), (0, 9), (400, 1), (100, 30)] {
        app.resize(columns, rows);
        app.tick(FRAME);
        assert_eq!(app.notice(), None);
    }
    assert_eq!(selected(&app), "b");

    app.press(Key::Back);
    app.tick(FRAME);
    app.resize(1, 1); // in the middle of a zoom
    app.resize(100, 30);
    assert!(all_still(&app));
    assert_eq!(selected(&app), "C:");
}

/// Four folders in every folder, down to six levels, and some files. Only two levels on drives
/// other than `C:`.
struct DeepDisk;
impl Lister for DeepDisk {
    fn list(&self, dir: &Path, out: &mut Vec<Entry>) -> io::Result<()> {
        // "C:" is the top, and every level adds a separator and two characters.
        let level = (dir.as_os_str().len() - 2) / 3;
        if dir.ends_with("d3") {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let levels = if dir.starts_with("C:") { 6 } else { 2 };
        let folders = if level < levels { 4 } else { 0 };
        out.extend((0..folders).map(|i| folder(&format!("d{i}"), 0).entry));
        out.extend((0..30u64).map(|i| file(&format!("f{i}"), i.pow(5) + 1).entry));
        Ok(())
    }
}

/// A clean-up in which every third item stays.
fn some_stay(targets: Vec<Target>) -> io::Result<Cleanup> {
    let (sender, steps) = channel();
    for i in 0..targets.len() {
        sender.send(Step::Moving(i)).unwrap();
        let step = match i % 3 {
            2 => Step::Kept(i, "In use".into()),
            _ => Step::Moved(i),
        };
        sender.send(step).unwrap();
    }
    sender.send(Step::Done).unwrap();
    Ok(Cleanup::from_steps(steps, Arc::default()))
}

#[test]
fn random_input_never_panics() {
    let start = |root: &Path| {
        let scan = scan_with(root.to_owned(), Arc::new(DeepDisk), 4)?;
        if root == Path::new("C:") {
            return Ok(scan);
        }
        // These scans are always finished, so that cleaning up does not depend on luck.
        let (sender, messages) = sync_channel(1000);
        for message in scan.messages.iter() {
            let is_last = matches!(message, Message::Done);
            sender.send(message).unwrap();
            if is_last {
                break;
            }
        }
        Ok(Scan::from_messages(messages))
    };
    let drives = || vec![drive("C:", 1 << 40), drive("D:", 1 << 40), drive("E:", 0)];
    let actions = Actions {
        clean_up: Box::new(some_stay),
        ..actions(drives, start)
    };
    let mut app = App::new(settings(), actions).unwrap();
    let mut seed = 0x5EED_u64;
    let mut below = move |limit: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % limit
    };
    let keys = [
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Open,
        Key::Open,
        Key::Open,
        Key::Back,
        Key::SwitchSize,
        Key::Rescan,
        Key::Mark,
        Key::Mark,
        Key::Review,
    ];
    let sizes = [
        (0, 0),
        (1, 1),
        (30, 5),
        (80, 19),
        (120, 27),
        (211, 52),
        (3, 60),
    ];
    let (mut deepest, mut most_in_bin, mut most_marked) = (0, 0, 0);
    for _ in 0..20_000 {
        match below(100) {
            0..=1 => {
                let (columns, rows) = sizes[below(sizes.len() as u64) as usize];
                app.resize(columns, rows);
            }
            2..=20 => app.click(below(220) as u16, below(60) as u16),
            21 => app.climb(below(5) as usize),
            22..=50 => app.press(keys[below(keys.len() as u64) as usize]),
            _ => app.tick(FRAME),
        }
        let header = app.header();
        deepest = deepest.max(header.path.len());
        most_in_bin = most_in_bin.max(header.in_bin);
        most_marked = most_marked.max(app.marked().0);
        assert!(app.panel().is_none_or(|p| p.selected < p.rows.len()));
        app.notice();
        assert!(app.tiles().len() <= 102);
        if let Some(key) = app.selected() {
            assert!(app.tiles().iter().any(|t| t.key == key));
        }
    }
    assert!(deepest >= 3, "hardly moved");
    assert!(most_in_bin > 0 && most_marked > 1, "hardly cleaned up");
}

#[test]
fn quit_is_asked_for() {
    let (mut app, _scans) = app_with(settings(), vec![drive("C:", 1)]);
    assert!(!app.wants_quit());
    app.press(Key::Quit);
    assert!(app.wants_quit());
}
