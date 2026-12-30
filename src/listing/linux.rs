//! Linux listing. Sizes need one lookup per item, which Linux does quickly.

use std::fs::{self, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::Lister;
use crate::entry::{Entry, EntryKind, FileKey};

/// Block counts are in units of 512 bytes, whatever the file system uses.
const BLOCK: u64 = 512;

/// Lists folders on one Linux file system.
pub struct OsLister {
    device: u64,
}

impl OsLister {
    pub fn for_root(root: &Path) -> io::Result<Self> {
        Ok(Self {
            device: fs::metadata(root)?.dev(),
        })
    }

    fn kind(&self, data: &Metadata) -> EntryKind {
        if data.is_symlink() {
            EntryKind::Link
        } else if data.dev() != self.device {
            EntryKind::Mount
        } else if data.is_dir() {
            EntryKind::Dir
        } else if data.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        }
    }
}

impl Lister for OsLister {
    fn list(&self, dir: &Path, out: &mut Vec<Entry>) -> io::Result<()> {
        for item in fs::read_dir(dir)? {
            let item = item?;
            let data = match item.metadata() {
                Ok(data) => data,
                // Deleted since the folder was opened.
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let kind = self.kind(&data);
            let counts = !matches!(kind, EntryKind::Link | EntryKind::Mount);
            out.push(Entry {
                name: item.file_name(),
                kind,
                apparent: if kind == EntryKind::File {
                    data.len()
                } else {
                    0
                },
                // A folder's own blocks count, as they do in `du`.
                on_disk: if counts { data.blocks() * BLOCK } else { 0 },
                key: (kind == EntryKind::File && data.nlink() > 1).then(|| FileKey {
                    volume: data.dev(),
                    file: data.ino(),
                }),
            });
        }
        Ok(())
    }
}
