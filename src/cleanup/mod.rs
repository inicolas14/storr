//! Moves items to the Recycle Bin, or the Trash on Linux. Never deletes anything.

pub mod identity;
pub mod protected;
#[cfg(windows)]
mod registry;
