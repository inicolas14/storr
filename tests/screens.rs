//! Compares whole screens with the saved ones in `tests/screens`. After a wanted change, run with
//! `UPDATE_SCREENS=1` and look at the difference before saving it.

mod common;

use std::cell::RefCell;
use std::fs;
use std::path::{MAIN_SEPARATOR, Path};
use std::rc::Rc;

use common::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use storr::cleanup::Step;
use storr::scanner::Message;
use storr::ui::app::{App, Key, Settings, TileKey};
use storr::ui::draw::{FOOTER_ROWS, HEADER_ROWS, draw, levels_up_at};
use storr::ui::palette::Palette;

const GB: u64 = 1 << 30;

fn screen(app: &mut App, columns: u16, rows: u16, no_color: bool) -> Buffer {
    app.resize(columns, rows.saturating_sub(HEADER_ROWS + FOOTER_ROWS));
    redraw(app, columns, rows, no_color)
}

/// Draws what is there without settling a change of size.
fn redraw(app: &App, columns: u16, rows: u16, no_color: bool) -> Buffer {
    let mut buffer = Buffer::empty(Rect::new(0, 0, columns, rows));
    draw(app, &Palette::new(None, no_color), 0.0, &mut buffer);
    buffer
}

fn lines(buffer: &Buffer) -> Vec<String> {
    let area = buffer.area;
    let line = |y| {
        let symbols = (0..area.width).map(|x| buffer[(x, y)].symbol());
        let line = symbols.collect::<String>().trim_end().to_owned();
        if line.contains('│') {
            // The list of marks shows paths in the way of this system.
            return line.replace(MAIN_SEPARATOR, r"\");
        }
        line
    };
    (0..area.height).map(line).collect()
}

#[track_caller]
fn check(name: &str, buffer: &Buffer) {
    let file = Path::new("tests/screens").join(name).with_extension("txt");
    let actual = lines(buffer).join("\n") + "\n";
    if std::env::var_os("UPDATE_SCREENS").is_some() {
        fs::create_dir_all("tests/screens").unwrap();
        fs::write(&file, &actual).unwrap();
    }
    let expected = fs::read_to_string(&file)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        actual == expected,
        "{name} looks different:\n{actual}\nexpected:\n{expected}"
    );
}

fn games() -> (App, Scans) {
    let (app, scans, _) = games_with_cleanups();
    (app, scans)
}

fn games_with_cleanups() -> (App, Scans, Cleanups) {
    let drives = vec![drive("C: System", 383 * GB), drive("D: Games", 855 * GB)];
    let drives = Rc::new(RefCell::new(drives));
    let (mut app, scans, cleanups) = app_with_cleanups(settings(), &drives);
    app.press(Key::Open);
    scans.list(
        0,
        vec![
            folder("SteamLibrary", 1),
            folder("Videos", 2),
            file("backup.zip", 200 * GB),
            file("写真フォルダ", 41 * GB),
            file("notes\x1b[2J.txt", 30 * GB),
            file("a", 1),
            file("b", 1),
            file("c", 1),
        ],
    );
    scans.list(1, vec![file("big", 340 * GB)]);
    scans.list(2, vec![file("raw", 210 * GB)]);
    wait(&mut app);
    (app, scans, cleanups)
}

fn games_done() -> (App, Scans) {
    let (mut app, scans) = games();
    scans.send(Message::Done);
    wait(&mut app);
    (app, scans)
}

#[test]
fn drives() {
    let drives = vec![
        drive("C: System", 383 * GB),
        drive("D: Games", 855 * GB),
        drive("E: Backup", 562 * GB),
    ];
    let (mut app, _scans) = app_with(settings(), drives);
    check("drives", &screen(&mut app, 80, 24, false));
}

#[test]
fn folder_level() {
    let (mut app, _scans) = games_done();
    check("folder", &screen(&mut app, 120, 32, false));
}

/// One item with nearly everything leaves room for the names of the others, and says that its tile
/// is too small for that.
#[test]
fn one_huge_item() {
    let (mut app, scans) = app_with(settings(), vec![drive("D: Games", 1000 * GB)]);
    app.press(Key::Open);
    let large = [
        ("SteamLibrary", 900),
        ("Star Rail Games", 38),
        ("Battle.net", 22),
        ("Epic Games", 14),
        ("Dauntless", 9),
        ("Recordings", 6),
    ];
    let mut found: Vec<_> = large
        .iter()
        .map(|(name, size)| file(name, size * GB))
        .collect();
    found.extend((1..=20).map(|i| file(&format!("Small thing {i}"), GB / (i + 2))));
    scans.list(0, found);
    scans.send(Message::Done);
    wait(&mut app);
    check("huge-item", &screen(&mut app, 80, 24, false));

    let more = app.tiles().last().unwrap().rect.target();
    app.click((more.x / 2.0) as u16 + 1, (more.y / 2.0) as u16 + 1);
    assert_eq!(app.selected(), Some(TileKey::More));
    app.press(Key::Open);
    wait(&mut app);
    check("second-page", &screen(&mut app, 80, 24, false));
}

#[test]
fn scanning() {
    let (mut app, _scans) = games();
    check("scanning", &screen(&mut app, 80, 24, false));
}

#[test]
fn empty_folder() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 10)]);
    app.press(Key::Open);
    scans.list(0, vec![folder("empty", 1)]);
    scans.list(1, vec![]);
    scans.send(Message::Done);
    wait(&mut app);
    app.press(Key::Open);
    wait(&mut app);
    check("empty", &screen(&mut app, 80, 24, false));
}

#[test]
fn unreadable_drive() {
    let (mut app, scans) = app_with(settings(), vec![drive("C:", 10 * GB)]);
    app.press(Key::Open);
    scans.send(failed(0, "Access is denied. (os error 5)"));
    scans.send(Message::Done);
    wait(&mut app);
    check("unreadable", &screen(&mut app, 80, 24, false));
}

#[test]
fn too_small() {
    let (mut app, _scans) = games_done();
    check("too-small", &screen(&mut app, 29, 9, false));
}

#[test]
fn no_color() {
    let (mut app, _scans) = games_done();
    let buffer = screen(&mut app, 80, 24, true);
    check("no-color", &buffer);
    let colored = |cell: &ratatui::buffer::Cell| (cell.fg, cell.bg) != (Color::Reset, Color::Reset);
    assert!(!buffer.content.iter().any(colored));
}

#[test]
fn message() {
    let (mut app, _scans) = games_done();
    app.press(Key::Right);
    app.press(Key::Open);
    wait(&mut app);
    check("message", &screen(&mut app, 80, 24, false));
}

/// Finds the first character of a text on screen.
fn find(buffer: &Buffer, text: &str) -> (u16, u16) {
    for (y, line) in lines(buffer).iter().enumerate() {
        if let Some(at) = line.find(text) {
            return (line[..at].chars().count() as u16, y as u16);
        }
    }
    panic!("{text:?} is not on screen");
}

#[test]
fn colours_have_their_jobs() {
    let (mut app, _scans) = games_done();
    let buffer = screen(&mut app, 120, 32, false);
    let tile = |text: &str| {
        let (x, y) = find(&buffer, text);
        // Two rows below its name and size there is only the tile itself.
        (buffer[(x, y)].clone(), buffer[(x, y + 2)].fg)
    };
    let (selected, fill) = tile("SteamLibrary/");
    assert_eq!(fill, Color::LightMagenta);
    assert!(
        selected
            .modifier
            .contains(Modifier::BOLD | Modifier::REVERSED)
    );
    assert_eq!(tile("Videos/").1, Color::LightBlue); // 26%
    assert_eq!(tile("backup.zip").1, Color::Cyan); // 24%
}

/// The selection colour never touches a tile that is not selected, however far apart the old and
/// the new one are, and no name disappears on the way.
#[test]
fn only_the_selected_tile_changes_colour() {
    let (mut app, _scans) = games_done();
    screen(&mut app, 120, 32, false);
    wait(&mut app);
    let names = [
        "SteamLibrary/",
        "Videos/",
        "backup.zip",
        "写",
        "notes·",
        "+3",
    ];
    // The last item, across the others, and then back to the first.
    for index in [4, 0] {
        let to = app.tiles()[index].rect.target();
        let middle = |start: f64, length: f64| ((start + length / 2.0) / 2.0) as u16;
        app.click(middle(to.x, to.w), middle(to.y, to.h));
        assert_eq!(app.selected(), Some(app.tiles()[index].key));
        assert!(app.is_busy(), "its corners change shape");
        while app.is_busy() {
            let buffer = redraw(&app, 120, 32, false);
            for (x, y) in
                (HEADER_ROWS..32 - FOOTER_ROWS).flat_map(|y| (0..120).map(move |x| (x, y)))
            {
                let cell = &buffer[(x, y)];
                let has_colour = [cell.fg, cell.bg].contains(&Color::LightMagenta);
                let (px, py) = (f64::from(x) * 2.0, f64::from(y - HEADER_ROWS) * 2.0);
                let is_inside = |margin: f64| {
                    px + 2.0 > to.x + margin
                        && px < to.x + to.w - margin
                        && py + 2.0 > to.y + margin
                        && py < to.y + to.h - margin
                };
                assert!(!has_colour || is_inside(0.0), "coloured outside at {x},{y}");
                assert!(has_colour || !is_inside(6.0), "not coloured at {x},{y}");
            }
            names.iter().for_each(|name| {
                find(&buffer, name);
            });
            app.tick(0.012);
        }
    }
}

#[test]
fn nothing_dangerous_reaches_the_terminal() {
    let (mut app, _scans) = games_done();
    let buffer = screen(&mut app, 120, 32, false);
    find(&buffer, "notes·[2J.txt");
    let symbols = buffer.content.iter().map(|cell| cell.symbol());
    assert!(!symbols.flat_map(str::chars).any(char::is_control));
}

/// The tile for the rest gets narrow during a zoom. Then only the number stays, because "+1…"
/// would be wrong.
#[test]
fn a_narrow_more_tile_keeps_its_number() {
    let drives = ["C:", "D:", "E:", "F:", "G:", "H:"]
        .map(|name| drive(name, 1 << 40))
        .into();
    let (mut app, scans) = app_with(settings(), drives);
    app.press(Key::Open);
    let files = (0..1234).map(|i| file(&format!("f{i}"), 1 << (i % 30)));
    scans.list(0, files.collect());
    scans.send(Message::Done);
    screen(&mut app, 80, 24, false);
    wait(&mut app);
    let mut short = 0;
    app.press(Key::Back);
    while app.is_busy() {
        app.tick(0.002);
        let text = lines(&redraw(&app, 80, 24, false)).join("\n");
        let Some((_, label)) = text.split_once("█+") else {
            continue;
        };
        let after = label.trim_start_matches(|c: char| c.is_ascii_digit());
        if !after.starts_with(" more") {
            short += 1;
            assert!(!after.chars().take(5).any(|c| c == '…'), "{text}");
        }
    }
    assert!(short > 0, "it was never narrow");
}

/// A path of eight folders, on a drive called `C: System`.
fn deep() -> App {
    let (mut app, scans) = app_with(settings(), vec![drive("C: System", 10 * GB)]);
    app.press(Key::Open);
    for depth in 0..8 {
        let name = format!("a folder with number {depth}");
        scans.list(depth, vec![folder(&name, depth + 1)]);
        wait(&mut app);
        app.press(Key::Open);
    }
    app
}

fn line(app: &mut App, columns: u16, row: usize) -> String {
    lines(&screen(app, columns, 24, false))[row].clone()
}

#[test]
fn long_paths_keep_the_current_folder() {
    let mut app = deep();
    let path = line(&mut app, 80, 0);
    assert_eq!(
        path,
        r" ▐storr▌ ▐… \ a folder with number 6 \▐a folder with number 7▌"
    );
    let path = line(&mut app, 30, 0);
    assert_eq!(path, r" ▐storr▌ ▐… \▐a folder with…▌");
}

#[test]
fn the_path_uses_the_separator_of_the_system() {
    let linux = Settings {
        separator: '/',
        ..settings()
    };
    let (mut app, scans) = app_with(linux, vec![drive("/", 10 * GB)]);
    app.press(Key::Open);
    assert_eq!(line(&mut app, 80, 0), " ▐storr▌ ▐/▌");
    scans.list(0, vec![folder("home", 1)]);
    scans.list(1, vec![folder("me", 2)]);
    wait(&mut app);
    app.press(Key::Open);
    app.press(Key::Open);
    assert_eq!(line(&mut app, 80, 0), " ▐storr▌ ▐/ home /▐me▌");
}

/// Every tab leads to the folder it names, and storr's own name leads to the drives.
#[test]
fn tabs_lead_to_their_folders() {
    let mut app = deep();
    let window = (80, 24);
    let buffer = screen(&mut app, 80, 24, false);
    let at = |text| find(&buffer, text).0;
    for (text, levels) in [("storr", 9), ("a folder with number 6", 1)] {
        let (first, last) = (at(text), at(text) + text.len() as u16 - 1);
        for column in [first, last] {
            assert_eq!(levels_up_at(&app, window, column), Some(levels), "{text}");
        }
    }
    for column in [0, at("…"), at("number 7"), 79, 200] {
        assert_eq!(levels_up_at(&app, window, column), None, "{column}");
    }
    assert_eq!(levels_up_at(&app, (29, 24), at("storr")), None);

    app.climb(9);
    screen(&mut app, 80, 24, false);
    for column in 0..80 {
        assert_eq!(levels_up_at(&app, window, column), None);
    }
}

#[test]
fn the_current_folder_is_the_active_tab() {
    let mut app = deep();
    let buffer = screen(&mut app, 80, 24, false);
    let color = |text| buffer[find(&buffer, text)].fg;
    assert_eq!(color("a folder with number 7"), Color::LightBlue);
    assert_eq!(color("a folder with number 6"), Color::DarkGray);
    // No holes: the bar goes on between the names.
    let (start, end) = (
        find(&buffer, "…").0,
        find(&buffer, "a folder with number 7").0,
    );
    let is_bar = |x| [buffer[(x, 0)].fg, buffer[(x, 0)].bg].contains(&Color::DarkGray);
    assert!((start..end).all(is_bar));
}

#[test]
fn any_size_can_be_drawn() {
    let (mut app, _scans) = games();
    app.press(Key::Open);
    app.tick(0.05); // in the middle of a zoom
    let sizes = [0, 1, 2, 29, 30, 31, 45, 80, 211];
    for no_color in [false, true] {
        for columns in sizes {
            for rows in [0, 1, 5, 6, 10, 11, 57] {
                redraw(&app, columns, rows, no_color);
            }
        }
    }
    for columns in sizes {
        for rows in [0, 1, 9, 10, 11, 57] {
            screen(&mut app, columns, rows, false);
            app.press(Key::Back);
            app.tick(0.03);
            redraw(&app, columns, rows, false);
            app.press(Key::Open);
            app.tick(0.03);
            redraw(&app, columns, rows, false);
        }
    }
}

#[test]
fn every_key_has_its_own_place() {
    let (mut app, _scans) = games_done();
    assert_eq!(
        line(&mut app, 130, 23),
        " ▐↑▌ Up  ▐↓▌ Down  ▐←▌ Left  ▐→▌ Right  ▐ENTER▌ Open  ▐ESC▌ All drives  \
         ▐SPACE▌ Mark  ▐S▌ File size  ▐R▌ Rescan  ▐Q▌ Quit"
    );
    app.press(Key::SwitchSize);
    assert!(line(&mut app, 130, 23).contains("▐S▌ Disk space"));
    app.press(Key::Open);
    assert!(line(&mut app, 130, 23).contains("▐ESC▌ Up one folder"));
}

#[test]
fn the_footer_fits_narrow_windows() {
    let (mut app, _scans) = games_done();
    assert_eq!(
        line(&mut app, 80, 23),
        " ▐↑▌▐↓▌▐←▌▐→▌ Move  ▐ENTER▌ Open  ▐ESC▌ Back  ▐SPACE▌ Mark  ▐S▌ Size  ▐Q▌ Quit"
    );
    assert_eq!(line(&mut app, 30, 23), " ▐ENTER▌ Open  ▐Q▌ Quit");
    for columns in 30..200 {
        let footer = line(&mut app, columns, 23);
        assert!(footer.ends_with("▐Q▌ Quit"), "{columns}: {footer}");
    }
}

#[test]
fn the_footer_only_shows_keys_that_work() {
    let (mut app, _scans) = games_done();
    app.press(Key::Back);
    let footer = line(&mut app, 120, 23);
    assert!(!footer.contains("ESC") && !footer.contains("▐S▌"));
    assert!(footer.contains("▐R▌ Refresh"), "{footer}");
}

#[test]
fn keys_stand_out_on_a_quiet_bar() {
    let (mut app, _scans) = games_done();
    let buffer = screen(&mut app, 130, 32, false);
    let (x, y) = find(&buffer, "ESC");
    assert_eq!(buffer[(x, y)].fg, Color::LightBlue);
    assert!(buffer[(x, y)].modifier.contains(Modifier::BOLD));
    let action = &buffer[find(&buffer, "All drives")];
    assert_eq!(action.fg, Color::DarkGray);
    assert!(!action.modifier.contains(Modifier::BOLD));
    // The bar is as wide as the window, also behind the edges of the keys.
    let is_bar = |x| [buffer[(x, y)].fg, buffer[(x, y)].bg].contains(&Color::DarkGray);
    assert!([0, x - 1, x + 3, x + 4, 129].into_iter().all(is_bar));
}

/// Text in the background colour is written by reversing, which must not turn the edges inside out.
#[test]
fn edges_on_the_bar_are_not_reversed() {
    let mut app = deep();
    let buffer = screen(&mut app, 120, 32, false);
    for text in ["ENTER", "ESC", "a folder with number 7"] {
        let (x, y) = find(&buffer, text);
        let edge = &buffer[(x - 1, y)];
        assert_eq!(edge.symbol(), "▐");
        assert_eq!((edge.fg, edge.bg), (Color::LightBlue, Color::DarkGray));
        assert!(!edge.modifier.contains(Modifier::REVERSED), "{text}");
    }
}

/// Without colours there is no bar, so keys and the current folder have to stand out by themselves.
#[test]
fn keys_and_tabs_work_without_colours() {
    let mut app = deep();
    let buffer = screen(&mut app, 130, 32, true);
    let is_filled = |text| {
        let cell = &buffer[find(&buffer, text)];
        cell.modifier.contains(Modifier::REVERSED)
    };
    assert!(is_filled("ESC") && is_filled("a folder with number 7"));
    assert!(!is_filled("Up one folder") && !is_filled("a folder with number 6"));
}

/// While the selection glides, its colour must stay inside the tiles.
#[test]
fn gaps_stay_empty_while_moving() {
    let (mut app, _scans) = games_done();
    app.resize(80, 19);
    app.press(Key::Right);
    app.tick(0.05);
    let buffer = redraw(&app, 80, 24, false);
    let last_column = (3..22).map(|y| buffer[(79, y)].symbol());
    assert!(last_column.into_iter().all(|symbol| symbol == " "));
}

/// The same with a folder and two files marked, from the largest to the smallest.
fn marked() -> (App, Cleanups) {
    let (mut app, scans, cleanups) = games_with_cleanups();
    scans.send(Message::Done);
    screen(&mut app, 120, 32, false);
    wait(&mut app);
    for name in ["Videos", "backup.zip", "写真フォルダ"] {
        select(&mut app, name);
        app.press(Key::Mark);
    }
    wait(&mut app);
    (app, cleanups)
}

fn select(app: &mut App, name: &str) {
    let tile = app.tiles().iter().find(|tile| tile.name == name).unwrap();
    let (key, r) = (tile.key, tile.rect.target());
    if app.selected() != Some(key) {
        app.click((r.x / 2.0) as u16 + 1, (r.y / 2.0) as u16 + 1);
    }
    assert_eq!(app.selected(), Some(key));
}

fn reviewed() -> (App, Cleanups) {
    let (mut app, cleanups) = marked();
    app.press(Key::Review);
    wait(&mut app);
    (app, cleanups)
}

#[test]
fn marked_tiles() {
    let (mut app, _cleanups) = marked();
    check("marked", &screen(&mut app, 120, 32, false));
}

#[test]
fn review() {
    let (mut app, _cleanups) = reviewed();
    check("review", &screen(&mut app, 80, 24, false));
    check("review-no-color", &screen(&mut app, 80, 24, true));
}

#[test]
fn moving() {
    let (mut app, cleanups) = reviewed();
    app.press(Key::Open);
    cleanups.send(Step::Moving(0));
    cleanups.send(Step::Moved(0));
    cleanups.send(Step::Moving(1));
    wait(&mut app);
    check("moving", &screen(&mut app, 80, 24, false));
    app.press(Key::Back);
    let text = lines(&redraw(&app, 80, 24, false)).join("\n");
    assert!(text.contains("Stopping after this one"), "{text}");
}

#[test]
fn kept() {
    let (mut app, cleanups) = reviewed();
    app.press(Key::Open);
    cleanups.send(Step::Moved(0));
    cleanups.send(Step::Kept(1, "In use by another program".into()));
    cleanups.send(Step::Moved(2));
    cleanups.send(Step::Done);
    wait(&mut app);
    check("kept", &screen(&mut app, 80, 24, false));
}

#[test]
fn marked_tiles_are_yellow() {
    let (mut app, _cleanups) = marked();
    select(&mut app, "写真フォルダ");
    let buffer = screen(&mut app, 120, 32, false);
    let below = |text: &str| {
        let (x, y) = find(&buffer, text);
        buffer[(x, y + 2)].fg
    };
    assert_eq!(below("✓ Videos/"), Color::Yellow);
    assert_eq!(below("✓ backup.zip"), Color::Yellow);
    let (x, y) = find(&buffer, "✓ 写");
    assert_eq!(
        buffer[(x, y)].fg,
        Color::LightMagenta,
        "it is also selected"
    );
    assert_eq!(below("SteamLibrary/"), Color::LightBlue);

    // Everything in a marked folder goes with it.
    select(&mut app, "Videos");
    app.press(Key::Open);
    wait(&mut app);
    find(&redraw(&app, 120, 32, false), "✓ raw");
}

#[test]
fn marks_show_without_colour() {
    let (mut app, _cleanups) = marked();
    let buffer = screen(&mut app, 120, 32, true);
    find(&buffer, "✓ Videos/");
    find(&buffer, "✓ backup.zip");
}

/// Also while it is on its way. A tile that shows through would look like part of the list.
#[test]
fn the_panel_hides_what_is_behind_it() {
    let (mut app, _cleanups) = marked();
    app.press(Key::Review);
    let mut seen = 0;
    while app.is_busy() {
        app.tick(0.01);
        let buffer = redraw(&app, 120, 32, false);
        let rows = lines(&buffer);
        let bottom = 32 - FOOTER_ROWS;
        let Some(top) = rows.iter().position(|line| line.contains('╭')) else {
            continue;
        };
        seen += 1;
        let (left, _) = find(&buffer, "╭");
        let (right, _) = find(&buffer, "╮");
        let end = rows.iter().position(|line| line.contains('╰'));
        let end = end.map_or(bottom, |end| end as u16 + 1);
        assert!(end <= bottom);
        for y in top as u16..end {
            for x in left..=right {
                let cell = &buffer[(x, y)];
                let is_tile = [Color::Yellow, Color::LightBlue, Color::Cyan];
                assert!(!is_tile.contains(&cell.fg) && !is_tile.contains(&cell.bg));
                assert!(!"█▀▄".contains(cell.symbol()), "{x},{y}: {}", cell.symbol());
            }
        }
        find(&buffer, "ENTER");
    }
    assert!(seen > 5);
}

#[test]
fn the_end_of_a_path_stays_visible() {
    let (mut app, scans, _) = games_with_cleanups();
    app.press(Key::Rescan);
    scans.list(0, vec![folder("a folder with a rather long name", 1)]);
    let inner = "another folder with a rather long name";
    scans.list(1, vec![folder(inner, 2)]);
    scans.list(2, vec![file("windows.iso", 9 * GB)]);
    scans.send(Message::Done);
    screen(&mut app, 80, 24, false);
    for _ in 0..2 {
        wait(&mut app);
        app.press(Key::Open);
    }
    wait(&mut app);
    app.press(Key::Mark);
    app.press(Key::Review);
    wait(&mut app);
    let text = lines(&redraw(&app, 80, 24, false)).join("\n");
    let row = text
        .lines()
        .find(|line| line.contains("windows.iso") && line.contains('│'))
        .unwrap();
    assert!(row.contains(r"…\windows.iso"), "{row}");
    assert!(row.contains(r"D: Games\a folder"), "{row}");
}

/// More marks than fit, with the last one selected.
#[test]
fn long_lists_scroll() {
    let (mut app, scans, _) = games_with_cleanups();
    app.press(Key::Rescan);
    scans.list(
        0,
        (0..40)
            .map(|i| file(&format!("file{i:02}"), (90 - i) * GB))
            .collect(),
    );
    scans.send(Message::Done);
    screen(&mut app, 200, 60, false);
    wait(&mut app);
    for i in 0..40 {
        select(&mut app, &format!("file{i:02}"));
        app.press(Key::Mark);
    }
    app.press(Key::Review);
    let shown = |app: &mut App, steps: usize| {
        (0..steps).for_each(|_| app.press(Key::Down));
        lines(&screen(app, 80, 24, false)).join("\n")
    };
    let top = shown(&mut app, 0);
    assert!(top.contains("file00") && !top.contains("file39"));
    assert!(top.contains('▼') && !top.contains('▲'));
    let middle = shown(&mut app, 20);
    assert!(middle.contains("file20") && middle.contains('▼') && middle.contains('▲'));
    let bottom = shown(&mut app, 30);
    assert!(bottom.contains("file39") && !bottom.contains("file00"));
    assert!(!bottom.contains('▼') && bottom.contains('▲'));
    assert!(bottom.contains("40 items"));
}

#[test]
fn messages_show_in_the_panel() {
    let (mut app, _scans, _) = games_with_cleanups();
    select(&mut app, "backup.zip");
    app.press(Key::Mark);
    app.press(Key::Review);
    app.press(Key::Open);
    wait(&mut app);
    let text = lines(&screen(&mut app, 80, 24, false)).join("\n");
    let line = text.lines().find(|line| line.contains("The scan of"));
    assert!(
        line.unwrap()
            .contains("│ The scan of D: Games is still running"),
        "{text}"
    );
}

#[test]
fn the_status_line_counts_marks() {
    let (mut app, cleanups) = marked();
    let status = line(&mut app, 120, 1);
    assert!(status.contains("  ✓ 451 GB in 3 items marked"), "{status}");
    app.press(Key::Review);
    app.press(Key::Open);
    cleanups.send(Step::Moved(0));
    cleanups.send(Step::Moved(1));
    cleanups.send(Step::Kept(2, "In use".into()));
    cleanups.send(Step::Done);
    wait(&mut app);
    let status = line(&mut app, 120, 1);
    assert!(status.contains("✓ 41 GB in 1 item marked"), "{status}");
    assert!(status.contains("410 GB still in Recycle Bin"), "{status}");
    for columns in 30..120 {
        assert!(!line(&mut app, columns, 1).ends_with('✓'));
    }
}

#[test]
fn the_footer_offers_what_works() {
    let (mut app, _scans) = games_done();
    let (mut marked, cleanups) = marked();
    let arrows = " ▐↑▌ Up  ▐↓▌ Down  ▐←▌ Left  ▐→▌ Right  ▐ENTER▌ Open  ▐ESC▌";
    assert_eq!(
        line(&mut app, 120, 23),
        format!("{arrows} Back  ▐SPACE▌ Mark  ▐S▌ Size  ▐R▌ Rescan  ▐Q▌ Quit")
    );
    assert_eq!(
        line(&mut marked, 120, 23),
        format!("{arrows} Back  ▐SPACE▌ Unmark  ▐D▌ Review  ▐S▌ Size  ▐Q▌ Quit")
    );
    assert_eq!(
        line(&mut marked, 150, 23),
        format!(
            "{arrows} All drives  ▐SPACE▌ Unmark  ▐D▌ Review  ▐S▌ File size  ▐R▌ Rescan  ▐Q▌ Quit"
        )
    );
    assert_eq!(
        line(&mut marked, 80, 23),
        " ▐↑▌▐↓▌▐←▌▐→▌ Move  ▐ENTER▌ Open  ▐ESC▌ Back  ▐D▌ Review  ▐Q▌ Quit"
    );

    let mut app = marked;
    app.press(Key::Review);
    assert_eq!(
        line(&mut app, 120, 23),
        " ▐↑▌ Up  ▐↓▌ Down  ▐SPACE▌ Unmark  ▐ENTER▌ Move to Recycle Bin  ▐ESC▌ Close  ▐Q▌ Quit"
    );
    for columns in 30..200 {
        let footer = line(&mut app, columns, 23);
        assert!(footer.contains("▐ENTER▌ Move"), "{columns}: {footer}");
        assert!(footer.contains("▐ESC▌ Close"), "{columns}: {footer}");
    }
    app.press(Key::Open);
    assert_eq!(
        line(&mut app, 120, 23),
        " ▐ESC▌ Stop after this one  ▐Q▌ Quit"
    );
    cleanups.send(Step::Kept(0, "In use".into()));
    cleanups.send(Step::Done);
    wait(&mut app);
    assert_eq!(
        line(&mut app, 120, 23),
        " ▐↑▌ Up  ▐↓▌ Down  ▐ESC▌ Close  ▐Q▌ Quit"
    );
}

#[test]
fn the_panel_fits_every_window() {
    let (mut app, cleanups) = marked();
    app.press(Key::Review);
    let draw_all = |app: &mut App| {
        for no_color in [false, true] {
            for columns in [0, 1, 29, 30, 31, 45, 80, 211] {
                for rows in [0, 1, 9, 10, 11, 14, 57] {
                    app.tick(0.002);
                    redraw(app, columns, rows, no_color);
                    screen(app, columns, rows, no_color);
                }
            }
        }
        // Even in the smallest window, the selected item and the total can be seen.
        let text = lines(&screen(app, 30, 10, false)).join("\n");
        assert!(text.contains('╭') && text.contains('╰'), "{text}");
        text
    };
    let text = draw_all(&mut app);
    assert!(
        text.contains("Videos") && text.contains("451 GB in 3 items"),
        "{text}"
    );
    app.press(Key::Open);
    cleanups.send(Step::Moving(0));
    draw_all(&mut app);
    cleanups.send(Step::Kept(0, "In use by another program".into()));
    cleanups.send(Step::Done);
    draw_all(&mut app);
}
