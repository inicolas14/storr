//! Linux listing. Sizes need one lookup per item, which Linux does quickly.

use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, Stat, fstat, openat, stat, statat};
use rustix::io::Errno;

use super::Lister;
use crate::entry::{Entry, EntryKind, FileId};

/// Block counts are in units of 512 bytes, whatever the file system uses.
const BLOCK: u64 = 512;

/// Lists folders on one Linux file system.
pub struct OsLister {
    device: u64,
}

impl OsLister {
    pub fn for_root(root: &Path) -> io::Result<Self> {
        Ok(Self {
            device: device(&stat(root)?),
        })
    }

    // The types of these fields differ between processors.
    #[allow(clippy::unnecessary_cast)]
    fn entry(&self, name: &OsStr, data: &Stat) -> Entry {
        let elsewhere = device(data) != self.device;
        let kind = match kind(FileType::from_raw_mode(data.st_mode)) {
            EntryKind::Dir if elsewhere => EntryKind::Mount,
            kind => kind,
        };
        let is_file = kind == EntryKind::File;
        let counts = !matches!(kind, EntryKind::Link | EntryKind::Mount);
        Entry {
            name: name.to_owned(),
            kind,
            apparent: if is_file { data.st_size as u64 } else { 0 },
            // A folder's own blocks count, as they do in `du`.
            on_disk: if counts {
                data.st_blocks as u64 * BLOCK
            } else {
                0
            },
            key: (is_file && !elsewhere && data.st_nlink > 1).then_some(FileId(data.st_ino as u64)),
        }
    }
}

impl Lister for OsLister {
    fn list(&self, dir: &Path, out: &mut Vec<Entry>) -> io::Result<()> {
        // Refuses links, in case the folder was replaced by one since it was found.
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let folder = openat(CWD, dir, flags, Mode::empty())?;
        if device(&fstat(&folder)?) != self.device {
            return Err(io::Error::new(
                io::ErrorKind::CrossesDevices,
                "another file system was mounted here during the scan",
            ));
        }
        let mut items = Dir::new(folder)?;
        let mut problem = None;
        while let Some(item) = items.read() {
            let item = item?;
            let name = OsStr::from_bytes(item.file_name().to_bytes());
            if name == "." || name == ".." {
                continue;
            }
            match statat(items.fd()?, item.file_name(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(data) => out.push(self.entry(name, &data)),
                // Deleted since the folder was opened.
                Err(Errno::NOENT) => {}
                // Keep the item, without a size, and carry on with the rest.
                Err(error) => {
                    let kind = kind(item.file_type());
                    out.push(Entry {
                        name: name.into(),
                        kind,
                        apparent: 0,
                        on_disk: 0,
                        key: None,
                    });
                    problem.get_or_insert(error);
                }
            }
        }
        problem.map_or(Ok(()), |error| Err(error.into()))
    }
}

#[allow(clippy::unnecessary_cast)]
pub(crate) fn device(data: &Stat) -> u64 {
    data.st_dev as u64
}

pub(crate) fn kind(file_type: FileType) -> EntryKind {
    match file_type {
        FileType::RegularFile => EntryKind::File,
        FileType::Directory => EntryKind::Dir,
        FileType::Symlink => EntryKind::Link,
        _ => EntryKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Single files can be mounted too, and some file systems give files numbers of their own.
    #[test]
    fn only_folders_are_mounts() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, [1; 5000]).unwrap();
        std::fs::hard_link(&file, dir.path().join("second")).unwrap();
        let elsewhere = OsLister {
            device: device(&stat(dir.path()).unwrap()) + 1,
        };

        let entry = elsewhere.entry("file".as_ref(), &stat(&file).unwrap());
        assert_eq!((entry.kind, entry.apparent), (EntryKind::File, 5000));
        assert!(entry.on_disk > 0);
        assert_eq!(entry.key, None);

        let folder = elsewhere.entry("folder".as_ref(), &stat(dir.path()).unwrap());
        assert_eq!((folder.kind, folder.on_disk), (EntryKind::Mount, 0));
    }
}
