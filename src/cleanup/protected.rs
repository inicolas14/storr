//! Places that have to stay.

use std::borrow::Cow;
use std::ffi::OsStr;
#[cfg(windows)]
use std::path::Prefix;
use std::path::{Component, Path, PathBuf};

/// Which places must not go to the bin. Folders that hold one must not either.
#[derive(Clone, Debug, Default)]
pub struct Protected {
    /// With everything in them.
    pub whole: Vec<PathBuf>,
    /// Without what is in them.
    pub itself: Vec<PathBuf>,
    /// Folders that a cloud service keeps the same on several devices.
    pub synced: Vec<PathBuf>,
}

const NEEDED: &str = "The system needs this";
const IN_THE_BIN: &str = if cfg!(windows) {
    "This belongs to the Recycle Bin"
} else {
    "This belongs to the Trash"
};
pub(super) const SYNCED: &str =
    "This syncs with the cloud. Moving it would delete it on your other devices too";

impl Protected {
    /// The places on this PC.
    pub fn here() -> Self {
        let mut places = here();
        for list in [&mut places.whole, &mut places.itself, &mut places.synced] {
            // A scan only sees real paths, but a home folder can be known by a link to it.
            let real: Vec<_> = list.iter().flat_map(std::fs::canonicalize).collect();
            list.extend(real);
        }
        places
    }

    /// Why this must stay, if it does. Looks only at the path, which must be a full one.
    pub fn why_not(&self, path: &Path) -> Option<String> {
        let parts = parts(path);
        if let Some(reason) = why_not_on_any_drive(&parts) {
            return Some(reason.into());
        }
        let is_in = |place: &PathBuf| starts_with(&parts, &self::parts(place));
        let holds = |place: &PathBuf| starts_with(&self::parts(place), &parts);
        let is = |place: &PathBuf| is_in(place) && holds(place);
        let reason = if self.whole.iter().any(is_in) {
            NEEDED
        } else if self.synced.iter().any(is_in) {
            SYNCED
        } else if self.itself.iter().any(is) {
            "This folder has to stay, but you can mark what's in it"
        } else if self.whole.iter().chain(&self.itself).any(holds) {
            "This holds something the system needs"
        } else if self.synced.iter().any(holds) {
            "This holds a folder that syncs with the cloud"
        } else {
            return None;
        };
        Some(reason.into())
    }
}

/// True if both paths are written the same, apart from upper and lower case on Windows.
#[cfg(windows)]
pub(super) fn is_same_path(a: &Path, b: &Path) -> bool {
    let (a, b) = (parts(a), parts(b));
    a.len() == b.len() && starts_with(&a, &b)
}

/// The names in a path, starting with the drive on Windows. The same for `C:\` and `\\?\C:\`.
fn parts(path: &Path) -> Vec<Cow<'_, OsStr>> {
    path.components()
        .filter_map(|part| match part {
            #[cfg(windows)]
            Component::Prefix(prefix) => Some(match prefix.kind() {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                    Cow::Owned(format!("{}:", char::from(letter)).into())
                }
                _ => Cow::Borrowed(prefix.as_os_str()),
            }),
            Component::RootDir => None,
            part => Some(Cow::Borrowed(part.as_os_str())),
        })
        .collect()
}

fn starts_with(path: &[Cow<OsStr>], start: &[Cow<OsStr>]) -> bool {
    path.len() >= start.len() && path.iter().zip(start).all(|(a, b)| is_same_name(a, b))
}

#[cfg(windows)]
fn is_same_name(a: &OsStr, b: &OsStr) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
    let (a, b): (Vec<u16>, Vec<u16>) = (a.encode_wide().collect(), b.encode_wide().collect());
    if a.is_empty() || b.is_empty() {
        return a.is_empty() && b.is_empty();
    }
    // SAFETY: both texts are as long as stated and outlive the call.
    let result =
        unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) };
    result == CSTR_EQUAL
}

#[cfg(windows)]
fn why_not_on_any_drive(parts: &[Cow<OsStr>]) -> Option<&'static str> {
    const SYSTEM: [&str; 9] = [
        "pagefile.sys",
        "hiberfil.sys",
        "swapfile.sys",
        "System Volume Information",
        "Recovery",
        "Boot",
        "bootmgr",
        "EFI",
        "$WinREAgent",
    ];
    let Some(top) = parts.get(1) else {
        return Some("A whole drive has to stay");
    };
    if is_same_name(top, "$Recycle.Bin".as_ref()) {
        return Some(IN_THE_BIN);
    }
    let is_system = SYSTEM.iter().any(|name| is_same_name(top, name.as_ref()));
    is_system.then_some(NEEDED)
}

#[cfg(windows)]
fn here() -> Protected {
    use super::registry::{HKEY_LOCAL_MACHINE, keys, texts};
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86,
        FOLDERID_UserProfiles, FOLDERID_Windows,
    };
    const SYNC_ROOTS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager";
    let synced = keys(HKEY_LOCAL_MACHINE, SYNC_ROOTS);
    let synced = synced.iter().flat_map(|service| {
        let roots = format!(r"{SYNC_ROOTS}\{service}\UserSyncRoots");
        texts(HKEY_LOCAL_MACHINE, &roots)
    });
    let itself = [
        &FOLDERID_UserProfiles,
        &FOLDERID_Profile,
        &FOLDERID_ProgramData,
        &FOLDERID_ProgramFiles,
        &FOLDERID_ProgramFilesX86,
    ];
    Protected {
        whole: known_folder(&FOLDERID_Windows).into_iter().collect(),
        itself: itself.into_iter().filter_map(known_folder).collect(),
        // Nothing but full paths, or an empty one would protect everything.
        synced: synced
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .collect(),
    }
}

#[cfg(windows)]
fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;
    let mut text = std::ptr::null_mut();
    // SAFETY: everything outlives the call, and no token means the current user.
    let result = unsafe { SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut text) };
    let path = (result >= 0 && !text.is_null()).then(|| {
        // SAFETY: on success this is a text that ends in a zero.
        let text = unsafe {
            let len = (0..).take_while(|i| *text.add(*i) != 0).count();
            std::slice::from_raw_parts(text, len)
        };
        PathBuf::from(OsString::from_wide(text))
    });
    // SAFETY: Windows allocated it, also after a failure, and nobody uses it after this.
    unsafe { CoTaskMemFree(text.cast()) };
    path
}

#[cfg(not(windows))]
fn is_same_name(a: &OsStr, b: &OsStr) -> bool {
    a == b
}

#[cfg(not(windows))]
fn why_not_on_any_drive(parts: &[Cow<OsStr>]) -> Option<&'static str> {
    let is_trash = |name: &Cow<OsStr>| {
        let name = name.to_string_lossy();
        let user = name.strip_prefix(".Trash-");
        name == ".Trash" || user.is_some_and(|user| user.parse::<u32>().is_ok())
    };
    if parts.is_empty() {
        Some("A whole drive has to stay")
    } else if parts.iter().any(is_trash) {
        Some(IN_THE_BIN)
    } else {
        None
    }
}

#[cfg(not(windows))]
fn here() -> Protected {
    let whole = [
        "/boot",
        "/etc",
        "/usr",
        "/bin",
        "/sbin",
        "/lib",
        "/lib32",
        "/lib64",
        "/libx32",
        "/proc",
        "/sys",
        "/dev",
        "/run",
        "/lost+found",
    ];
    let mut whole: Vec<PathBuf> = whole.map(PathBuf::from).into();
    whole.extend(home_trash());
    let mut itself: Vec<PathBuf> = ["/home", "/var", "/opt", "/root"].map(PathBuf::from).into();
    itself.extend(home());
    Protected {
        whole,
        itself,
        synced: Vec::new(),
    }
}

#[cfg(not(windows))]
fn home() -> Option<PathBuf> {
    std::env::home_dir().filter(|home| home.is_absolute())
}

/// Where the Trash of this user is.
#[cfg(not(windows))]
pub(super) fn home_trash() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let data = data.filter(|data| data.is_absolute());
    Some(
        data.or_else(|| Some(home()?.join(".local/share")))?
            .join("Trash"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(paths: &[&str]) -> Vec<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    #[track_caller]
    fn check(places: &Protected, stays: &[&str], can_go: &[&str]) {
        for path in stays {
            assert!(places.why_not(path.as_ref()).is_some(), "{path} can go");
        }
        for path in can_go {
            assert_eq!(places.why_not(path.as_ref()), None, "{path}");
        }
    }

    #[cfg(windows)]
    fn places() -> Protected {
        Protected {
            whole: paths(&[r"C:\Windows"]),
            itself: paths(&[r"C:\Users", r"C:\Users\me", r"D:\Work\Home"]),
            synced: paths(&[r"C:\Users\me\OneDrive"]),
        }
    }

    #[cfg(windows)]
    #[test]
    fn whole_places_cover_their_contents() {
        check(
            &places(),
            &[
                r"C:\Windows",
                r"C:\Windows\Temp\x",
                r"c:\WINDOWS",
                r"\\?\C:\Windows",
            ],
            &[r"C:\WindowsOld", r"C:\Windows.old", r"D:\Windows"],
        );
    }

    #[cfg(windows)]
    #[test]
    fn other_places_cover_only_themselves() {
        let reason = places().why_not(r"\\?\C:\users\ME".as_ref()).unwrap();
        assert_eq!(
            reason,
            "This folder has to stay, but you can mark what's in it"
        );
        check(&places(), &[], &[r"C:\Users\me\Downloads", r"C:\Users\you"]);
    }

    #[cfg(windows)]
    #[test]
    fn folders_above_protected_ones_stay() {
        let reason = places().why_not(r"D:\Work".as_ref()).unwrap();
        assert_eq!(reason, "This holds something the system needs");
        check(&places(), &[], &[r"D:\Work\Other"]);
    }

    #[cfg(windows)]
    #[test]
    fn system_items_stay_on_every_drive() {
        check(
            &places(),
            &[
                r"D:\pagefile.sys",
                r"D:\HiberFil.sys",
                r"D:\swapfile.sys",
                r"D:\$RECYCLE.BIN\S-1-5\$R1.txt",
                r"D:\System Volume Information",
                r"D:\Recovery",
                r"D:\Boot",
                r"D:\EFI",
                r"D:\bootmgr",
                r"C:\",
                r"\\?\D:\",
                r"\\?\UNC\server\share\",
            ],
            &[r"D:\old\pagefile.sys", r"D:\boots"],
        );
    }

    #[cfg(windows)]
    #[test]
    fn synced_folders_stay() {
        let reason = |path: &str| places().why_not(path.as_ref()).unwrap();
        assert_eq!(reason(r"C:\Users\me\OneDrive\a\b"), SYNCED);
        assert_eq!(reason(r"C:\Users\me\onedrive"), SYNCED);
        let mut above = places();
        above.synced = paths(&[r"D:\Sync\Drive"]);
        assert_eq!(
            above.why_not(r"D:\Sync".as_ref()).unwrap(),
            "This holds a folder that syncs with the cloud"
        );
    }

    #[cfg(windows)]
    #[test]
    fn this_pc_is_protected() {
        let windows = std::env::var("SystemRoot").unwrap();
        let profile = std::env::var("USERPROFILE").unwrap();
        let temporary = format!(r"{profile}\storr has no such folder");
        check(
            &Protected::here(),
            &[&windows, &format!(r"{windows}\System32"), &profile],
            &[&temporary],
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn system_folders_stay() {
        let mut places = here();
        places.itself.extend(paths(&["/data/work/home"]));
        check(
            &places,
            &[
                "/",
                "/usr",
                "/usr/share/x",
                "/lib64",
                "/proc/1",
                "/run/x",
                "/home",
                "/var",
                "/opt",
                "/data/work",
                "/data/.Trash-1000/files/x",
                "/data/.Trash",
                "/lost+found",
            ],
            &[
                "/usrlocal",
                "/USR",
                "/library",
                "/home/someone",
                "/var/log/x",
                "/data/work/other",
                "/data/.Trash-can",
            ],
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn this_pc_is_protected() {
        let home = home().unwrap();
        let places = Protected::here();
        assert!(places.why_not(&home).is_some());
        assert_eq!(places.why_not(&home.join("storr has no such folder")), None);
        assert!(places.why_not(&home_trash().unwrap()).is_some());
    }
}
