use std::ffi::OsString;

/// What an item in a folder is. Only `Dir` is ever opened by a scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    /// A symbolic link or junction. Never followed, and counts as empty.
    Link,
    /// A folder where another file system is mounted. Never entered.
    Mount,
    /// A socket, pipe or device.
    Other,
}

/// Identifies a file's contents within one scan, so that hard links to it can be recognised.
/// A scan never leaves its volume, so the volume is not part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileId(pub u64);

/// One item in a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: OsString,
    pub kind: EntryKind,
    /// Length of the file's contents, in bytes.
    pub apparent: u64,
    /// Space the item occupies on this disk, in bytes.
    pub on_disk: u64,
    /// `None` when the item cannot be a hard link, or that cannot be known.
    pub key: Option<FileId>,
}
