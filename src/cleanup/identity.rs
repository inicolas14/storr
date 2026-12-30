//! Finds out what is really at a path right now.

use std::io;
use std::path::Path;

use crate::entry::EntryKind;

/// Tells items on this PC apart, even if one takes the place and name of another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemId {
    pub volume: u64,
    pub file: u128,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub kind: EntryKind,
    pub id: ItemId,
}

/// Looks at an item without following links. Fails if one of the folders on the way to it is a
/// link, because then the path leads somewhere else than it says.
#[cfg(windows)]
pub fn look(path: &Path) -> io::Result<Seen> {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_ID_INFO, FILE_READ_ATTRIBUTES, FileAttributeTagInfo, FileIdInfo,
        GetFileInformationByHandle, GetFileInformationByHandleEx,
    };

    use crate::listing::windows::{classify, open};

    let handle = open(path, FILE_READ_ATTRIBUTES, FILE_FLAG_OPEN_REPARSE_POINT)?;
    if !super::protected::is_same_path(&final_path(&handle)?, path) {
        return Err(linked_parent());
    }

    let mut basic = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open, and `basic` outlives the call.
    if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut basic) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: the handle is open, and `tag` is what this request fills in, with its size.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle.as_raw_handle(),
            FileAttributeTagInfo,
            (&raw mut tag).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    // File systems that do not know this request have no reparse points either.
    let tag = if ok == 0 { 0 } else { tag.ReparseTag };

    let mut id = FILE_ID_INFO::default();
    // SAFETY: the handle is open, and `id` is what this request fills in, with its size.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle.as_raw_handle(),
            FileIdInfo,
            (&raw mut id).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    let id = if ok == 0 {
        // Only newer file systems have long numbers.
        ItemId {
            volume: basic.dwVolumeSerialNumber.into(),
            file: u128::from(basic.nFileIndexHigh) << 32 | u128::from(basic.nFileIndexLow),
        }
    } else {
        ItemId {
            volume: id.VolumeSerialNumber,
            file: u128::from_le_bytes(id.FileId.Identifier),
        }
    };
    Ok(Seen {
        kind: classify(basic.dwFileAttributes, tag),
        id,
    })
}

/// Where Windows says an open item is, with all links in its path followed.
#[cfg(windows)]
fn final_path(handle: &std::os::windows::io::OwnedHandle) -> io::Result<std::path::PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
    };

    let mut buffer = vec![0_u16; 1 << 15]; // room for the longest path
    // SAFETY: the handle is open, and the buffer is as long as stated.
    let len = unsafe {
        GetFinalPathNameByHandleW(
            handle.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    } as usize;
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    match buffer.get(..len) {
        Some(path) => Ok(OsString::from_wide(path).into()),
        None => Err(io::ErrorKind::InvalidFilename.into()),
    }
}

#[cfg(target_os = "linux")]
pub fn look(path: &Path) -> io::Result<Seen> {
    let Some((folder, name)) = path.parent().zip(path.file_name()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    look_in(&open_folder(folder)?, name)
}

/// Opens a folder, unless its path leads through a link or ends in one.
#[cfg(target_os = "linux")]
pub(super) fn open_folder(path: &Path) -> io::Result<rustix::fd::OwnedFd> {
    use rustix::fs::{CWD, FileType, Mode, OFlags, fstat, openat};
    use std::path::Component;

    if !path.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut at = openat(CWD, "/", flags, Mode::empty())?;
    for part in path.components().skip(1) {
        let Component::Normal(name) = part else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        at = openat(&at, name, flags, Mode::empty())?;
        if FileType::from_raw_mode(fstat(&at)?.st_mode) == FileType::Symlink {
            return Err(linked_parent());
        }
    }
    Ok(at)
}

/// The same as [`look`], for an item in an open folder.
#[cfg(target_os = "linux")]
pub(super) fn look_in(folder: &rustix::fd::OwnedFd, name: &std::ffi::OsStr) -> io::Result<Seen> {
    use rustix::fs::{AtFlags, FileType, fstat, statat};

    use crate::listing::linux::{device, kind};

    let data = statat(folder, name, AtFlags::SYMLINK_NOFOLLOW)?;
    let is_mount = device(&data) != device(&fstat(folder)?);
    Ok(Seen {
        kind: match kind(FileType::from_raw_mode(data.st_mode)) {
            EntryKind::Dir if is_mount => EntryKind::Mount,
            kind => kind,
        },
        #[allow(clippy::unnecessary_cast)] // the type differs between processors
        id: ItemId {
            volume: device(&data),
            file: data.st_ino as u128,
        },
    })
}

/// True if something is mounted at a path or below it. The device number does not tell: it stays
/// the same if a folder is mounted in a second place on its own drive.
#[cfg(target_os = "linux")]
pub fn has_mount(path: &Path) -> io::Result<bool> {
    let mounts = std::fs::read("/proc/self/mountinfo")?;
    Ok(mount_points(&mounts).any(|mount| mount.starts_with(path)))
}

/// Windows mounts drives with links, which stay links in the bin.
#[cfg(windows)]
pub fn has_mount(_path: &Path) -> io::Result<bool> {
    Ok(false)
}

/// The fifth part of each line, in which some characters are written as `\040`.
#[cfg(target_os = "linux")]
fn mount_points(mounts: &[u8]) -> impl Iterator<Item = std::path::PathBuf> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let lines = mounts.split(|byte| *byte == b'\n');
    let written = lines.filter_map(|line| line.split(|byte| *byte == b' ').nth(4));
    written.map(|mut left| {
        let mut path = Vec::new();
        while let [first, rest @ ..] = left {
            left = rest;
            path.push(match (first, rest) {
                (
                    b'\\',
                    [
                        a @ b'0'..=b'3',
                        b @ b'0'..=b'7',
                        c @ b'0'..=b'7',
                        after @ ..,
                    ],
                ) => {
                    left = after;
                    (a - b'0') << 6 | (b - b'0') << 3 | (c - b'0')
                }
                _ => *first,
            });
        }
        OsString::from_vec(path).into()
    })
}

fn linked_parent() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotADirectory,
        "A folder in its path is a link now",
    )
}

/// True inside a folder that a cloud service keeps the same on several devices.
#[cfg(windows)]
pub fn is_synced(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Storage::CloudFilters::{
        CF_SYNC_ROOT_BASIC_INFO, CF_SYNC_ROOT_INFO_BASIC, CfGetSyncRootInfoByPath,
    };

    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut info = CF_SYNC_ROOT_BASIC_INFO::default();
    let mut len = 0;
    // SAFETY: the path ends in a zero, and `info` is what this request fills in, with its size.
    let result = unsafe {
        CfGetSyncRootInfoByPath(
            path.as_ptr(),
            CF_SYNC_ROOT_INFO_BASIC,
            (&raw mut info).cast(),
            size_of::<CF_SYNC_ROOT_BASIC_INFO>() as u32,
            &mut len,
        )
    };
    result >= 0
}

/// Linux has no common way to find out. Such folders are ordinary ones there.
#[cfg(not(windows))]
pub fn is_synced(_path: &Path) -> bool {
    false
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn finds_mount_points() {
        let mounts = br"25 1 8:1 / / rw - ext4 /dev/sda1 rw
31 25 8:1 /home/me/a /srv/two\040words\134\011x rw shared:1 - ext4 /dev/sda1 rw
";
        let found: Vec<_> = mount_points(mounts).collect();
        assert_eq!(found, [Path::new("/"), Path::new("/srv/two words\\\tx")]);
    }
}
