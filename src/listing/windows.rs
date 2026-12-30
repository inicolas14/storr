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
    CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE, FILE_ATTRIBUTE_TAG_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_BOTH_DIR_INFO,
    FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileAttributeTagInfo, FileIdBothDirectoryInfo,
    FileStandardInfo, GetFileInformationByHandleEx, GetVolumeInformationByHandleW, OPEN_EXISTING,
};
use windows_sys::Win32::System::SystemServices::FILE_SUPPORTS_HARD_LINKS;

use super::{Lister, item_path};
use crate::entry::{Entry, EntryKind, FileKey};

/// Set in the tag of every reparse point that stands for another path. OneDrive and compressed
/// files use tags without it: those are real items.
const NAME_SURROGATE: u32 = 0x2000_0000;

/// Files with one of these can hold data without using any space here.
const MAY_BE_EMPTY_ON_DISK: u32 = FILE_ATTRIBUTE_SPARSE_FILE
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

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
        let handle = open_folder(dir)?;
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
                unsafe { self.read_entries(dir, buffer.as_ptr().cast(), out) };
            }
        })
    }
}

impl OsLister {
    /// # Safety
    /// `at` must point to a chain of `FILE_ID_BOTH_DIR_INFO` as filled in by Windows. It may have
    /// any alignment: some programs that hook into Windows return entries at odd addresses.
    unsafe fn read_entries(&self, dir: &Path, mut at: *const u8, out: &mut Vec<Entry>) {
        const DOT: u16 = b'.' as u16;
        let mut name: Vec<u16> = Vec::new();
        loop {
            let info = at.cast::<FILE_ID_BOTH_DIR_INFO>();
            // SAFETY: Windows writes the whole fixed part of every entry, followed by a name of the
            // stated length. Fields are read one at a time because the last entry may end before
            // `size_of::<FILE_ID_BOTH_DIR_INFO>()`, and unaligned as described above. The name is
            // copied as bytes into room reserved for it, and any `u16` is valid.
            let (raw, next) = unsafe {
                let len = (&raw const (*info).FileNameLength).read_unaligned() as usize / 2;
                name.clear();
                name.reserve(len);
                let from = (&raw const (*info).FileName).cast::<u8>();
                ptr::copy_nonoverlapping(from, name.as_mut_ptr().cast::<u8>(), len * 2);
                name.set_len(len);
                let raw = RawEntry {
                    attributes: (&raw const (*info).FileAttributes).read_unaligned(),
                    // For reparse points, Windows puts the tag in `EaSize`.
                    tag: (&raw const (*info).EaSize).read_unaligned(),
                    id: (&raw const (*info).FileId).read_unaligned(),
                    length: (&raw const (*info).EndOfFile).read_unaligned(),
                    allocated: (&raw const (*info).AllocationSize).read_unaligned(),
                };
                (raw, (&raw const (*info).NextEntryOffset).read_unaligned())
            };
            if !matches!(name[..], [DOT] | [DOT, DOT]) {
                out.push(self.entry(dir, OsString::from_wide(&name), &raw));
            }
            if next == 0 {
                return;
            }
            // SAFETY: a non-zero offset leads to the next entry in the same buffer.
            at = unsafe { at.add(next as usize) };
        }
    }

    fn entry(&self, dir: &Path, name: OsString, raw: &RawEntry) -> Entry {
        let kind = classify(raw.attributes, raw.tag);
        if kind != EntryKind::File {
            return Entry {
                name,
                kind,
                apparent: 0,
                on_disk: 0,
                key: None,
            };
        }
        let mut on_disk = size(raw.allocated);
        if on_disk == 0 && raw.length > 0 && raw.attributes & MAY_BE_EMPTY_ON_DISK == 0 {
            // Listings leave out the space used by the newer Windows compression, and can be out of
            // date for hard links. Few files look like this, so asking about each one is cheap.
            on_disk = file_sizes(&item_path(dir, &name)).map_or(0, |sizes| sizes.on_disk);
        }
        let key = usable_key(self.volume, raw.id, self.has_hard_links);
        Entry {
            name,
            kind,
            apparent: size(raw.length),
            on_disk,
            key,
        }
    }
}

/// The fields of interest from one `FILE_ID_BOTH_DIR_INFO`.
struct RawEntry {
    attributes: u32,
    tag: u32,
    id: i64,
    length: i64,
    allocated: i64,
}

/// Opens a folder for listing, unless it has been replaced by a link since it was found.
fn open_folder(dir: &Path) -> io::Result<OwnedHandle> {
    let handle = open(dir, FILE_LIST_DIRECTORY, FILE_FLAG_OPEN_REPARSE_POINT)?;
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: the handle is open, and `info` is the type this request fills in, with its size.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle.as_raw_handle(),
            FileAttributeTagInfo,
            (&raw mut info).cast::<c_void>(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    // File systems that do not know this request have no reparse points either.
    if ok == 0 || info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        return Ok(handle);
    }
    if classify(info.FileAttributes, info.ReparseTag) == EntryKind::Link {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "the folder was replaced by a link during the scan",
        ));
    }
    // OneDrive folders have to be opened the normal way to show everything in them.
    open(dir, FILE_LIST_DIRECTORY, 0)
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

    /// Some programs that sit between us and Windows return entries at odd addresses.
    #[test]
    fn reads_entries_at_any_address() {
        use std::mem::offset_of;
        fn put(bytes: &mut [u8], offset: usize, value: &[u8]) {
            bytes[offset..offset + value.len()].copy_from_slice(value);
        }
        const SPACING: usize = 121;
        let mut buffer = vec![0u64; 64];
        // SAFETY: viewing the buffer as bytes; `buffer` is not used again until `bytes` is gone.
        let bytes = unsafe { std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast(), 512) };
        for (i, name) in ["ab", "cd"].iter().enumerate() {
            let entry = &mut bytes[1 + i * SPACING..];
            let next = if i == 0 { SPACING as u32 } else { 0 };
            put(
                entry,
                offset_of!(FILE_ID_BOTH_DIR_INFO, NextEntryOffset),
                &next.to_le_bytes(),
            );
            put(
                entry,
                offset_of!(FILE_ID_BOTH_DIR_INFO, EndOfFile),
                &7i64.to_le_bytes(),
            );
            put(
                entry,
                offset_of!(FILE_ID_BOTH_DIR_INFO, AllocationSize),
                &8i64.to_le_bytes(),
            );
            put(
                entry,
                offset_of!(FILE_ID_BOTH_DIR_INFO, FileNameLength),
                &4u32.to_le_bytes(),
            );
            let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            put(entry, offset_of!(FILE_ID_BOTH_DIR_INFO, FileName), &name);
        }
        let lister = OsLister {
            volume: 1,
            has_hard_links: true,
        };

        let mut out = Vec::new();
        // SAFETY: the bytes above form a valid chain of two entries.
        unsafe { lister.read_entries(Path::new("none"), bytes.as_ptr().add(1), &mut out) };

        assert_eq!(
            out.iter().map(|e| e.name.clone()).collect::<Vec<_>>(),
            ["ab", "cd"]
        );
        assert!(out.iter().all(|e| (e.apparent, e.on_disk) == (7, 8)));
    }
}
