//! Lists the contents of a single folder, with sizes.

use std::io;
use std::path::{Path, PathBuf};

use crate::entry::Entry;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "linux")]
pub use linux::OsLister;
#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
pub use windows::OsLister;

/// Lists one folder at a time. Shared between scanning threads.
pub trait Lister: Send + Sync {
    /// Appends everything directly inside `dir` to `out`.
    fn list(&self, dir: &Path, out: &mut Vec<Entry>) -> io::Result<()>;
}

/// Turns what a person typed into the full path of an existing folder.
///
/// On Windows the result is in `\\?\` form, which has no length limit.
pub fn normalize_root(path: &Path) -> io::Result<PathBuf> {
    let root = std::fs::canonicalize(whole_drive(path))?;
    if !root.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    Ok(root)
}

/// To Windows, `D:` means the current folder on D. People mean the drive.
#[cfg(windows)]
fn whole_drive(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut parts = path.components();
    match (parts.next(), parts.next()) {
        (Some(Component::Prefix(drive)), None) => {
            let mut whole = drive.as_os_str().to_owned();
            whole.push("\\");
            whole.into()
        }
        _ => path.to_owned(),
    }
}

#[cfg(not(windows))]
fn whole_drive(path: &Path) -> PathBuf {
    path.to_owned()
}
