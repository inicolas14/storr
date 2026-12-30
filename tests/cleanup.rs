//! What decides whether an item may go to the bin, against real files.

use std::fs;
use std::path::{Path, PathBuf};

use storr::cleanup::identity::{is_synced, look};
use storr::entry::EntryKind;
use storr::listing::normalize_root;
use tempfile::{TempDir, tempdir};

/// An empty folder, and its full path as a scan would write it.
fn folder() -> (TempDir, PathBuf) {
    let dir = tempdir().unwrap();
    let path = normalize_root(dir.path()).unwrap();
    (dir, path)
}

#[cfg(windows)]
fn link(from: &Path, to: &Path) {
    // Junctions, unlike symbolic links, need no special rights.
    let plain = |path: &Path| path.to_string_lossy().replacen(r"\\?\", "", 1);
    let output = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J", &plain(from), &plain(to)])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[cfg(not(windows))]
fn link(from: &Path, to: &Path) {
    std::os::unix::fs::symlink(to, from).unwrap();
}

#[test]
fn the_same_item_keeps_its_id() {
    let (_dir, top) = folder();
    fs::write(top.join("a"), "x").unwrap();
    fs::create_dir(top.join("sub")).unwrap();
    let before = look(&top.join("a")).unwrap();
    assert_eq!(before.kind, EntryKind::File);
    assert_eq!(look(&top.join("sub")).unwrap().kind, EntryKind::Dir);
    assert_eq!(look(&top.join("a")).unwrap(), before);

    fs::rename(top.join("a"), top.join("b")).unwrap();
    assert_eq!(look(&top.join("b")).unwrap(), before);
    assert!(look(&top.join("a")).is_err());
}

#[test]
fn a_replaced_file_has_another_id() {
    let (_dir, top) = folder();
    let path = top.join("a");
    fs::write(&path, "x").unwrap();
    let before = look(&path).unwrap();
    // Kept, so that its number cannot be used again.
    fs::rename(&path, top.join("old")).unwrap();
    fs::write(&path, "x").unwrap();
    let after = look(&path).unwrap();
    assert_eq!(after.kind, before.kind);
    assert_ne!(after.id, before.id);
}

#[test]
fn links_are_links() {
    let (_dir, top) = folder();
    let (_other, target) = folder();
    link(&top.join("link"), &target);
    assert_eq!(look(&top.join("link")).unwrap().kind, EntryKind::Link);
}

#[test]
fn a_linked_parent_is_an_error() {
    let (_dir, top) = folder();
    let (_other, target) = folder();
    fs::create_dir(target.join("sub")).unwrap();
    fs::write(target.join("sub/file"), "x").unwrap();
    link(&top.join("link"), &target);
    let through_link = top.join("link").join("sub").join("file");
    assert!(fs::metadata(&through_link).is_ok());
    assert!(look(&through_link).is_err());
}

#[test]
fn long_paths_and_odd_names() {
    let (_dir, top) = folder();
    let mut deep = top.clone();
    for _ in 0..5 {
        deep.push("n".repeat(80));
    }
    fs::create_dir_all(&deep).unwrap();
    assert_eq!(look(&deep).unwrap().kind, EntryKind::Dir);

    fs::write(top.join("dot"), "x").unwrap();
    fs::write(top.join("dot."), "x").unwrap();
    let (dot, other) = (look(&top.join("dot")), look(&top.join("dot.")));
    assert_ne!(dot.unwrap().id, other.unwrap().id);
}

/// The scratch folder of a test is never synced. Real synced folders are checked by hand.
#[test]
fn ordinary_folders_are_not_synced() {
    let (_dir, top) = folder();
    assert!(!is_synced(&top));
    assert!(!is_synced(&top.join("missing")));
}
