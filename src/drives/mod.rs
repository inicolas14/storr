//! Lists the drives of this computer with their used space, without scanning them.

use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

/// A drive that can be scanned.
#[derive(Clone, Debug)]
pub struct Drive {
    /// What people call it: `C: System` on Windows, the mount path on Linux.
    pub name: String,
    pub root: PathBuf,
    pub used: u64,
    pub total: u64,
}

/// Every local and removable drive, sorted by root. Network drives are left out, because asking
/// about one that is gone can take a long time.
pub fn drives() -> Vec<Drive> {
    #[cfg(target_os = "linux")]
    let mut drives = linux::drives();
    #[cfg(windows)]
    let mut drives = windows::drives();
    drives.sort_by(|a, b| a.root.cmp(&b.root));
    drives
}
