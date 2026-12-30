//! Windows listing. One request returns many entries together with their size on disk, so files do
//! not have to be opened one by one.

use std::cell::RefCell;
use std::ffi::{OsString, c_void};
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr;

use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_BOTH_DIR_INFO,
    FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileIdBothDirectoryInfo, FileStandardInfo,
    GetFileInformationByHandleEx, GetVolumeInformationByHandleW, OPEN_EXISTING,
};
use windows_sys::Win32::System::SystemServices::FILE_SUPPORTS_HARD_LINKS;

use super::Lister;
use crate::entry::{Entry, EntryKind, FileKey};

/// Set in the tag of every reparse point that stands for another path. OneDrive and compressed
/// files use tags without it: those are real items.
const NAME_SURROGATE: u32 = 0x2000_0000;

/// 64 KiB, in `u64`s so that it is aligned the way Windows requires.
const BUFFER_LEN: usize = 64 * 1024 / size_of::<u64>();

thread_local! {
    static BUFFER: RefCell<Vec<u64>> = RefCell::new(vec![0; BUFFER_LEN]);
}

/// Lists folders on one Windows volume.
pub struct OsLister {
    volume: u64,
    has_hard_links: bool,
}

impl OsLister {
    pub fn for_root(root: &Path) -> io::Result<Self> {
        let handle = open(root, FILE_READ_ATTRIBUTES, 0)?;
        let (mut serial, mut flags) = (0, 0);
        // SAFETY: the handle is open, both outputs outlive the call, and every buffer that is
        // passed as null has a length of zero.
        let ok = unsafe {
            GetVolumeInformationByHandleW(
                handle.as_raw_handle(),
                ptr::null_mut(),
                0,
                &mut serial,
                ptr::null_mut(),
                &mut flags,
                ptr::null_mut(),
                0,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            volume: serial.into(),
            has_hard_links: flags & FILE_SUPPORTS_HARD_LINKS != 0,
        })
    }
}

impl Lister for OsLister {
    fn list(&self, dir: &Path, out: &mut Vec<Entry>) -> io::Result<()> {
        let handle = open(dir, FILE_LIST_DIRECTORY, 0)?;
        BUFFER.with_borrow_mut(|buffer| {
            let mut first = true;
            loop {
                // SAFETY: the handle is open, and the buffer is writable, aligned and as long as
                // stated.
                let ok = unsafe {
                    GetFileInformationByHandleEx(
                        handle.as_raw_handle(),
                        FileIdBothDirectoryInfo,
                        buffer.as_mut_ptr().cast(),
                        (BUFFER_LEN * size_of::<u64>()) as u32,
                    )
                };
                if ok == 0 {
                    let error = io::Error::last_os_error();
                    return match error.raw_os_error().map(|code| code as u32) {
                        Some(ERROR_NO_MORE_FILES) => Ok(()),
                        // How an empty drive root, which has no "." entry, reports being empty.
                        Some(ERROR_FILE_NOT_FOUND) if first => Ok(()),
                        _ => Err(error),
                    };
                }
                first = false;
                // SAFETY: the call succeeded, so the buffer starts with a valid chain of entries.
                unsafe { self.read_entries(buffer.as_ptr().cast(), out) };
            }
        })
    }
}

impl OsLister {
    /// # Safety
    /// `at` must point to a chain of `FILE_ID_BOTH_DIR_INFO` as filled in by Windows.
    unsafe fn read_entries(&self, mut at: *const u8, out: &mut Vec<Entry>) {
        loop {
            // SAFETY: Windows aligns every entry to 8 bytes and writes the whole fixed part. Fields
            // are read through the pointer because a short last entry may end before
            // `size_of::<FILE_ID_BOTH_DIR_INFO>()`.
            let (info, name) = unsafe {
                let info = at.cast::<FILE_ID_BOTH_DIR_INFO>();
                let len = (*info).FileNameLength as usize / size_of::<u16>();
                let start = (&raw const (*info).FileName).cast::<u16>();
                (info, std::slice::from_raw_parts(start, len))
            };
            const DOT: u16 = b'.' as u16;
            if !matches!(name, [DOT] | [DOT, DOT]) {
                // SAFETY: as above.
                out.push(unsafe { self.entry(info, OsString::from_wide(name)) });
            }
            // SAFETY: as above; a non-zero offset leads to the next entry in the same buffer.
            unsafe {
                match (*info).NextEntryOffset {
                    0 => return,
                    offset => at = at.add(offset as usize),
                }
            }
        }
    }

    /// # Safety
    /// `info` must point to an entry filled in by Windows.
    unsafe fn entry(&self, info: *const FILE_ID_BOTH_DIR_INFO, name: OsString) -> Entry {
        // SAFETY: promised by the caller.
        let (attributes, tag, id, length, allocated) = unsafe {
            // For reparse points, Windows puts the tag in `EaSize`.
            let i = info;
            (
                (*i).FileAttributes,
                (*i).EaSize,
                (*i).FileId,
                (*i).EndOfFile,
                (*i).AllocationSize,
            )
        };
        let kind = classify(attributes, tag);
        let is_file = kind == EntryKind::File;
        Entry {
            name,
            kind,
            apparent: if is_file { size(length) } else { 0 },
            on_disk: if is_file { size(allocated) } else { 0 },
            key: if is_file {
                usable_key(self.volume, id, self.has_hard_links)
            } else {
                None
            },
        }
    }
}

fn classify(attributes: u32, reparse_tag: u32) -> EntryKind {
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 && reparse_tag & NAME_SURROGATE != 0 {
        EntryKind::Link
    } else if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        EntryKind::Dir
    } else {
        EntryKind::File
    }
}

/// IDs are only trusted where hard links exist. Elsewhere, as on USB sticks, unrelated files can
/// share one. Windows reports 0 or -1 when it has no usable ID.
fn usable_key(volume: u64, file_id: i64, has_hard_links: bool) -> Option<FileKey> {
    (has_hard_links && file_id != 0 && file_id != -1).then_some(FileKey {
        volume,
        file: file_id as u64,
    })
}

fn size(value: i64) -> u64 {
    value.max(0) as u64
}

/// Sizes of a single file, looked up by opening it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileSizes {
    pub apparent: u64,
    pub on_disk: u64,
    pub links: u32,
}

/// Looks up one file directly. Much slower than listing, but always current, so it is used to check
/// listed sizes. Never downloads cloud files.
pub fn file_sizes(path: &Path) -> io::Result<FileSizes> {
    let handle = open(path, FILE_READ_ATTRIBUTES, FILE_FLAG_OPEN_REPARSE_POINT)?;
    let mut info = FILE_STANDARD_INFO::default();
    // SAFETY: the handle is open, and `info` is the type this request fills in, with its size.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle.as_raw_handle(),
            FileStandardInfo,
            (&raw mut info).cast::<c_void>(),
            size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(FileSizes {
        apparent: size(info.EndOfFile),
        on_disk: size(info.AllocationSize),
        links: info.NumberOfLinks,
    })
}

/// Opens a file or folder without getting in the way of other programs.
fn open(path: &Path, access: u32, flags: u32) -> io::Result<OwnedHandle> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `path` ends in a zero and outlives the call. The other pointers may be null.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | flags,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle is valid and nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::{EntryKind, FileKey};

    const DIR: u32 = 0x10;
    const REPARSE: u32 = 0x400;

    #[test]
    fn plain_items_are_files_or_folders() {
        assert_eq!(classify(DIR, 0), EntryKind::Dir);
        assert_eq!(classify(0x20, 0), EntryKind::File);
    }

    #[test]
    fn junctions_and_symbolic_links_are_links() {
        assert_eq!(classify(DIR | REPARSE, 0xA000_0003), EntryKind::Link);
        assert_eq!(classify(REPARSE, 0xA000_000C), EntryKind::Link);
    }

    #[test]
    fn onedrive_items_are_not_links() {
        assert_eq!(classify(DIR | REPARSE, 0x9000_001A), EntryKind::Dir);
        assert_eq!(classify(REPARSE, 0x9000_001A), EntryKind::File);
    }

    #[test]
    fn key_needs_hard_link_support_and_a_real_id() {
        assert_eq!(
            usable_key(7, 42, true),
            Some(FileKey {
                volume: 7,
                file: 42
            })
        );
        assert_eq!(usable_key(7, 42, false), None);
        assert_eq!(usable_key(7, 0, true), None);
        assert_eq!(usable_key(7, -1, true), None);
    }
}
