//! What the user has marked for the bin.

use crate::cleanup::identity::ItemId;
use crate::tree::{NodeId, Tree};

/// Sizes and paths are not kept here, because a running scan can still change them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Marked {
    /// Its number in the app's list of sources.
    pub source: usize,
    pub node: NodeId,
    pub id: ItemId,
}

/// Never holds anything twice, not even as part of a marked folder.
#[derive(Default)]
pub(super) struct Marks(Vec<Marked>);

impl Marks {
    pub fn iter(&self) -> impl Iterator<Item = &Marked> {
        self.0.iter()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn has(&self, source: usize, node: NodeId) -> bool {
        let is_it = |mark: &Marked| (mark.source, mark.node) == (source, node);
        self.0.iter().any(is_it)
    }

    /// The marked folder that `node` is or is in.
    pub fn covering(&self, source: usize, node: NodeId, tree: &Tree) -> Option<NodeId> {
        let of_source = self.0.iter().filter(|mark| mark.source == source);
        let mut nodes = of_source.map(|mark| mark.node);
        nodes.find(|marked| tree.is_inside(node, *marked))
    }

    /// Marks a folder instead of anything marked in it.
    pub fn add(&mut self, mark: Marked, tree: &Tree) {
        self.0
            .retain(|other| other.source != mark.source || !tree.is_inside(other.node, mark.node));
        self.0.push(mark);
    }

    pub fn remove(&mut self, source: usize, node: NodeId) {
        self.keep(|mark| (mark.source, mark.node) != (source, node));
    }

    /// Returns how many were dropped.
    pub fn keep(&mut self, keep: impl FnMut(&Marked) -> bool) -> usize {
        let before = self.0.len();
        self.0.retain(keep);
        before - self.0.len()
    }
}
