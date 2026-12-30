//! The list of marked items, and what became of them.

use std::path::PathBuf;

use super::marks::Marked;
use super::motion::Spring;

pub struct Panel {
    /// Largest first.
    pub rows: Vec<Row>,
    /// Its place in `rows`.
    pub selected: usize,
    pub state: PanelState,
    /// True once the rest of the items is to stay.
    pub is_stopping: bool,
    /// How far below its place it is, in pixels.
    pub slide: Spring,
}

pub struct Row {
    pub path: PathBuf,
    pub size: u64,
    pub is_folder: bool,
    /// `None` until it was its turn. If it stayed, this says why.
    pub result: Option<Result<(), String>>,
    pub(super) mark: Marked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelState {
    /// Nothing happens until the user confirms.
    Review,
    /// The row whose turn it is.
    Moving(usize),
    /// Only shown if something stayed.
    Finished,
}
