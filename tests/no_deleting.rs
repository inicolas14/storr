//! storr moves things to the bin. Nothing in it may be able to delete them.

use std::fs;
use std::path::Path;

const BANNED: [&str; 14] = [
    "DeleteItem",
    "DeleteFile",
    "RemoveItem",
    "RemoveDirectory",
    "SHFileOperation",
    "SHEmptyRecycleBin",
    "IFileOperation",
    "FileDisposition",
    "DELETE_ON_CLOSE",
    "remove_file",
    "remove_dir",
    "unlink",
    "rmdir",
    "libc::remove",
];

/// Takes back a file that storr itself made a moment earlier, when the move it was for failed.
const ALLOWED: &str =
    "let _ = unlinkat(info, &receipt, AtFlags::empty()); // allowed: our own receipt";

fn check(folder: &Path, files: &mut usize, allowed: &mut usize) {
    for item in fs::read_dir(folder).unwrap() {
        let path = item.unwrap().path();
        if path.is_dir() {
            check(&path, files, allowed);
            continue;
        }
        *files += 1;
        for line in fs::read_to_string(&path).unwrap().lines() {
            if line.trim() == ALLOWED {
                *allowed += 1;
            } else if !line.trim().starts_with("renameat_with, statat, unlinkat,") {
                let found = BANNED.iter().find(|name| line.contains(*name));
                assert_eq!(found, None, "in {}: {line}", path.display());
            }
        }
    }
}

#[test]
fn no_way_to_delete() {
    let (mut files, mut allowed) = (0, 0);
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    if !source.is_dir() {
        println!("skipped: built on another system, which has the source");
        return;
    }
    check(&source, &mut files, &mut allowed);
    assert!(files > 10);
    assert_eq!(allowed, 1);
}
