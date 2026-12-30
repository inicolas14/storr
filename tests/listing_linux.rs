#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::fs::{self, File, Permissions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;

use storr::entry::{Entry, EntryKind};
use storr::listing::{Lister, OsLister, normalize_root};
use tempfile::{TempDir, tempdir};

fn list(dir: &Path) -> io::Result<Vec<Entry>> {
    let root = normalize_root(dir)?;
    let mut out = Vec::new();
    OsLister::for_root(&root)?.list(&root, &mut out)?;
    Ok(out)
}

fn only(dir: &TempDir) -> Entry {
    let mut entries = list(dir.path()).unwrap();
    assert_eq!(entries.len(), 1, "{entries:?}");
    entries.remove(0)
}

#[test]
fn space_used_counts_blocks() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("file");
    fs::write(&path, vec![1; 10_000]).unwrap();
    File::open(&path).unwrap().sync_all().unwrap(); // blocks are assigned when data reaches the disk

    let entry = only(&dir);

    assert_eq!(entry.kind, EntryKind::File);
    assert_eq!(entry.apparent, 10_000);
    assert!(entry.on_disk > 0);
    assert_eq!(entry.on_disk, fs::metadata(&path).unwrap().blocks() * 512);
}

#[test]
fn sparse_file_uses_less_space() {
    let dir = tempdir().unwrap();
    File::create(dir.path().join("sparse"))
        .unwrap()
        .set_len(10 << 20)
        .unwrap();

    let entry = only(&dir);

    assert_eq!(entry.apparent, 10_485_760);
    assert!(entry.on_disk < 1_048_576, "{entry:?}");
}

#[test]
fn hard_links_share_a_key() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a"), "x").unwrap();
    fs::hard_link(dir.path().join("a"), dir.path().join("b")).unwrap();
    fs::write(dir.path().join("single"), "x").unwrap();

    let entries = list(dir.path()).unwrap();
    let key = |name: &str| entries.iter().find(|e| e.name == name).unwrap().key;

    assert!(key("a").is_some());
    assert_eq!(key("a"), key("b"));
    assert_eq!(key("single"), None);
}

#[test]
fn symlink_is_a_link() {
    let target = tempdir().unwrap();
    let dir = tempdir().unwrap();
    symlink(target.path(), dir.path().join("link")).unwrap();

    let entry = only(&dir);

    assert_eq!(entry.kind, EntryKind::Link);
    assert_eq!((entry.apparent, entry.on_disk), (0, 0));
}

#[test]
fn other_file_systems_are_mounts() {
    let entries = list(Path::new("/")).unwrap();

    let proc = entries.iter().find(|e| e.name == "proc").unwrap();

    assert_eq!(proc.kind, EntryKind::Mount);
    assert_eq!((proc.apparent, proc.on_disk), (0, 0));
}

#[test]
fn folder_counts_its_own_blocks() {
    let dir = tempdir().unwrap();
    let sub = dir.path().join("sub");
    fs::create_dir(&sub).unwrap();

    let entry = only(&dir);

    assert_eq!(entry.kind, EntryKind::Dir);
    assert_eq!(entry.apparent, 0);
    assert_eq!(entry.on_disk, fs::metadata(&sub).unwrap().blocks() * 512);
}

#[test]
fn handles_non_utf8_names() {
    let dir = tempdir().unwrap();
    let name = OsStr::from_bytes(b"a\xFFb");
    fs::write(dir.path().join(name), "x").unwrap();

    assert_eq!(only(&dir).name, name);
}

#[test]
fn denied_folder_is_an_error() {
    let dir = tempdir().unwrap();
    fs::set_permissions(dir.path(), Permissions::from_mode(0o000)).unwrap();
    if fs::read_dir(dir.path()).is_ok() {
        eprintln!("skipped: running as root, who can read everything");
        return;
    }

    let error = list(dir.path()).unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
}
