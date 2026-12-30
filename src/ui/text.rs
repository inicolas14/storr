//! Sizes and names as text that is safe to show.

/// How sizes are labelled. Both count in steps of 1024.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Units {
    /// GB, as in Explorer.
    Windows,
    /// GiB.
    Linux,
}

impl Units {
    /// What people on this system are used to.
    pub fn here() -> Self {
        if cfg!(windows) {
            Units::Windows
        } else {
            Units::Linux
        }
    }
}
