#![cfg(windows)]

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use storr::entry::{Entry, EntryKind};
use storr::listing::windows::file_sizes;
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

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
}

#[test]
fn reports_file_size_and_space_used() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("file");
    fs::write(&path, vec![1; 10_000]).unwrap();

    let entry = only(&dir);

    assert_eq!(entry.kind, EntryKind::File);
    assert_eq!(entry.apparent, 10_000);
    assert!(entry.on_disk >= 10_000);
    let looked_up = file_sizes(&path).unwrap();
    assert_eq!(
        (entry.apparent, entry.on_disk),
        (looked_up.apparent, looked_up.on_disk)
    );
    assert_eq!(looked_up.links, 1);
}

#[test]
fn compressed_file_uses_less_space() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("zeros");
    fs::write(&path, vec![0; 1 << 20]).unwrap();
    run(Command::new("compact").arg("/c").arg(&path));

    let entry = only(&dir);

    assert_eq!(entry.apparent, 1 << 20);
    assert!(entry.on_disk < entry.apparent, "{entry:?}");
}

#[test]
fn hard_links_share_a_key() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a"), "x").unwrap();
    fs::hard_link(dir.path().join("a"), dir.path().join("b")).unwrap();

    let entries = list(dir.path()).unwrap();

    assert_eq!(entries.len(), 2);
    assert!(entries[0].key.is_some());
    assert_eq!(entries[0].key, entries[1].key);
}

#[test]
fn junction_is_a_link() {
    let target = tempdir().unwrap();
    let dir = tempdir().unwrap();
    run(Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(dir.path().join("j"))
        .arg(target.path()));

    let entry = only(&dir);

    assert_eq!(entry.kind, EntryKind::Link);
    assert_eq!((entry.apparent, entry.on_disk), (0, 0));
}

#[test]
fn lists_every_file_in_a_big_folder() {
    let dir = tempdir().unwrap();
    for i in 0..3_000 {
        fs::write(dir.path().join(format!("{i:0>100}")), "").unwrap();
    }

    let names: HashSet<OsString> = list(dir.path())
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();

    assert_eq!(names.len(), 3_000);
}

#[test]
fn handles_long_paths() {
    let dir = tempdir().unwrap();
    let mut deep: PathBuf = normalize_root(dir.path()).unwrap();
    for _ in 0..4 {
        deep.push("d".repeat(100));
    }
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("file"), "x").unwrap();
    assert!(deep.as_os_str().len() > 400);

    let entries = list(&deep).unwrap();

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "file");
}

#[test]
fn handles_invalid_unicode_names() {
    let dir = tempdir().unwrap();
    let name = OsString::from_wide(&[0x61, 0xD800, 0x62]);
    fs::write(dir.path().join(&name), "x").unwrap();

    assert_eq!(only(&dir).name, name);
}

/// Lifts the restriction again, so the temporary folder can be removed.
struct Denied<'a>(&'a Path);
impl Drop for Denied<'_> {
    fn drop(&mut self) {
        let _ = Command::new("icacls")
            .arg(self.0)
            .args(["/remove:d", "*S-1-1-0"])
            .output();
    }
}

#[test]
fn denied_folder_is_an_error() {
    let dir = tempdir().unwrap();
    run(Command::new("icacls")
        .arg(dir.path())
        .args(["/deny", "*S-1-1-0:(RD)"]));
    let _restore = Denied(dir.path());

    let error = list(dir.path()).unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn bare_drive_letter_means_the_drive() {
    let bare = normalize_root(Path::new("C:")).unwrap();
    assert_eq!(bare, normalize_root(Path::new("C:\\")).unwrap());
}

#[test]
fn never_lists_dot_entries() {
    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join("sub")).unwrap();

    let entry = only(&dir);

    assert_eq!(entry.name, "sub");
    assert_eq!(entry.kind, EntryKind::Dir);
}

/// Windows has a newer kind of compression that folder listings report as taking no space.
#[test]
fn newer_compression_counts_real_space() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("program");
    let mut seed = 1u32;
    let noise = std::iter::repeat_with(|| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    });
    let data: Vec<u8> = noise.take(1 << 20).chain(vec![0; 1 << 20]).collect();
    fs::write(&path, data).unwrap();
    run(Command::new("compact")
        .args(["/c", "/exe:xpress8k"])
        .arg(&path));

    let entry = only(&dir);

    assert_eq!(entry.apparent, 2 << 20);
    assert!(entry.on_disk >= 1 << 20, "{entry:?}");
    assert_eq!(entry.on_disk, file_sizes(&path).unwrap().on_disk);
}

#[test]
fn folder_replaced_by_a_link_is_not_followed() {
    let target = tempdir().unwrap();
    fs::write(target.path().join("elsewhere"), "x").unwrap();
    let dir = tempdir().unwrap();
    let root = normalize_root(dir.path()).unwrap();
    let lister = OsLister::for_root(&root).unwrap();
    // What a scan does when a folder it is about to open has just been swapped for a junction.
    run(Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(dir.path().join("sub"))
        .arg(target.path()));

    let mut out = Vec::new();
    let result = lister.list(&root.join("sub"), &mut out);

    assert!(result.is_err());
    assert!(out.is_empty(), "{out:?}");
}
