//! The `storr` program: reads options, owns the terminal and runs the main loop.

use std::ffi::OsString;
use std::io::{self, BufWriter, IsTerminal, Stdout, stdout};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{env, panic, thread};

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::crossterm::{ExecutableCommand, execute};
use storr::cleanup::protected::Protected;
use storr::cleanup::{check, start as clean_up};
use storr::drives::{Drive, drives};
use storr::listing::normalize_root;
use storr::scanner::{default_threads, scan};
use storr::ui::app::{Actions, App, Key, Settings};
use storr::ui::ask::terminal_colors;
use storr::ui::draw::{FOOTER_ROWS, HEADER_ROWS, draw, levels_up_at};
use storr::ui::palette::Palette;
use storr::ui::text::{Units, clean};

const HELP: &str = "\
See what is filling your drives, as a treemap in your terminal.

Usage: storr [OPTIONS] [PATH]

  PATH           Scan this folder or drive. Without it, storr shows your drives.

Options:
      --no-motion  Turn animations off
  -h, --help       Show this help
  -V, --version    Show the version

Keys:
  Arrows or hjkl   Move
  Enter            Open
  Esc, Backspace   Go up one folder, or back one page
  Space            Mark or unmark
  d                Review what is marked, and move it to the {bin}
  s                Switch between space on disk and file size
  r                Rescan, or refresh the list of drives
  q                Quit

Click a tile to select it, and again to open it. Click a folder in the path to go there.
Set NO_COLOR to turn colours off.

storr never deletes. It moves what you confirm to the {bin}.
";

/// What people on this system call it.
const BIN: &str = if cfg!(windows) {
    "Recycle Bin"
} else {
    "Trash"
};

/// How long the terminal may take to say which colours it uses.
const COLOR_LIMIT: Duration = Duration::from_millis(100);

/// How long to ignore keys after a terminal missed that limit. Its answer may still arrive, and
/// would look like someone typing.
const LATE_ANSWER: Duration = Duration::from_secs(1);

/// How long to wait for keys while something moves, and while nothing does.
const FRAME: Duration = Duration::from_millis(12);
const IDLE: Duration = Duration::from_millis(250);

fn main() -> ExitCode {
    let (path, motion) = match parse(env::args_os().skip(1)) {
        Ok(Request::Run { path, motion }) => (path, motion),
        Ok(Request::Help) => {
            print!("{}", HELP.replace("{bin}", BIN));
            return ExitCode::SUCCESS;
        }
        Ok(Request::Version) => {
            println!("storr {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(problem) => {
            eprintln!("{}\nTry 'storr --help'.", clean(problem.as_ref()));
            return ExitCode::from(2);
        }
    };
    match run(path.as_deref(), motion) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            // It can hold a path, and paths can hold anything.
            eprintln!("{}", clean(problem.as_ref()));
            ExitCode::FAILURE
        }
    }
}

#[derive(Debug, PartialEq)]
enum Request {
    Run { path: Option<PathBuf>, motion: bool },
    Help,
    Version,
}

fn parse(arguments: impl Iterator<Item = OsString>) -> Result<Request, String> {
    let (mut path, mut motion, mut only_paths) = (None, true, false);
    for argument in arguments {
        match argument.to_str() {
            Some("--") if !only_paths => only_paths = true,
            Some("--no-motion") if !only_paths => motion = false,
            Some("-h" | "--help") if !only_paths => return Ok(Request::Help),
            Some("-V" | "--version") if !only_paths => return Ok(Request::Version),
            Some(option) if !only_paths && option.starts_with('-') => {
                return Err(format!("unknown option {option}"));
            }
            Some("") => return Err("the path is empty".into()),
            _ if path.is_some() => {
                return Err(format!(
                    "only one path is possible, so not also {}",
                    argument.display()
                ));
            }
            _ => path = Some(PathBuf::from(argument)),
        }
    }
    Ok(Request::Run { path, motion })
}

fn run(path: Option<&Path>, motion: bool) -> Result<(), String> {
    let start = path.map(|path| start_at(path, &drives()));
    let cannot_scan = |error: io::Error| {
        format!(
            "cannot scan {}: {error}",
            path.unwrap_or(Path::new("")).display()
        )
    };
    let start = start.transpose().map_err(cannot_scan)?;
    if !stdout().is_terminal() {
        return Err("storr needs a terminal to draw in".into());
    }
    let settings = Settings {
        motion,
        start,
        units: Units::here(),
        separator: MAIN_SEPARATOR,
        bin: BIN,
    };
    // Before the screen changes, so that a problem is shown the normal way.
    let protected = Protected::here();
    let actions = Actions {
        list_drives: Box::new(drives),
        start_scan: Box::new(|root| scan(root, default_threads())),
        check: Box::new(move |path, kind| check(path, kind, &protected)),
        clean_up: Box::new(clean_up),
    };
    let app = App::new(settings, actions).map_err(cannot_scan)?;
    show(app, motion).map_err(|error| format!("cannot use this terminal: {error}"))
}

/// The folder to start in. If that is a whole drive, exactly as it appears in the list of drives.
fn start_at(path: &Path, drives: &[Drive]) -> io::Result<PathBuf> {
    let root = normalize_root(path)?;
    let is_same = |drive: &&Drive| normalize_root(&drive.root).is_ok_and(|other| other == root);
    Ok(match drives.iter().find(is_same) {
        Some(drive) => drive.root.clone(),
        None => root,
    })
}

/// The terminal in full screen mode. Dropping it brings back what was there before.
struct Screen(Terminal<CrosstermBackend<BufWriter<Stdout>>>);

impl Screen {
    fn open() -> io::Result<Self> {
        restore_after_a_crash();
        let buffered = BufWriter::with_capacity(1 << 16, stdout());
        // From here on, dropping it cleans up, also if something below fails.
        let screen = Self(Terminal::new(CrosstermBackend::new(buffered))?);
        IS_OPEN.store(true, Ordering::SeqCst);
        enable_raw_mode()?;
        stdout().execute(EnterAlternateScreen)?;
        Ok(screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        restore();
    }
}

/// True while the terminal is in our hands.
static IS_OPEN: AtomicBool = AtomicBool::new(false);

/// Only acts once. A second time could wipe the report of a crash off the screen.
fn restore() {
    if !IS_OPEN.swap(false, Ordering::SeqCst) {
        return;
    }
    // One failure should not stop the rest, and there is nowhere to report it.
    let _ = execute!(stdout(), DisableMouseCapture);
    let _ = execute!(stdout(), LeaveAlternateScreen, Show);
    let _ = disable_raw_mode();
}

fn restore_after_a_crash() {
    let main_thread = thread::current().id();
    let report = panic::take_hook();
    panic::set_hook(Box::new(move |crash| {
        // Scanning threads recover by themselves, and the folder is listed as unreadable. A report
        // would only end up in the middle of the screen.
        if thread::current().id() == main_thread {
            restore();
            report(crash);
        }
    }));
}

fn show(mut app: App, motion: bool) -> io::Result<()> {
    let mut screen = Screen::open()?;
    let asked = Instant::now();
    let no_color = env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
    let colors = if no_color {
        None
    } else {
        terminal_colors(COLOR_LIMIT)
    };
    let is_late = !no_color && colors.is_none() && asked.elapsed() >= COLOR_LIMIT;
    let palette = Palette::new(colors.as_ref(), no_color);
    // Only now, because the mouse would interfere with the answer.
    stdout().execute(EnableMouseCapture)?;

    let started = Instant::now();
    let mut last = started;
    let mut window = screen.0.size()?;
    let resize = |app: &mut App, columns, rows: u16| {
        app.resize(columns, rows.saturating_sub(HEADER_ROWS + FOOTER_ROWS));
    };
    resize(&mut app, window.width, window.height);
    let mut redraw = true;
    while !app.wants_quit() {
        advance(&mut app, &mut last);
        if app.needs_redraw() || redraw {
            let clock = if motion {
                started.elapsed().as_secs_f64()
            } else {
                0.0
            };
            screen
                .0
                .draw(|frame| draw(&app, &palette, clock, frame.buffer_mut()))?;
            redraw = false;
        }
        let mut wait = if app.is_busy() { FRAME } else { IDLE };
        while event::poll(wait)? {
            wait = Duration::ZERO;
            let event = event::read()?;
            // Movement that starts now must not be ahead by the time spent waiting.
            advance(&mut app, &mut last);
            match event {
                Event::Key(_) if is_late && started.elapsed() < LATE_ANSWER => {}
                Event::Key(event) => {
                    if let Some(key) = key(event) {
                        app.press(key);
                    }
                }
                Event::Mouse(event) => match clicked(event, window.height) {
                    Some(Place::Path(column)) => {
                        let window = (window.width, window.height);
                        if let Some(levels) = levels_up_at(&app, window, column) {
                            app.climb(levels);
                        }
                    }
                    Some(Place::Treemap(column, row)) => app.click(column, row),
                    None => {}
                },
                Event::Resize(columns, rows) => {
                    (window.width, window.height) = (columns, rows);
                    resize(&mut app, columns, rows);
                    redraw = true;
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn advance(app: &mut App, last: &mut Instant) {
    let now = Instant::now();
    app.tick((now - *last).as_secs_f64());
    *last = now;
}

fn key(event: KeyEvent) -> Option<Key> {
    if event.kind == KeyEventKind::Release {
        return None;
    }
    if event
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        let is_ctrl_c =
            event.code == KeyCode::Char('c') && event.modifiers == KeyModifiers::CONTROL;
        return is_ctrl_c.then_some(Key::Quit);
    }
    let code = match event.code {
        // Caps Lock should not make a difference.
        KeyCode::Char(c) => KeyCode::Char(c.to_ascii_lowercase()),
        code => code,
    };
    Some(match code {
        KeyCode::Left | KeyCode::Char('h') => Key::Left,
        KeyCode::Down | KeyCode::Char('j') => Key::Down,
        KeyCode::Up | KeyCode::Char('k') => Key::Up,
        KeyCode::Right | KeyCode::Char('l') => Key::Right,
        KeyCode::Enter => Key::Open,
        KeyCode::Backspace | KeyCode::Esc => Key::Back,
        KeyCode::Char('s') => Key::SwitchSize,
        KeyCode::Char('r') => Key::Rescan,
        KeyCode::Char(' ') => Key::Mark,
        KeyCode::Char('d') => Key::Review,
        KeyCode::Char('q') => Key::Quit,
        _ => return None,
    })
}

/// Something that can be clicked, with the column and the row in it.
#[derive(Debug, PartialEq)]
enum Place {
    Path(u16),
    Treemap(u16, u16),
}

fn clicked(event: MouseEvent, window_rows: u16) -> Option<Place> {
    if event.kind != MouseEventKind::Down(MouseButton::Left) {
        return None;
    }
    let treemap = HEADER_ROWS..window_rows.saturating_sub(FOOTER_ROWS);
    match event.row {
        0 => Some(Place::Path(event.column)),
        row if treemap.contains(&row) => Some(Place::Treemap(event.column, row - HEADER_ROWS)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(arguments: &[&str]) -> Result<Request, String> {
        parse(arguments.iter().map(OsString::from))
    }

    #[test]
    fn options_are_read() {
        let run = |path: Option<&str>, motion| {
            let path = path.map(PathBuf::from);
            Ok(Request::Run { path, motion })
        };
        assert_eq!(parsed(&[]), run(None, true));
        assert_eq!(parsed(&["D:"]), run(Some("D:"), true));
        assert_eq!(parsed(&["--no-motion", "a b"]), run(Some("a b"), false));
        assert_eq!(parsed(&["a", "--no-motion"]), run(Some("a"), false));
        assert_eq!(parsed(&["--", "--help"]), run(Some("--help"), true));
        assert_eq!(parsed(&["a", "-h"]), Ok(Request::Help));
        assert_eq!(parsed(&["-V"]), Ok(Request::Version));
        assert!(parsed(&["--colour"]).unwrap_err().contains("--colour"));
        assert!(parsed(&["a", "b"]).unwrap_err().contains('b'));
        assert!(parsed(&[""]).is_err());
    }

    #[test]
    fn keys_have_their_jobs() {
        let plain = |code| key(KeyEvent::new(code, KeyModifiers::NONE));
        for (code, expected) in [
            (KeyCode::Left, Key::Left),
            (KeyCode::Char('h'), Key::Left),
            (KeyCode::Char('j'), Key::Down),
            (KeyCode::Char('k'), Key::Up),
            (KeyCode::Char('l'), Key::Right),
            (KeyCode::Enter, Key::Open),
            (KeyCode::Backspace, Key::Back),
            (KeyCode::Esc, Key::Back),
            (KeyCode::Char('s'), Key::SwitchSize),
            (KeyCode::Char('r'), Key::Rescan),
            (KeyCode::Char(' '), Key::Mark),
            (KeyCode::Char('d'), Key::Review),
            (KeyCode::Char('q'), Key::Quit),
            (KeyCode::Char('Q'), Key::Quit), // Caps Lock
        ] {
            assert_eq!(plain(code), Some(expected), "{code:?}");
        }
        assert_eq!(plain(KeyCode::Char('x')), None);

        let control = |c| key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
        assert_eq!(control('c'), Some(Key::Quit));
        assert_eq!(control('s'), None);
        let released = KeyEventKind::Release;
        let event = KeyEvent::new_with_kind(KeyCode::Enter, KeyModifiers::NONE, released);
        assert_eq!(key(event), None);
    }

    #[test]
    fn clicks_count_on_the_path_and_inside_the_treemap() {
        let at = |row, kind| {
            let event = MouseEvent {
                kind,
                column: 7,
                row,
                modifiers: KeyModifiers::NONE,
            };
            clicked(event, 24)
        };
        let left = MouseEventKind::Down(MouseButton::Left);
        assert_eq!(at(0, left), Some(Place::Path(7)));
        assert_eq!(at(1, left), None);
        assert_eq!(at(2, left), None);
        assert_eq!(at(3, left), Some(Place::Treemap(7, 0)));
        assert_eq!(at(21, left), Some(Place::Treemap(7, 18)));
        assert_eq!(at(22, left), None);
        assert_eq!(at(10, MouseEventKind::Down(MouseButton::Right)), None);
        assert_eq!(at(10, MouseEventKind::Moved), None);
    }
}
