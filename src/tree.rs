//! Everything a scan has found so far, with running totals for each folder.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::PathBuf;

use crate::entry::{EntryKind, FileKey};
use crate::listing::item_path;
use crate::scanner::{DirId, Found, Message};

/// Identifies an item in a [`Tree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sizes {
    /// Length of the contents.
    pub apparent: u64,
    /// Space used on this disk.
    pub on_disk: u64,
}

/// Kept small, because a drive can hold millions of these. The items in a folder sit side by side,
/// so a folder only needs to know where its own begin.
struct Node {
    sizes: Sizes,
    parent: u32,
    first_child: u32,
    child_count: u32,
    name_start: u32,
    name_len: u16,
    kind: EntryKind,
    repeat_link: bool,
}

const ROOT: NodeId = NodeId(0);

pub struct Tree {
    root: PathBuf,
    nodes: Vec<Node>,
    /// All names, one after another.
    names: Vec<u8>,
    /// The node for each `DirId`.
    dirs: Vec<NodeId>,
    seen: HashSet<FileKey>,
    unread: Vec<(NodeId, String)>,
    files: u64,
    folders: u64,
    finished: bool,
}

impl Tree {
    pub fn new(root: PathBuf) -> Self {
        let node = Node {
            sizes: Sizes::default(),
            parent: ROOT.0,
            first_child: 0,
            child_count: 0,
            name_start: 0,
            name_len: 0,
            kind: EntryKind::Dir,
            repeat_link: false,
        };
        Self {
            root,
            nodes: vec![node],
            names: Vec::new(),
            dirs: vec![ROOT],
            seen: HashSet::new(),
            unread: Vec::new(),
            files: 0,
            folders: 0,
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
            total.apparent += sizes.apparent;
            total.on_disk += sizes.on_disk;
            match entry.kind {
                EntryKind::File => self.files += 1,
                EntryKind::Dir => self.folders += 1,
                EntryKind::Link | EntryKind::Mount | EntryKind::Other => {}
            }
            if let Some(dir) = item.dir {
                self.remember(dir, id);
            }
            let name = entry.name.as_encoded_bytes();
            self.nodes.push(Node {
                sizes,
                parent: folder.0,
                first_child: 0,
                child_count: 0,
                name_start: index(self.names.len()),
                name_len: name.len().try_into().expect("file names are under 64 KiB"),
                kind: entry.kind,
                repeat_link,
            });
            self.names.extend_from_slice(name);
        }
        let node = self.node_mut(folder);
        node.first_child = first_child;
        node.child_count = index(found.len());

        let mut at = Some(folder);
        while let Some(id) = at {
            let sizes = &mut self.node_mut(id).sizes;
            sizes.apparent += total.apparent;
            sizes.on_disk += total.on_disk;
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
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + use<> {
        let node = self.node(id);
        (node.first_child..node.first_child + node.child_count).map(NodeId)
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
        (self.files, self.folders)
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
