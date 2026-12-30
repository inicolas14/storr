//! Stand-ins for drives and scans, shared by the tests that drive the interface.
#![allow(dead_code)] // each test program uses only some of these

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, SyncSender, channel, sync_channel};

use storr::cleanup::identity::ItemId;
use storr::cleanup::{Cleanup, Step, Target};
use storr::drives::Drive;
use storr::entry::{Entry, EntryKind};
use storr::scanner::{DirId, Found, Message, Scan};
use storr::ui::app::{Actions, App, Settings};
use storr::ui::text::Units;

pub const FRAME: f64 = 0.016;

type StartedScan = (PathBuf, SyncSender<Message>);

/// Scans that report exactly what a test sends.
#[derive(Clone, Default)]
pub struct Scans(pub Rc<RefCell<Vec<StartedScan>>>);

impl Scans {
    pub fn count(&self) -> usize {
        self.0.borrow().len()
    }

    pub fn send(&self, message: Message) {
        let scans = self.0.borrow();
        scans.last().unwrap().1.send(message).unwrap();
    }

    pub fn list(&self, dir: u32, found: Vec<Found>) {
        self.send(listed(dir, found));
    }

    pub fn is_cancelled(&self, scan: usize) -> bool {
        self.0.borrow()[scan].1.send(Message::Done).is_err()
    }
}

pub struct StartedCleanup {
    pub targets: Vec<Target>,
    steps: Sender<Step>,
    stop: Arc<AtomicBool>,
}

/// Clean-ups that report exactly what a test sends. They cannot start if the flag is set.
#[derive(Clone, Default)]
pub struct Cleanups(pub Rc<RefCell<Vec<StartedCleanup>>>, pub Rc<Cell<bool>>);

impl Cleanups {
    pub fn count(&self) -> usize {
        self.0.borrow().len()
    }

    /// The names of what the last one is to move.
    pub fn targets(&self) -> Vec<String> {
        let started = self.0.borrow();
        let paths = started.last().unwrap().targets.iter();
        paths
            .map(|t| t.path.file_name().unwrap().to_string_lossy().into())
            .collect()
    }

    pub fn send(&self, step: Step) {
        self.0.borrow().last().unwrap().steps.send(step).unwrap();
    }

    pub fn is_stopped(&self) -> bool {
        self.0.borrow().last().unwrap().stop.load(Ordering::Relaxed)
    }

    pub fn start(&self, targets: Vec<Target>) -> std::io::Result<Cleanup> {
        if self.1.get() {
            return Err(std::io::Error::other("no more threads"));
        }
        let (sender, steps) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.0.borrow_mut().push(StartedCleanup {
            targets,
            steps: sender,
            stop: stop.clone(),
        });
        Ok(Cleanup::from_steps(steps, stop))
    }
}

/// What [`check`] says about an item with this name.
pub fn id_of(name: &str) -> ItemId {
    let file = name.bytes().fold(7, |id, byte| id * 31 + u128::from(byte));
    ItemId { volume: 1, file }
}

/// Lets everything be marked, unless its name starts with `stay`.
pub fn check(path: &Path, _: EntryKind) -> Result<ItemId, String> {
    let name = path.file_name().unwrap().to_string_lossy();
    if name.starts_with("stay") {
        return Err("This has to stay".into());
    }
    let cut: String = name.chars().take(20).collect();
    Ok(id_of(&cut))
}

pub fn listed(dir: u32, found: Vec<Found>) -> Message {
    Message::Listed {
        dir: DirId(dir),
        found,
        problem: None,
    }
}

pub fn failed(dir: u32, reason: &str) -> Message {
    Message::Listed {
        dir: DirId(dir),
        found: vec![],
        problem: Some(reason.into()),
    }
}

pub fn found(name: &str, kind: EntryKind, on_disk: u64, dir: Option<u32>) -> Found {
    let entry = Entry {
        name: name.into(),
        kind,
        apparent: on_disk * 3,
        on_disk,
        key: None,
    };
    Found {
        entry,
        dir: dir.map(DirId),
    }
}

pub fn file(name: &str, size: u64) -> Found {
    found(name, EntryKind::File, size, None)
}

pub fn folder(name: &str, id: u32) -> Found {
    found(name, EntryKind::Dir, 0, Some(id))
}

pub fn drive(name: &str, used: u64) -> Drive {
    Drive {
        name: name.into(),
        root: name.into(),
        used,
        total: used * 2,
    }
}

pub fn settings() -> Settings {
    Settings {
        motion: true,
        start: None,
        units: Units::Windows,
        separator: '\\',
        bin: "Recycle Bin",
    }
}

pub fn app_with(settings: Settings, drives: Vec<Drive>) -> (App, Scans) {
    app_with_changing(settings, &Rc::new(RefCell::new(drives)))
}

/// The drives can change while the app runs.
pub fn app_with_changing(settings: Settings, drives: &Rc<RefCell<Vec<Drive>>>) -> (App, Scans) {
    let (app, scans, _) = app_with_cleanups(settings, drives);
    (app, scans)
}

/// For apps that need no control over their scans and clean-ups.
pub fn actions(
    list_drives: impl Fn() -> Vec<Drive> + 'static,
    start_scan: impl Fn(&Path) -> std::io::Result<Scan> + 'static,
) -> Actions {
    let cleaner = Cleanups::default();
    Actions {
        list_drives: Box::new(list_drives),
        start_scan: Box::new(start_scan),
        check: Box::new(check),
        clean_up: Box::new(move |targets| cleaner.start(targets)),
    }
}

pub fn app_with_cleanups(
    settings: Settings,
    drives: &Rc<RefCell<Vec<Drive>>>,
) -> (App, Scans, Cleanups) {
    let cleanups = Cleanups::default();
    let cleaner = cleanups.clone();
    let scans = Scans::default();
    let started = scans.clone();
    let start = move |root: &Path| {
        let (sender, messages) = sync_channel(1000);
        started.0.borrow_mut().push((root.to_owned(), sender));
        Ok(Scan::from_messages(messages))
    };
    let drives = drives.clone();
    let list = move || drives.borrow().clone();
    let actions = Actions {
        clean_up: Box::new(move |targets| cleaner.start(targets)),
        ..actions(list, start)
    };
    let mut app = App::new(settings, actions).unwrap();
    app.resize(100, 30);
    (app, scans, cleanups)
}

/// Long enough for everything to arrive and settle.
pub fn wait(app: &mut App) {
    for _ in 0..40 {
        app.tick(FRAME);
    }
}
