//! The Recycle Bin.
//!
//! The usual ways to recycle can end in deleting for good, for example when an item is too large.
//! `ITransferSource::RecycleItem` without flags fails instead, and leaves the item alone.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr;

use windows::Win32::Foundation::{E_ACCESSDENIED, ERROR_ACCESS_DENIED};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    BHID_Transfer, COPYENGINE_E_ACCESS_DENIED_DEST, COPYENGINE_E_ACCESS_DENIED_SRC,
    COPYENGINE_E_RECYCLE_BIN_NOT_FOUND, COPYENGINE_E_RECYCLE_SIZE_TOO_BIG,
    COPYENGINE_E_SHARING_VIOLATION_DEST, COPYENGINE_E_SHARING_VIOLATION_SRC,
    FOLDERID_RecycleBinFolder, IShellItem, ITransferSource, KF_FLAG_DEFAULT,
    SHCreateItemFromParsingName, SHGetKnownFolderItem, SIGDN_FILESYSPATH,
};
use windows::core::{Error, PCWSTR};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
};
use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};

use super::identity::look;
use super::protected::is_same_path;
use super::registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, number};
use super::{Bin, Target};
use crate::entry::EntryKind;
use crate::listing::windows::file_sizes;
use crate::listing::{Lister, OsLister, item_path};
use crate::ui::text::{Units, size};

const NO_BIN: &str = "This drive has no Recycle Bin";

/// Works only on the thread that opened it.
pub struct OsBin {
    bin: IShellItem,
    /// Last, because everything else has to go before COM does.
    _com: Com,
}

impl OsBin {
    pub fn open() -> io::Result<Self> {
        let com = Com::start()?;
        // SAFETY: COM is running on this thread, and no token means the current user.
        let bin =
            unsafe { SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) };
        Ok(Self {
            bin: bin?,
            _com: com,
        })
    }

    /// The last step of [`Bin::put`], which has checked that there is room.
    fn recycle(&self, target: &Target) -> Result<(), String> {
        // The shell does not know the long form of paths. It changes some names on the way, and
        // could then come up with another file.
        let plain = wide(plain(&target.path));
        // SAFETY: COM is running on this thread, and the path ends in a zero.
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(plain.as_ptr()), None) }
            .map_err(explain)?;
        // For long paths it answers with short names, such as `PROGRA~1`. The ID alone is not
        // enough, because hard links share it.
        let is_same = std::fs::canonicalize(path_of(&item)?).is_ok_and(|path| {
            is_same_path(&path, &target.path) && look(&path).is_ok_and(|seen| seen.id == target.id)
        });
        if !is_same {
            return Err("Windows would confuse this name with another one".into());
        }
        // SAFETY: COM is running on this thread.
        let recycled = unsafe {
            item.GetParent()
                .and_then(|parent| parent.BindToHandler(None, &BHID_Transfer))
                .and_then(|source: ITransferSource| source.RecycleItem(&item, &self.bin, 0))
        };
        let recycled = path_of(&recycled.map_err(explain)?)?;
        let is_gone = std::fs::symlink_metadata(&target.path)
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        if is_gone && std::fs::symlink_metadata(recycled).is_ok() {
            Ok(())
        } else {
            Err("Windows didn't confirm the move".into())
        }
    }
}

impl Bin for OsBin {
    fn put(&mut self, target: &Target) -> Result<(), String> {
        let settings = settings(&target.path).ok_or(NO_BIN)?;
        check_room(&settings, target)?;
        self.recycle(target)
    }
}

fn check_room(settings: &BinSettings, target: &Target) -> Result<(), String> {
    let bytes = measure(target).map_err(|error| match target.kind {
        EntryKind::Dir => "storr couldn't read everything in this folder".into(),
        _ => error.to_string(),
    })?;
    why_no_room(settings, bytes).map_or(Ok(()), Err)
}

/// The length of everything in an item right now. The sizes from the scan would not do: they count
/// repeated hard links as nothing, and the item may have grown since. Listings can be out of date
/// too, so this asks about each file.
fn measure(target: &Target) -> io::Result<u64> {
    if target.kind != EntryKind::Dir {
        return Ok(file_sizes(&target.path)?.apparent);
    }
    let lister = OsLister::for_root(&target.path)?;
    let mut folders = vec![target.path.clone()];
    let mut entries = Vec::new();
    let mut total = 0_u64;
    while let Some(folder) = folders.pop() {
        lister.list(&folder, &mut entries)?;
        for entry in entries.drain(..) {
            let path = item_path(&folder, &entry.name);
            match entry.kind {
                EntryKind::Dir => folders.push(path),
                EntryKind::File => total = total.saturating_add(file_sizes(&path)?.apparent),
                EntryKind::Link | EntryKind::Mount | EntryKind::Other => {}
            }
        }
    }
    Ok(total)
}

/// Keeps COM running on this thread.
struct Com(std::marker::PhantomData<*const ()>); // cannot go to another thread

impl Com {
    fn start() -> io::Result<Self> {
        // SAFETY: every success is matched by one `CoUninitialize` on the same thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok()?;
        Ok(Self(std::marker::PhantomData))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: matches the call in `start`.
        unsafe { CoUninitialize() };
    }
}

/// The Recycle Bin of one drive. Sizes are in bytes.
#[derive(Clone, Copy, Debug)]
struct BinSettings {
    turned_off: bool,
    limit: u64,
    used: u64,
}

/// Why this many more bytes must not go in, if so. Windows would make room for them by deleting
/// the oldest items in the bin.
fn why_no_room(settings: &BinSettings, bytes: u64) -> Option<String> {
    let units = Units::here();
    let room = settings.limit.saturating_sub(settings.used);
    if settings.turned_off {
        Some("The Recycle Bin is turned off for this drive".into())
    } else if bytes > settings.limit {
        let limit = size(settings.limit, units);
        Some(format!("Larger than the Recycle Bin ({limit})"))
    } else if bytes > room {
        let room = size(room, units);
        Some(format!(
            "The Recycle Bin has room for {room}. More would push out older items"
        ))
    } else {
        None
    }
}

/// The settings for the drive that an item is on. `None` if it cannot have a Recycle Bin.
fn settings(path: &Path) -> Option<BinSettings> {
    const BINS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket";
    const POLICIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

    let mut root = vec![0; 1 << 15]; // room for the longest path
    // SAFETY: the path ends in a zero, and the buffer is as long as stated.
    let ok = unsafe {
        GetVolumePathNameW(
            wide(path.as_os_str()).as_ptr(),
            root.as_mut_ptr(),
            root.len() as u32,
        )
    };
    let root = (ok != 0).then(|| plain(Path::new(&until_zero(&root))))?;
    let root = wide(root);

    let mut volume = [0; 50]; // what Windows asks for
    // SAFETY: the path ends in a zero, and the buffer is as long as stated.
    let ok = unsafe {
        GetVolumeNameForVolumeMountPointW(root.as_ptr(), volume.as_mut_ptr(), volume.len() as u32)
    };
    let volume = (ok != 0).then(|| until_zero(&volume))?;
    let volume = volume.to_str()?.strip_prefix(r"\\?\Volume")?;
    let key = format!(r"{BINS}\Volume\{}", volume.trim_end_matches('\\'));

    let mut held = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the path ends in a zero, and `held` states its own size.
    if unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut held) } < 0 {
        return None;
    }

    let turned_off = number(HKEY_CURRENT_USER, &key, "NukeOnDelete")
        .or_else(|| number(HKEY_CURRENT_USER, BINS, "NukeOnDelete"));
    let policies = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .map(|root| number(root, POLICIES, "NoRecycleFiles"));
    let is_on = |setting: Option<u32>| setting.is_some_and(|value| value != 0);
    let limit =
        number(HKEY_CURRENT_USER, &key, "MaxCapacity").map(|megabytes| u64::from(megabytes) << 20);
    Some(BinSettings {
        turned_off: is_on(turned_off) || policies.into_iter().any(is_on),
        // Until someone opens these settings, Windows uses a limit of its own, which is higher.
        limit: limit.or_else(|| Some(drive_size(&root)? / 20))?,
        used: held.i64Size.max(0) as u64,
    })
}

fn drive_size(root: &[u16]) -> Option<u64> {
    let mut total = 0;
    // SAFETY: `root` ends in a zero, `total` outlives the call, and the other outputs are optional.
    let ok =
        unsafe { GetDiskFreeSpaceExW(root.as_ptr(), ptr::null_mut(), &mut total, ptr::null_mut()) };
    (ok != 0).then_some(total)
}

/// Where the shell thinks an item is, in the form without a length limit.
fn path_of(item: &IShellItem) -> Result<PathBuf, String> {
    // SAFETY: COM is running on this thread. The text ends in a zero, and is freed once.
    unsafe {
        let text = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(explain)?;
        let path = OsString::from_wide(text.as_wide());
        CoTaskMemFree(Some(text.0.cast()));
        let mut full = OsString::from(r"\\?\");
        full.push(path);
        Ok(full.into())
    }
}

/// `C:\` for `\\?\C:\`, which is all that older parts of Windows understand.
fn plain(path: &Path) -> OsString {
    let text: Vec<u16> = path.as_os_str().encode_wide().collect();
    let starts_with = |start: &str| text.starts_with(&start.encode_utf16().collect::<Vec<_>>());
    if starts_with(r"\\?\UNC\") {
        let mut plain = OsString::from(r"\\");
        plain.push(OsString::from_wide(&text[8..]));
        plain
    } else if starts_with(r"\\?\") {
        OsString::from_wide(&text[4..])
    } else {
        path.into()
    }
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn until_zero(text: &[u16]) -> OsString {
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    OsString::from_wide(&text[..end])
}

fn explain(error: Error) -> String {
    match error.code() {
        COPYENGINE_E_SHARING_VIOLATION_SRC | COPYENGINE_E_SHARING_VIOLATION_DEST => {
            "In use by another program".into()
        }
        COPYENGINE_E_RECYCLE_SIZE_TOO_BIG => "Larger than the Recycle Bin".into(),
        COPYENGINE_E_RECYCLE_BIN_NOT_FOUND => NO_BIN.into(),
        code if [
            COPYENGINE_E_ACCESS_DENIED_SRC,
            COPYENGINE_E_ACCESS_DENIED_DEST,
            E_ACCESSDENIED,
            ERROR_ACCESS_DENIED.to_hresult(),
        ]
        .contains(&code) =>
        {
            "You don't have permission to move this".into()
        }
        code => match error.message().trim() {
            "" => format!("Windows refused, with error {:#010x}", code.0),
            message => message.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::process::Command;

    use super::super::identity::look;
    use super::*;
    use crate::listing::normalize_root;

    #[test]
    fn paths_get_their_short_form() {
        let plain = |path: &str| plain(path.as_ref()).into_string().unwrap();
        assert_eq!(plain(r"\\?\C:\a"), r"C:\a");
        assert_eq!(plain(r"\\?\UNC\server\share"), r"\\server\share");
        assert_eq!(plain(r"C:\a"), r"C:\a");
    }

    const GB: u64 = 1 << 30;

    #[test]
    fn room_is_checked_first() {
        let bin = BinSettings {
            turned_off: false,
            limit: 26 * GB,
            used: 20 * GB,
        };
        let why = |bytes| why_no_room(&bin, bytes);
        assert_eq!(why(6 * GB), None);
        assert_eq!(
            why(7 * GB).unwrap(),
            "The Recycle Bin has room for 6.0 GB. More would push out older items"
        );
        assert_eq!(why(30 * GB).unwrap(), "Larger than the Recycle Bin (26 GB)");
        assert!(why(u64::MAX).is_some());
        let overfull = BinSettings {
            used: 32 * GB,
            ..bin
        };
        assert!(why_no_room(&overfull, 1).is_some());
        let off = BinSettings {
            turned_off: true,
            ..bin
        };
        assert_eq!(
            why_no_room(&off, 0).unwrap(),
            "The Recycle Bin is turned off for this drive"
        );
    }

    /// The sizes from the scan leave out repeated hard links, and get old.
    #[test]
    fn room_is_checked_with_current_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let top = normalize_root(dir.path()).unwrap();
        let target = |path: PathBuf| {
            let seen = look(&path).unwrap();
            Target {
                path,
                kind: seen.kind,
                id: seen.id,
            }
        };
        let room = |limit| BinSettings {
            turned_off: false,
            limit,
            used: 0,
        };
        let folder = top.join("folder");
        fs::create_dir_all(folder.join("deep")).unwrap();
        fs::write(folder.join("file"), [1; 1000]).unwrap();
        fs::hard_link(folder.join("file"), folder.join("deep/link")).unwrap();
        fs::hard_link(folder.join("file"), top.join("outside")).unwrap();
        for (path, length) in [("folder", 2000), ("outside", 1000)] {
            let target = target(top.join(path));
            assert_eq!(check_room(&room(length), &target), Ok(()), "{path}");
            assert!(check_room(&room(length - 1), &target).is_err(), "{path}");
        }

        // Growing through one name leaves the old length in the listings of the others.
        let (folder, outside) = (target(folder), target(top.join("outside")));
        fs::write(top.join("folder/file"), [1; 3000]).unwrap();
        for (target, length) in [(folder, 6000), (outside, 3000)] {
            assert_eq!(check_room(&room(length), &target), Ok(()));
            assert!(check_room(&room(length - 1), &target).is_err());
        }
    }

    #[test]
    fn reads_the_settings_of_a_drive() {
        let temporary = normalize_root(&std::env::temp_dir()).unwrap();
        let settings = settings(&temporary).unwrap();
        assert!(settings.limit > 0, "{settings:?}");
        assert!(super::settings(r"\\?\UNC\localhost\none\x".as_ref()).is_none());
    }

    /// If storr's own check of the room were ever wrong, Windows must still not delete the item.
    #[test]
    fn too_large_items_stay() {
        let dir = tempfile::tempdir().unwrap();
        let top = normalize_root(dir.path()).unwrap();
        let settings = settings(&top).unwrap();
        if settings.used > 0 || settings.turned_off {
            println!("skipped: the Recycle Bin is in use");
            return;
        }
        let path = top.join("huge");
        let file = File::create(&path).unwrap();
        let output = Command::new("fsutil")
            .args(["sparse", "setflag"])
            .arg(dir.path().join("huge"))
            .output()
            .unwrap();
        if !output.status.success() {
            println!("skipped: this drive can't hold a file larger than itself");
            return;
        }
        file.set_len(settings.limit + GB).unwrap();
        drop(file);
        let seen = look(&path).unwrap();
        let target = Target {
            path: path.clone(),
            kind: seen.kind,
            id: seen.id,
        };

        let mut bin = OsBin::open().unwrap();
        let reason = bin.put(&target).unwrap_err();
        assert!(reason.contains("Bin ("), "not storr's own check: {reason}");
        assert_eq!(
            bin.recycle(&target).unwrap_err(),
            "Larger than the Recycle Bin"
        );
        assert_eq!(fs::metadata(&path).unwrap().len(), settings.limit + GB);
    }
}
