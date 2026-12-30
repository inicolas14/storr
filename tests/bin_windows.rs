//! Moves real files into the real Recycle Bin, and takes out only what these tests put there.
#![cfg(windows)]

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use storr::cleanup::identity::look;
use storr::cleanup::{Bin, OsBin, Target};
use storr::listing::normalize_root;
use tempfile::{TempDir, tempdir};

const FILE_SHARE_READ: u32 = 1;

fn target(path: &Path) -> Target {
    let seen = look(path).unwrap();
    Target {
        path: path.into(),
        kind: seen.kind,
        id: seen.id,
    }
}

/// An empty folder. When it goes, so do the entries in the Recycle Bin that came from it.
struct Scratch {
    top: PathBuf,
    _dir: TempDir,
}

impl Scratch {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        let top = normalize_root(dir.path()).unwrap();
        Self { top, _dir: dir }
    }

    /// Where an item from here was, and the two files that the Recycle Bin keeps for it.
    fn recycled(&self) -> Vec<(PathBuf, PathBuf, PathBuf)> {
        let drive: PathBuf = self.top.components().take(2).collect();
        let users = fs::read_dir(drive.join("$Recycle.Bin"))
            .into_iter()
            .flatten();
        let entries = users
            .flatten()
            .filter_map(|user| fs::read_dir(user.path()).ok())
            .flatten()
            .flatten();
        let mut recycled = Vec::new();
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("$I") else {
                continue;
            };
            // Four numbers of 24 and 4 bytes in all, then the path, which ends in a zero.
            let Some(path) = fs::read(entry.path())
                .ok()
                .and_then(|data| Some(data.get(28..)?.to_vec()))
            else {
                continue;
            };
            let path: Vec<u16> = path
                .as_chunks()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .take_while(|c| *c != 0)
                .collect();
            let mut full: Vec<u16> = path;
            if !full.starts_with(&[92, 92, 63, 92]) {
                full.splice(0..0, [92, 92, 63, 92]);
            }
            let from = PathBuf::from(OsString::from_wide(&full));
            if from.starts_with(&self.top) && from != self.top {
                let content = entry.path().with_file_name(format!("$R{rest}"));
                recycled.push((from, content, entry.path()));
            }
        }
        recycled
    }

    #[track_caller]
    fn assert_recycled(&self, item: &Path) -> PathBuf {
        assert!(fs::symlink_metadata(item).is_err(), "still there");
        let recycled = self.recycled();
        let found = recycled.iter().find(|(from, ..)| from == item);
        let (_, content, _) = found.unwrap_or_else(|| panic!("{item:?} not in {recycled:?}"));
        assert!(fs::symlink_metadata(content).is_ok());
        content.clone()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for (_, content, receipt) in self.recycled() {
            if let Ok(data) = fs::symlink_metadata(&content) {
                let mut permissions = data.permissions();
                #[allow(clippy::permissions_set_readonly_false)] // Windows has no such modes
                permissions.set_readonly(false);
                let _ = fs::set_permissions(&content, permissions);
                let _ = if data.is_dir() {
                    fs::remove_dir_all(&content)
                } else {
                    fs::remove_file(&content)
                };
            }
            let _ = fs::remove_file(receipt);
        }
    }
}

#[test]
fn recycles_files_and_folders() {
    let scratch = Scratch::new();
    let top = &scratch.top;
    let mut bin = OsBin::open().unwrap();

    let file = top.join("file.txt");
    fs::write(&file, "text").unwrap();
    bin.put(&target(&file)).unwrap();
    assert_eq!(fs::read(scratch.assert_recycled(&file)).unwrap(), b"text");

    let mut deep = top.join("deep");
    for _ in 0..5 {
        deep.push("n".repeat(80));
    }
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("file"), "x").unwrap();
    fs::write(deep.join("other"), "x").unwrap();
    bin.put(&target(&deep.join("file"))).unwrap();
    scratch.assert_recycled(&deep.join("file"));
    bin.put(&target(&top.join("deep"))).unwrap();
    scratch.assert_recycled(&top.join("deep"));

    let odd = top.join(OsString::from_wide(&[0x61, 0xD800, 0x62]));
    fs::write(&odd, "x").unwrap();
    assert_eq!(odd.file_name().unwrap().encode_wide().count(), 3);
    bin.put(&target(&odd)).unwrap();
    scratch.assert_recycled(&odd);

    let fixed = top.join("read-only");
    fs::write(&fixed, "x").unwrap();
    let mut permissions = fs::metadata(&fixed).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&fixed, permissions).unwrap();
    bin.put(&target(&fixed)).unwrap();
    scratch.assert_recycled(&fixed);
}

#[test]
fn what_a_link_leads_to_stays() {
    let scratch = Scratch::new();
    let elsewhere = tempdir().unwrap();
    fs::write(elsewhere.path().join("keep"), "x").unwrap();
    let folder = scratch.top.join("folder");
    fs::create_dir(&folder).unwrap();
    let plain = PathBuf::from(folder.to_string_lossy().replacen(r"\\?\", "", 1));
    let output = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(plain.join("link"))
        .arg(elsewhere.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    OsBin::open().unwrap().put(&target(&folder)).unwrap();

    scratch.assert_recycled(&folder);
    assert!(elsewhere.path().join("keep").exists());
}

#[test]
fn never_takes_the_wrong_file() {
    let scratch = Scratch::new();
    let mut bin = OsBin::open().unwrap();
    for (odd, plain) in [("dot.", "dot"), ("space ", "space")] {
        let (odd, plain) = (scratch.top.join(odd), scratch.top.join(plain));
        fs::write(&odd, "odd").unwrap();
        fs::write(&plain, "plain").unwrap();
        assert_eq!(
            bin.put(&target(&odd)).unwrap_err(),
            "Windows would confuse this name with another one"
        );
        assert_eq!(fs::read(&odd).unwrap(), b"odd");
        assert_eq!(fs::read(&plain).unwrap(), b"plain");
    }
    assert!(scratch.recycled().is_empty());
}

/// Both names lead to one file here, so its ID cannot tell them apart.
#[test]
fn never_takes_the_wrong_name() {
    let scratch = Scratch::new();
    let (odd, plain) = (scratch.top.join("dot."), scratch.top.join("dot"));
    fs::write(&odd, "x").unwrap();
    fs::hard_link(&odd, &plain).unwrap();
    assert_eq!(
        OsBin::open().unwrap().put(&target(&odd)).unwrap_err(),
        "Windows would confuse this name with another one"
    );
    assert!(odd.exists() && plain.exists());
    assert!(scratch.recycled().is_empty());
}

/// Even if the swap happens after every other check.
#[test]
fn a_replaced_item_stays() {
    let scratch = Scratch::new();
    let path = scratch.top.join("x");
    fs::write(&path, "old").unwrap();
    let item = target(&path);
    fs::rename(&path, scratch.top.join("kept")).unwrap();
    fs::write(&path, "new").unwrap();
    assert!(OsBin::open().unwrap().put(&item).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"new");
}

#[test]
fn items_in_use_stay_whole() {
    let scratch = Scratch::new();
    let folder = scratch.top.join("folder");
    fs::create_dir(&folder).unwrap();
    for name in ["a", "m", "z"] {
        fs::write(folder.join(name), "x").unwrap();
    }
    let _held = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(folder.join("m"))
        .unwrap();
    let mut bin = OsBin::open().unwrap();
    for item in [folder.join("m"), folder.clone()] {
        assert_eq!(
            bin.put(&target(&item)).unwrap_err(),
            "In use by another program"
        );
    }
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
    assert!(scratch.recycled().is_empty());
}
