//! Stand-ins for drives and scans, shared by the tests that drive the interface.
#![allow(dead_code)] // each test program uses only some of these

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{SyncSender, sync_channel};

use storr::drives::Drive;
use storr::entry::{Entry, EntryKind};
use storr::scanner::{DirId, Found, Message, Scan};
use storr::ui::app::{App, Settings};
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
    }
}

pub fn app_with(settings: Settings, drives: Vec<Drive>) -> (App, Scans) {
    app_with_changing(settings, &Rc::new(RefCell::new(drives)))
}

/// The drives can change while the app runs.
pub fn app_with_changing(settings: Settings, drives: &Rc<RefCell<Vec<Drive>>>) -> (App, Scans) {
    let scans = Scans::default();
    let started = scans.clone();
    let start = move |root: &Path| {
        let (sender, messages) = sync_channel(1000);
        started.0.borrow_mut().push((root.to_owned(), sender));
        Ok(Scan::from_messages(messages))
    };
    let drives = drives.clone();
    let list = move || drives.borrow().clone();
    let mut app = App::new(settings, Box::new(list), Box::new(start)).unwrap();
    app.resize(100, 30);
    (app, scans)
}

/// Long enough for everything to arrive and settle.
pub fn wait(app: &mut App) {
    for _ in 0..40 {
        app.tick(FRAME);
    }
}
