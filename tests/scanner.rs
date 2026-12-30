use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use storr::entry::{Entry, EntryKind};
use storr::listing::Lister;
use storr::scanner::{DirId, Message, Scan, scan, scan_with};
use storr::tree::Tree;
use tempfile::tempdir;

fn entry(name: &str, kind: EntryKind) -> Entry {
    Entry {
        name: name.into(),
        kind,
        apparent: 1,
        on_disk: 1,
        key: None,
    }
}

/// A made-up disk that remembers which folders were opened.
#[derive(Default)]
struct FakeDisk {
    folders: HashMap<PathBuf, Vec<Entry>>,
    broken: HashMap<PathBuf, io::ErrorKind>,
    opened: Mutex<Vec<PathBuf>>,
}

impl Lister for FakeDisk {
    fn list(&self, dir: &Path, out: &mut Vec<Entry>) -> io::Result<()> {
        self.opened.lock().unwrap().push(dir.to_owned());
        if let Some(kind) = self.broken.get(dir) {
            return Err((*kind).into());
        }
        out.extend(self.folders[dir].iter().cloned());
        Ok(())
    }
}

impl FakeDisk {
    /// The root, 7 folders in it, and 6 folders in each of those: 50 in all, with a file in each.
    fn with_50_folders() -> Self {
        let mut disk = FakeDisk::default();
        let mut add = |path: PathBuf, subfolders: usize| {
            let mut entries = vec![entry("file", EntryKind::File)];
            entries.extend((0..subfolders).map(|i| entry(&format!("d{i}"), EntryKind::Dir)));
            disk.folders.insert(path, entries);
        };
        add("root".into(), 7);
        for a in 0..7 {
            let path = Path::new("root").join(format!("d{a}"));
            for b in 0..6 {
                add(path.join(format!("d{b}")), 0);
            }
            add(path, 6);
        }
        assert_eq!(disk.folders.len(), 50);
        disk
    }
}

#[derive(Default)]
struct Outcome {
    listed: Vec<PathBuf>,
    failed: Vec<(PathBuf, String)>,
}

/// Reads a scan to its end, checking that folders are announced before they are reported on.
fn finish(scan: Scan) -> Outcome {
    let mut paths = HashMap::from([(DirId(0), PathBuf::from("root"))]);
    let mut outcome = Outcome::default();
    while let Message::Listed {
        dir,
        found,
        problem,
    } = scan.messages.recv().expect("ended without Done")
    {
        let path = paths
            .get(&dir)
            .expect("listed before it was announced")
            .clone();
        for item in found {
            assert_eq!(item.dir.is_some(), item.entry.kind == EntryKind::Dir);
            if let Some(id) = item.dir {
                assert!(paths.insert(id, path.join(&item.entry.name)).is_none());
            }
        }
        match problem {
            None => outcome.listed.push(path),
            Some(reason) => outcome.failed.push((path, reason)),
        }
    }
    assert!(scan.messages.recv().is_err(), "something followed Done");
    outcome.listed.sort();
    outcome.failed.sort();
    outcome
}

fn sorted(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut paths: Vec<_> = paths.into_iter().collect();
    paths.sort();
    paths
}

#[test]
fn lists_every_folder_once() {
    let disk = Arc::new(FakeDisk::with_50_folders());

    let outcome = finish(scan_with("root".into(), disk.clone(), 8).unwrap());

    assert_eq!(outcome.listed, sorted(disk.folders.keys().cloned()));
    assert!(outcome.failed.is_empty());
    assert_eq!(disk.opened.lock().unwrap().len(), 50);
}

#[test]
fn one_thread_works() {
    let disk = Arc::new(FakeDisk::with_50_folders());

    let outcome = finish(scan_with("root".into(), disk.clone(), 1).unwrap());

    assert_eq!(outcome.listed, sorted(disk.folders.keys().cloned()));
}

#[test]
fn parents_arrive_before_children() {
    let disk = Arc::new(FakeDisk::with_50_folders());
    for _ in 0..200 {
        finish(scan_with("root".into(), disk.clone(), 8).unwrap()); // `finish` checks the order
    }
}

#[test]
fn failure_does_not_stop_the_scan() {
    let mut disk = FakeDisk::with_50_folders();
    let denied = Path::new("root").join("d0").join("d1");
    let gone = Path::new("root").join("d3").join("d2");
    disk.broken
        .insert(denied.clone(), io::ErrorKind::PermissionDenied);
    disk.broken.insert(gone.clone(), io::ErrorKind::NotFound);

    let outcome = finish(scan_with("root".into(), Arc::new(disk), 8).unwrap());

    assert_eq!(outcome.listed.len(), 48);
    let reason = |kind: io::ErrorKind| io::Error::from(kind).to_string();
    assert_eq!(
        outcome.failed,
        [
            (denied, reason(io::ErrorKind::PermissionDenied)),
            (gone, reason(io::ErrorKind::NotFound))
        ]
    );
}

#[test]
fn unreadable_root_still_finishes() {
    let mut disk = FakeDisk::default();
    disk.broken
        .insert("root".into(), io::ErrorKind::PermissionDenied);

    let outcome = finish(scan_with("root".into(), Arc::new(disk), 4).unwrap());

    assert!(outcome.listed.is_empty());
    assert_eq!(outcome.failed.len(), 1);
}

#[test]
fn links_and_mounts_are_not_opened() {
    let mut disk = FakeDisk::default();
    let kinds = [
        EntryKind::Link,
        EntryKind::Mount,
        EntryKind::Other,
        EntryKind::File,
    ];
    let entries = kinds
        .iter()
        .map(|kind| entry(&format!("{kind:?}"), *kind))
        .collect();
    disk.folders.insert("root".into(), entries);
    let disk = Arc::new(disk);

    finish(scan_with("root".into(), disk.clone(), 4).unwrap());

    assert_eq!(*disk.opened.lock().unwrap(), [PathBuf::from("root")]);
}

/// Every folder holds three more, forever.
#[derive(Default)]
struct EndlessDisk(AtomicUsize);
impl Lister for EndlessDisk {
    fn list(&self, _: &Path, out: &mut Vec<Entry>) -> io::Result<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        out.extend(["a", "b", "c"].map(|name| entry(name, EntryKind::Dir)));
        Ok(())
    }
}

#[test]
fn dropping_a_scan_stops_it() {
    let disk = Arc::new(EndlessDisk::default());
    let scan = scan_with("root".into(), disk.clone(), 8).unwrap();
    let ids: HashSet<DirId> = (0..10)
        .map(|_| match scan.messages.recv().unwrap() {
            Message::Listed { dir, .. } => dir,
            _ => panic!("an endless scan cannot fail or finish"),
        })
        .collect();
    assert_eq!(ids.len(), 10);

    drop(scan);

    let deadline = Instant::now() + Duration::from_secs(1);
    // Each worker holds the disk while it runs, so one owner left means they have all stopped.
    while Arc::strong_count(&disk) > 1 {
        assert!(
            Instant::now() < deadline,
            "still scanning a second after being dropped"
        );
        sleep(Duration::from_millis(5));
    }
}

#[test]
fn bad_root_is_an_error() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, "x").unwrap();

    let error = |path: &Path| scan(path, 2).err().expect("should not start").kind();

    assert_eq!(error(&dir.path().join("missing")), io::ErrorKind::NotFound);
    assert_eq!(error(&file), io::ErrorKind::NotADirectory);
}

/// Lists one file and one folder at the top, then runs into trouble.
struct TroubledDisk(fn() -> io::Result<()>);
impl Lister for TroubledDisk {
    fn list(&self, dir: &Path, out: &mut Vec<Entry>) -> io::Result<()> {
        if dir == Path::new("root") {
            out.extend([entry("file", EntryKind::File), entry("sub", EntryKind::Dir)]);
            return self.0();
        }
        out.push(entry("inner", EntryKind::File));
        Ok(())
    }
}

/// Reads a scan into a tree, giving up if it goes quiet.
fn tree_of(scan: Scan) -> Tree {
    let mut tree = Tree::new("root".into());
    while !tree.is_finished() {
        let message = scan.messages.recv_timeout(Duration::from_secs(3));
        tree.apply(message.expect("the scan never finished"));
    }
    tree
}

#[test]
fn partly_read_folders_keep_what_was_found() {
    let disk = TroubledDisk(|| Err(io::ErrorKind::PermissionDenied.into()));

    let tree = tree_of(scan_with("root".into(), Arc::new(disk), 2).unwrap());

    assert_eq!(tree.counts(), (2, 1));
    assert_eq!(tree.unread().len(), 1);
    assert_eq!(tree.unread()[0].0, tree.root());
}

#[test]
fn a_crash_in_one_folder_does_not_hang_the_scan() {
    let disk = TroubledDisk(|| panic!("deliberate, from a test"));

    let tree = tree_of(scan_with("root".into(), Arc::new(disk), 4).unwrap());

    assert_eq!(tree.unread().len(), 1);
}

/// Linux can create names like `c:` on a Windows drive. Joined carelessly, they become drive C.
#[cfg(windows)]
#[test]
fn names_that_look_like_drives_stay_inside_the_root() {
    let mut disk = FakeDisk::default();
    disk.folders
        .insert("root".into(), vec![entry("c:", EntryKind::Dir)]);
    disk.folders
        .insert("root\\c:".into(), vec![entry("d:", EntryKind::File)]);
    disk.folders.insert("c:".into(), vec![]); // the wrong place, where a careless join ends up
    let disk = Arc::new(disk);

    let tree = tree_of(scan_with("root".into(), disk.clone(), 1).unwrap());

    let opened = disk.opened.lock().unwrap();
    assert_eq!(opened[1].as_os_str(), "root\\c:");
    let folder = tree.children(tree.root()).next().unwrap();
    let file = tree.children(folder).next().unwrap();
    assert_eq!(tree.path(file).as_os_str(), "root\\c:\\d:");
}
