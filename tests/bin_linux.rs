//! Moves real files into a Trash made for each test.
#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::fs::{self, Permissions};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use storr::cleanup::identity::look;
use storr::cleanup::{Bin, OsBin, Target};
use storr::listing::normalize_root;
use tempfile::{TempDir, tempdir, tempdir_in};

fn target(path: &Path) -> Target {
    let seen = look(path).unwrap();
    Target {
        path: path.into(),
        kind: seen.kind,
        id: seen.id,
    }
}

/// An empty folder, and a bin next to it.
fn setup() -> (TempDir, PathBuf, PathBuf, OsBin) {
    let dir = tempdir().unwrap();
    let top = normalize_root(dir.path()).unwrap();
    let trash = top.join("data/Trash");
    let bin = OsBin::with_home(trash.clone());
    (dir, top, trash, bin)
}

fn info(trash: &Path, name: impl AsRef<OsStr>) -> Vec<String> {
    let mut file = name.as_ref().to_owned();
    file.push(".trashinfo");
    let text = fs::read_to_string(trash.join("info").join(file)).unwrap();
    text.lines().map(Into::into).collect()
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn moves_a_file_and_a_folder() {
    let (_dir, top, trash, mut bin) = setup();
    fs::write(top.join("a.txt"), "text").unwrap();
    fs::create_dir_all(top.join("sub/inner")).unwrap();
    fs::write(top.join("sub/inner/b"), "more").unwrap();

    bin.put(&target(&top.join("a.txt"))).unwrap();
    bin.put(&target(&top.join("sub"))).unwrap();

    assert_eq!(names(&top), ["data"]);
    assert_eq!(fs::read(trash.join("files/a.txt")).unwrap(), b"text");
    assert_eq!(fs::read(trash.join("files/sub/inner/b")).unwrap(), b"more");
    let lines = info(&trash, "a.txt");
    assert_eq!(lines[0], "[Trash Info]");
    assert_eq!(lines[1], format!("Path={}/a.txt", top.display()));
    let date = lines[2].strip_prefix("DeletionDate=").unwrap();
    let shape: String = date
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    assert_eq!(shape, "0000-00-00T00:00:00");
    let mode = fs::metadata(&trash).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700, "only for this user");
}

/// On some systems `/home` is a link, and people keep their data on another drive this way.
#[test]
fn the_way_to_the_trash_may_lead_through_a_link() {
    let (_dir, top, _trash, _bin) = setup();
    fs::create_dir(top.join("real")).unwrap();
    std::os::unix::fs::symlink("real", top.join("home")).unwrap();
    fs::write(top.join("real/x"), "text").unwrap();
    let mut bin = OsBin::with_home(top.join("home/share/Trash"));
    bin.put(&target(&top.join("real/x"))).unwrap();
    let trash = top.join("real/share/Trash");
    assert_eq!(fs::read(trash.join("files/x")).unwrap(), b"text");
    assert_eq!(
        info(&trash, "x")[1],
        format!("Path={}/real/x", top.display())
    );
}

#[test]
fn never_overwrites() {
    let (_dir, top, trash, mut bin) = setup();
    for text in ["first", "second", "third"] {
        fs::write(top.join("x"), text).unwrap();
        bin.put(&target(&top.join("x"))).unwrap();
    }
    let read = |name| fs::read_to_string(trash.join("files").join(name)).unwrap();
    assert_eq!(["x", "x.2", "x.3"].map(read), ["first", "second", "third"]);
    assert_eq!(info(&trash, "x")[1], info(&trash, "x.3")[1]);

    // A leftover without an info file is not overwritten either.
    fs::write(trash.join("files/y"), "leftover").unwrap();
    fs::write(top.join("y"), "new").unwrap();
    bin.put(&target(&top.join("y"))).unwrap();
    assert_eq!(["y", "y.2"].map(read), ["leftover", "new"]);
    assert_eq!(names(&trash.join("info")).len(), 4);
}

#[test]
fn odd_names_are_encoded() {
    let (_dir, top, trash, mut bin) = setup();
    let name = std::ffi::OsString::from_vec(b"a b%\n\xFF\xC3\xA9".into());
    fs::write(top.join(&name), "x").unwrap();
    bin.put(&target(&top.join(&name))).unwrap();
    let path = &info(&trash, &name)[1];
    assert!(path.ends_with("/a%20b%25%0A%FF%C3%A9"), "{path}");

    let long = "é".repeat(127); // as long as a name can be, without room for ".trashinfo"
    fs::write(top.join(&long), "x").unwrap();
    bin.put(&target(&top.join(&long))).unwrap();
    assert!(!top.join(&long).exists());
    assert!(
        names(&trash.join("files"))
            .iter()
            .any(|n| n.starts_with('é'))
    );
}

#[test]
fn other_drives_use_their_own_trash() {
    let (_dir, _top, trash, mut bin) = setup();
    let shared = Path::new("/dev/shm");
    let device = |path: &Path| fs::metadata(path).unwrap().dev();
    if !shared.is_dir() || device(shared) == device(&std::env::temp_dir()) {
        println!("skipped: there is no second drive");
        return;
    }
    let other = tempdir_in(shared).unwrap();
    let name = format!("{}-file", other.path().file_name().unwrap().display());
    let item = other.path().join(&name);
    fs::write(&item, "x").unwrap();
    let before = fs::metadata(&item).unwrap().ino();

    bin.put(&target(&item)).unwrap();

    assert!(!item.exists() && !trash.exists());
    let user = fs::metadata(other.path()).unwrap().uid();
    let trash = shared.join(format!(".Trash-{user}"));
    let moved = trash.join("files").join(&name);
    assert_eq!(fs::metadata(&moved).unwrap().ino(), before, "not a copy");
    let relative = item.strip_prefix(shared).unwrap();
    assert_eq!(
        info(&trash, &name)[1],
        format!("Path={}", relative.display())
    );

    // Leave nothing behind. The folders stay if someone else uses them.
    fs::remove_file(moved).unwrap();
    fs::remove_file(trash.join("info").join(format!("{name}.trashinfo"))).unwrap();
    for folder in [trash.join("files"), trash.join("info"), trash] {
        let _ = fs::remove_dir(folder);
    }
}

#[test]
fn a_failed_move_leaves_nothing_behind() {
    let (_dir, top, trash, mut bin) = setup();
    let locked = top.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::write(locked.join("x"), "x").unwrap();
    let item = target(&locked.join("x"));
    fs::set_permissions(&locked, Permissions::from_mode(0o555)).unwrap();
    if fs::write(locked.join("probe"), "").is_ok() {
        println!("skipped: the administrator can write anywhere");
        return;
    }

    let result = bin.put(&item);

    fs::set_permissions(&locked, Permissions::from_mode(0o755)).unwrap();
    assert!(result.unwrap_err().contains("denied"));
    assert!(locked.join("x").exists());
    assert!(names(&trash.join("info")).is_empty());
    assert!(names(&trash.join("files")).is_empty());
}

/// Even if the swap happens after every other check.
#[test]
fn a_replaced_item_stays() {
    let (_dir, top, _trash, mut bin) = setup();
    fs::write(top.join("x"), "old").unwrap();
    let item = target(&top.join("x"));
    fs::rename(top.join("x"), top.join("kept")).unwrap();
    fs::write(top.join("x"), "new").unwrap();
    assert!(bin.put(&item).is_err());
    assert_eq!(fs::read(top.join("x")).unwrap(), b"new");
}
