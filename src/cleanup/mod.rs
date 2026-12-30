//! Moves items to the Recycle Bin, or the Trash on Linux. Never deletes anything.

use std::path::PathBuf;

use crate::entry::EntryKind;
use identity::ItemId;

#[cfg(target_os = "linux")]
mod bin_linux;
#[cfg(target_os = "linux")]
pub use bin_linux::OsBin;
#[cfg(windows)]
mod bin_windows;
#[cfg(windows)]
pub use bin_windows::OsBin;
pub mod identity;
pub mod protected;
#[cfg(windows)]
mod registry;

/// An item that is about to go to the bin, as it was when it was marked.
#[derive(Clone, Debug)]
pub struct Target {
    /// The full path, as a scan writes it.
    pub path: PathBuf,
    pub kind: EntryKind,
    pub id: ItemId,
    /// The length of everything in it.
    pub bytes: u64,
}

/// Where items go.
pub trait Bin {
    /// Moves one item, or leaves it as it is and says why.
    fn put(&mut self, target: &Target) -> Result<(), String>;
}
