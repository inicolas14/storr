//! Everything a scan has found so far, with running totals for each folder.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::PathBuf;

use crate::entry::{EntryKind, FileId};
use crate::listing::item_path;
use crate::scanner::{DirId, Found, Message};

/// Identifies an item in a [`Tree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sizes {
    /// Length of the contents.
    pub apparent: u64,
    /// Space used on this disk.
    pub on_disk: u64,
}

impl Sizes {
    /// Stops at the largest number instead of failing. Damaged disks can report absurd sizes.
    fn add(&mut self, other: Sizes) {
        self.apparent = self.apparent.saturating_add(other.apparent);
        self.on_disk = self.on_disk.saturating_add(other.on_disk);
    }

    fn subtract(&mut self, other: Sizes) {
        self.apparent = self.apparent.saturating_sub(other.apparent);
        self.on_disk = self.on_disk.saturating_sub(other.on_disk);
    }
}

/// Kept small, because a drive can hold millions of these.
struct Node {
    sizes: Sizes,
    parent: u32,
    name_start: u32,
    name_len: u16,
    kind: EntryKind,
    repeat_link: bool,
    /// Taken out after the scan. It keeps its place, because others refer to items by number.
    removed: bool,
}

/// What only folders need. The items in a folder sit side by side, so it is enough to know where
/// they begin.
struct Folder {
    node: NodeId,
    first_child: u32,
    child_count: u32,
}

impl Folder {
    fn new(node: NodeId) -> Self {
        Self {
            node,
            first_child: 0,
            child_count: 0,
        }
    }
}

const ROOT: NodeId = NodeId(0);

pub struct Tree {
    root: PathBuf,
    nodes: Vec<Node>,
    /// In the same order as their nodes, so that one can be found quickly.
    folders: Vec<Folder>,
    /// All names, one after another.
    names: Vec<u8>,
    /// The node for each `DirId`.
    dirs: Vec<NodeId>,
    seen: HashSet<FileId>,
    unread: Vec<(NodeId, String)>,
    files: u64,
    finished: bool,
}

impl Tree {
    pub const ROOT: NodeId = ROOT;

    pub fn new(root: PathBuf) -> Self {
        let node = Node {
            sizes: Sizes::default(),
            parent: ROOT.0,
            name_start: 0,
            name_len: 0,
            kind: EntryKind::Dir,
            repeat_link: false,
            removed: false,
        };
        Self {
            root,
            nodes: vec![node],
            folders: vec![Folder::new(ROOT)],
            names: Vec::new(),
            dirs: vec![ROOT],
            seen: HashSet::new(),
            unread: Vec::new(),
            files: 0,
            finished: false,
        }
    }

    /// Takes in one step of a scan. Messages must arrive in the order the scan sent them.
    pub fn apply(&mut self, message: Message) {
        match message {
            Message::Listed {
                dir,
                found,
                problem,
            } => {
                let folder = self.dirs[dir.0 as usize];
                self.add(folder, found);
                self.unread.extend(problem.map(|reason| (folder, reason)));
            }
            Message::Done => self.finished = true,
        }
    }

    fn add(&mut self, folder: NodeId, found: Vec<Found>) {
        let first_child = index(self.nodes.len());
        let mut total = Sizes::default();
        for item in &found {
            let id = NodeId(index(self.nodes.len()));
            let entry = &item.entry;
            let repeat_link = entry.key.is_some_and(|key| !self.seen.insert(key));
            let sizes = if repeat_link {
                Sizes::default()
            } else {
                Sizes {
                    apparent: entry.apparent,
                    on_disk: entry.on_disk,
                }
            };
            total.add(sizes);
            match entry.kind {
                EntryKind::File => self.files += 1,
                EntryKind::Dir => self.folders.push(Folder::new(id)),
                EntryKind::Link | EntryKind::Mount | EntryKind::Other => {}
            }
            if let Some(dir) = item.dir {
                self.remember(dir, id);
            }
            let name = entry.name.as_encoded_bytes();
            self.nodes.push(Node {
                sizes,
                parent: folder.0,
                name_start: index(self.names.len()),
                name_len: name.len().try_into().expect("file names are under 64 KiB"),
                kind: entry.kind,
                repeat_link,
                removed: false,
            });
            self.names.extend_from_slice(name);
        }
        if let Some(at) = self.folder(folder) {
            self.folders[at].first_child = first_child;
            self.folders[at].child_count = index(found.len());
        }

        let mut at = Some(folder);
        while let Some(id) = at {
            self.node_mut(id).sizes.add(total);
            at = self.parent(id);
        }
    }

    fn remember(&mut self, dir: DirId, node: NodeId) {
        let at = dir.0 as usize;
        if self.dirs.len() <= at {
            self.dirs.resize(at + 1, ROOT);
        }
        self.dirs[at] = node;
    }

    /// Where a folder is in `folders`. `None` for anything that is not a folder.
    fn folder(&self, id: NodeId) -> Option<usize> {
        self.folders.binary_search_by_key(&id, |f| f.node).ok()
    }

    fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.0 as usize]
    }

    pub fn root(&self) -> NodeId {
        ROOT
    }

    /// The items directly inside a folder, in no particular order. Empty until it has been listed.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + use<'_> {
        let items = self.folder(id).map_or(0..0, |at| {
            let folder = &self.folders[at];
            folder.first_child..folder.first_child + folder.child_count
        });
        items.map(NodeId).filter(|id| !self.node(*id).removed)
    }

    pub fn child_count(&self, id: NodeId) -> usize {
        self.children(id).count()
    }

    /// Takes an item out, with everything in it, as if the scan had never found it. Does nothing
    /// to the root or to an item that is gone already.
    pub fn remove(&mut self, id: NodeId) {
        let mut at = Some(id);
        while let Some(item) = at {
            if self.node(item).removed {
                return;
            }
            at = self.parent(item);
        }
        let Some(folder) = self.parent(id) else {
            return;
        };
        let mut unread = std::mem::take(&mut self.unread);
        unread.retain(|(unread, _)| !self.is_inside(*unread, id));
        self.unread = unread;

        self.node_mut(id).removed = true;
        let sizes = self.sizes(id);
        let mut at = Some(folder);
        while let Some(folder) = at {
            self.node_mut(folder).sizes.subtract(sizes);
            at = self.parent(folder);
        }
    }

    /// True for everything in `folder`, at any depth, and for the folder itself.
    pub fn is_inside(&self, id: NodeId, folder: NodeId) -> bool {
        let mut at = Some(id);
        while let Some(item) = at {
            if item == folder {
                return true;
            }
            at = self.parent(item);
        }
        false
    }

    /// True if another drive is mounted anywhere in `folder`.
    pub fn has_mount(&self, folder: NodeId) -> bool {
        let mut waiting = vec![folder];
        while let Some(id) = waiting.pop() {
            match self.kind(id) {
                EntryKind::Mount => return true,
                EntryKind::Dir => waiting.extend(self.children(id)),
                _ => {}
            }
        }
        false
    }

    /// True if `folder`, or anything in it, could not be read completely.
    pub fn has_unread(&self, folder: NodeId) -> bool {
        self.unread
            .iter()
            .any(|(id, _)| self.is_inside(*id, folder))
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        (id != ROOT).then(|| NodeId(self.node(id).parent))
    }

    /// The item's name. For the root, its full path.
    pub fn name(&self, id: NodeId) -> &OsStr {
        if id == ROOT {
            return self.root.as_os_str();
        }
        let node = self.node(id);
        let start = node.name_start as usize;
        let bytes = &self.names[start..start + node.name_len as usize];
        // SAFETY: `add` stored exactly these bytes from `as_encoded_bytes` of one whole name.
        unsafe { OsStr::from_encoded_bytes_unchecked(bytes) }
    }

    pub fn path(&self, id: NodeId) -> PathBuf {
        let mut names = Vec::new();
        let mut at = id;
        while let Some(parent) = self.parent(at) {
            names.push(self.name(at));
            at = parent;
        }
        names
            .iter()
            .rev()
            .fold(self.root.clone(), |path, name| item_path(&path, name))
    }

    pub fn kind(&self, id: NodeId) -> EntryKind {
        self.node(id).kind
    }

    /// The item's size. For a folder, everything found in it so far.
    pub fn sizes(&self, id: NodeId) -> Sizes {
        self.node(id).sizes
    }

    /// True for a hard link to a file that was already counted elsewhere. Its sizes are zero.
    pub fn is_repeat_link(&self, id: NodeId) -> bool {
        self.node(id).repeat_link
    }

    /// Folders that could not be read, or not completely, and why.
    pub fn unread(&self) -> &[(NodeId, String)] {
        &self.unread
    }

    /// How many files and folders have been found, without the root itself.
    pub fn counts(&self) -> (u64, u64) {
        (self.files, self.folders.len() as u64 - 1)
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }
}

fn index(value: usize) -> u32 {
    value
        .try_into()
        .expect("a scan holds under 4 billion items and 4 GiB of names")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_stay_small() {
        assert_eq!(size_of::<Node>(), 32);
    }
}
