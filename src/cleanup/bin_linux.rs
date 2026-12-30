//! The Trash, as described in version 1.0 of the freedesktop.org Trash specification.
//!
//! Items only ever change their place on the same drive. Moving to another one would mean copying
//! and then deleting.

use std::ffi::OsStr;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use rustix::fd::OwnedFd;
use rustix::fs::{
    AtFlags, CWD, FileType, Mode, OFlags, RenameFlags, Stat, lstat, mkdirat, openat, renameat,
    renameat_with, statat, unlinkat,
};
use rustix::io::Errno;
use rustix::process::getuid;

use super::identity::{look_in, open_folder};
use super::protected::home_trash;
use super::{Bin, Target};
use crate::listing::linux::device;

/// Names in the Trash are cut to this many bytes, so that an ending still fits.
const LONGEST_NAME: usize = 200;

pub struct OsBin {
    home: Option<PathBuf>,
}

impl OsBin {
    /// The Trash of this user.
    pub fn open() -> io::Result<Self> {
        Ok(Self { home: home_trash() })
    }

    /// Uses another folder as the user's own Trash.
    pub fn with_home(trash: PathBuf) -> Self {
        Self { home: Some(trash) }
    }

    /// The Trash for an item, and the path to write down for it there.
    fn trash_for<'a>(&self, target: &'a Target) -> Result<(PathBuf, &'a Path), String> {
        if let Some(home) = &self.home
            && nearest(home).is_some_and(|(_, data)| device(&data) == target.id.volume)
        {
            // Its path may lead through links, because this user has set it up that way.
            let real = make_folders(home).and_then(|()| std::fs::canonicalize(home));
            return Ok((real.map_err(|error| no_trash(&error))?, &target.path));
        }
        // The highest folder that is still on the drive of the item.
        let is_here =
            |path: &&Path| lstat(*path).is_ok_and(|data| device(&data) == target.id.volume);
        let top = target.path.ancestors().skip(1).take_while(is_here).last();
        let top = top.ok_or("This drive has no Trash")?;
        let trash = top_trash(top, getuid().as_raw()).map_err(|error| no_trash(&error))?;
        let relative = target.path.strip_prefix(top).unwrap_or(&target.path);
        Ok((trash, relative))
    }
}

impl Bin for OsBin {
    fn put(&mut self, target: &Target) -> Result<(), String> {
        let place = target.path.parent().zip(target.path.file_name());
        let (folder, name) = place.ok_or("A whole drive has to stay")?;
        let (trash, original) = self.trash_for(target)?;
        let put = || -> io::Result<()> {
            let files = open_folder(&trash.join("files"))?;
            let info = open_folder(&trash.join("info"))?;
            let folder = open_folder(folder)?;
            if look_in(&folder, name)?.id != target.id {
                return Err(io::Error::other("It changed since you marked it"));
            }
            put(&folder, name, &files, &info, &describe(original))
        };
        put().map_err(|error| match error.kind() {
            io::ErrorKind::CrossesDevices => {
                "The Trash is on another drive, and storr doesn't copy".into()
            }
            io::ErrorKind::ResourceBusy => "In use, or a drive is mounted in it".into(),
            _ => error.to_string(),
        })
    }
}

fn no_trash(error: &io::Error) -> String {
    format!("No Trash can be made on this drive: {error}")
}

/// Moves `name` out of `folder` into `files`, under a name that is free there.
fn put(
    folder: &OwnedFd,
    name: &OsStr,
    files: &OwnedFd,
    info: &OwnedFd,
    description: &[u8],
) -> io::Result<()> {
    let short = cut(name);
    for attempt in 1_u32.. {
        let mut new = short.to_owned();
        if attempt > 1 {
            new.push(format!(".{attempt}"));
        }
        let mut receipt = new.clone();
        receipt.push(".trashinfo");

        // Making this file first is what reserves the name.
        let flags = OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC;
        let file = match openat(info, &receipt, flags, Mode::RUSR | Mode::WUSR) {
            Err(Errno::EXIST) => continue,
            file => file?,
        };
        let moved = std::fs::File::from(file)
            .write_all(description)
            .and_then(|()| Ok(rename_to_free(folder, name, files, &new)?));
        if let Err(error) = moved {
            // Nothing was moved, so this only takes back the file made above.
            let _ = unlinkat(info, &receipt, AtFlags::empty()); // allowed: our own receipt
            if error.kind() == io::ErrorKind::AlreadyExists {
                continue;
            }
            return Err(error);
        }
        return Ok(());
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Moves an item, but never over another one.
fn rename_to_free(from: &OwnedFd, name: &OsStr, to: &OwnedFd, new: &OsStr) -> Result<(), Errno> {
    match renameat_with(from, name, to, new, RenameFlags::NOREPLACE) {
        // Not every file system can do this in one step.
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => {
            match statat(to, new, AtFlags::SYMLINK_NOFOLLOW) {
                Err(Errno::NOENT) => renameat(from, name, to, new),
                Ok(_) => Err(Errno::EXIST),
                Err(error) => Err(error),
            }
        }
        result => result,
    }
}

/// The Trash at the top of a drive.
fn top_trash(top: &Path, user: u32) -> io::Result<PathBuf> {
    // Some administrators make one for everybody. It is only safe if users can't touch each
    // other's items in it, and if it does not lead elsewhere.
    let shared = top.join(".Trash");
    let is_safe = |data: Stat| {
        let mode = Mode::from_raw_mode(data.st_mode);
        FileType::from_raw_mode(data.st_mode) == FileType::Directory && mode.contains(Mode::SVTX)
    };
    if lstat(&shared).is_ok_and(is_safe) {
        let own = shared.join(user.to_string());
        if make_folders(&own).is_ok() && is_own(&own, user) {
            return Ok(own);
        }
    }
    let own = top.join(format!(".Trash-{user}"));
    make_folders(&own)?;
    if !is_own(&own, user) {
        return Err(io::Error::other("it belongs to someone else"));
    }
    Ok(own)
}

fn is_own(folder: &Path, user: u32) -> bool {
    lstat(folder).is_ok_and(|data| {
        FileType::from_raw_mode(data.st_mode) == FileType::Directory && data.st_uid == user
    })
}

/// Makes a Trash folder with what belongs in it, unless it is there already.
fn make_folders(trash: &Path) -> io::Result<()> {
    let missing: Vec<&Path> = trash
        .ancestors()
        .take_while(|path| matches!(lstat(*path), Err(Errno::NOENT)))
        .collect();
    let inside = [trash.join("files"), trash.join("info")];
    let inside = inside.iter().map(PathBuf::as_path);
    for folder in missing.into_iter().rev().chain(inside) {
        match mkdirat(CWD, folder, Mode::RWXU) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// The path itself, or the nearest folder above it that exists.
fn nearest(path: &Path) -> Option<(&Path, Stat)> {
    path.ancestors()
        .find_map(|path| Some((path, rustix::fs::stat(path).ok()?)))
}

fn cut(name: &OsStr) -> &OsStr {
    let bytes = name.as_bytes();
    if bytes.len() <= LONGEST_NAME {
        return name;
    }
    let is_start = |at: &usize| bytes[*at] & 0b1100_0000 != 0b1000_0000;
    let end = (LONGEST_NAME - 3..=LONGEST_NAME).rev().find(is_start);
    OsStr::from_bytes(&bytes[..end.unwrap_or(LONGEST_NAME)])
}

/// What file managers read to put the item back.
fn describe(original: &Path) -> Vec<u8> {
    let path = encode(original.as_os_str());
    format!("[Trash Info]\nPath={path}\nDeletionDate={}\n", now()).into_bytes()
}

/// Escapes a path as in a web address.
fn encode(path: &OsStr) -> String {
    let mut text = String::new();
    for byte in path.as_bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                text.push(char::from(*byte));
            }
            _ => text += &format!("%{byte:02X}"),
        }
    }
    text
}

/// The local date and time.
fn now() -> String {
    // SAFETY: a null pointer means that only the return value is used. `local` holds plain numbers,
    // for which zero is valid, and `localtime_r` fills it in.
    let local = unsafe {
        let seconds = libc::time(std::ptr::null_mut());
        let mut local: libc::tm = std::mem::zeroed();
        libc::localtime_r(&seconds, &mut local);
        local
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        local.tm_year + 1900,
        local.tm_mon + 1,
        local.tm_mday,
        local.tm_hour,
        local.tm_min,
        local.tm_sec
    )
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs::{self, Permissions};
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    #[test]
    fn an_unsafe_shared_trash_is_not_used() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path();
        let user = getuid().as_raw();
        let own = top.join(format!(".Trash-{user}"));
        let shared = top.join(".Trash");

        fs::create_dir(&shared).unwrap();
        fs::set_permissions(&shared, Permissions::from_mode(0o777)).unwrap();
        assert_eq!(top_trash(top, user).unwrap(), own, "without the sticky bit");

        fs::set_permissions(&shared, Permissions::from_mode(0o1777)).unwrap();
        let safe = shared.join(user.to_string());
        assert_eq!(top_trash(top, user).unwrap(), safe);
        assert!(safe.join("files").is_dir() && safe.join("info").is_dir());

        fs::rename(&shared, top.join("elsewhere")).unwrap();
        symlink(top.join("elsewhere"), &shared).unwrap();
        assert_eq!(top_trash(top, user).unwrap(), own, "through a link");
    }

    #[test]
    fn a_trash_that_leads_elsewhere_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let user = getuid().as_raw();
        symlink(target.path(), dir.path().join(format!(".Trash-{user}"))).unwrap();
        assert!(top_trash(dir.path(), user).is_err());
    }

    #[test]
    fn long_names_are_cut_between_characters() {
        let name = OsString::from("é".repeat(127));
        assert_eq!(cut(&name).to_str().unwrap().chars().count(), 100);
        let name = OsString::from("aé".to_owned() + &"é".repeat(120));
        assert_eq!(cut(&name).len(), 199);
        let broken = OsString::from_vec(vec![0x80; 255]);
        assert_eq!(cut(&broken).len(), LONGEST_NAME);
        assert_eq!(cut("short".as_ref()), "short");
    }
}
