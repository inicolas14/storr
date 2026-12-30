use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use storr::entry::{Entry, EntryKind, FileId};
use storr::scanner::{DirId, Found, Message};
use storr::tree::{NodeId, Sizes, Tree};

fn file(name: impl Into<OsString>, size: u64, key: Option<u64>) -> Found {
    let key = key.map(FileId);
    let entry = Entry {
        name: name.into(),
        kind: EntryKind::File,
        apparent: size * 2,
        on_disk: size,
        key,
    };
    Found { entry, dir: None }
}

fn folder(name: impl Into<OsString>, id: u32) -> Found {
    let entry = Entry {
        name: name.into(),
        kind: EntryKind::Dir,
        apparent: 0,
        on_disk: 0,
        key: None,
    };
    Found {
        entry,
        dir: Some(DirId(id)),
    }
}

fn listed(dir: u32, found: Vec<Found>) -> Message {
    Message::Listed {
        dir: DirId(dir),
        found,
        problem: None,
    }
}

fn tree(messages: impl IntoIterator<Item = Message>) -> Tree {
    let mut tree = Tree::new(PathBuf::from("root"));
    messages.into_iter().for_each(|message| tree.apply(message));
    tree
}

fn child(tree: &Tree, parent: NodeId, name: impl AsRef<OsStr>) -> NodeId {
    tree.children(parent)
        .find(|id| tree.name(*id) == name.as_ref())
        .unwrap()
}

fn on_disk(tree: &Tree, id: NodeId) -> u64 {
    tree.sizes(id).on_disk
}

#[test]
fn totals_reach_the_root() {
    let mut tree = tree([listed(0, vec![folder("a", 1), file("big", 100, None)])]);
    let root = tree.root();
    let a = child(&tree, root, "a");
    assert_eq!((on_disk(&tree, root), on_disk(&tree, a)), (100, 0));

    tree.apply(listed(1, vec![folder("b", 2)]));
    assert_eq!((on_disk(&tree, root), on_disk(&tree, a)), (100, 0));

    tree.apply(listed(2, vec![file("small", 50, None)]));
    let b = child(&tree, a, "b");
    assert_eq!(
        (on_disk(&tree, root), on_disk(&tree, a), on_disk(&tree, b)),
        (150, 50, 50)
    );
    assert_eq!(
        tree.sizes(root),
        Sizes {
            apparent: 300,
            on_disk: 150
        }
    );
}

#[test]
fn totals_do_not_overflow() {
    let mut huge = [file("a", 0, None), file("b", 0, None)];
    for file in &mut huge {
        (file.entry.apparent, file.entry.on_disk) = (u64::MAX, u64::MAX);
    }

    let tree = tree([listed(0, vec![folder("d", 1)]), listed(1, huge.into())]);

    let most = Sizes {
        apparent: u64::MAX,
        on_disk: u64::MAX,
    };
    assert_eq!(tree.sizes(tree.root()), most);
}

#[test]
fn folders_may_be_reported_out_of_order() {
    let tree = tree([
        listed(0, vec![folder("a", 1), folder("b", 2)]),
        listed(2, vec![file("in-b", 7, None)]),
        listed(1, vec![file("in-a", 5, None)]),
    ]);

    assert_eq!(on_disk(&tree, child(&tree, tree.root(), "a")), 5);
    assert_eq!(on_disk(&tree, child(&tree, tree.root(), "b")), 7);
}

#[test]
fn a_folders_own_size_counts() {
    let mut a = folder("a", 1);
    a.entry.on_disk = 4096;

    let tree = tree([listed(0, vec![a]), listed(1, vec![file("f", 10, None)])]);

    assert_eq!(on_disk(&tree, tree.root()), 4106);
    assert_eq!(on_disk(&tree, child(&tree, tree.root(), "a")), 4106);
}

#[test]
fn hard_link_counts_once() {
    let tree = tree([
        listed(0, vec![folder("a", 1), folder("b", 2)]),
        listed(1, vec![file("one", 10, Some(9))]),
        listed(2, vec![file("two", 10, Some(9)), file("other", 3, Some(8))]),
    ]);
    let one = child(&tree, child(&tree, tree.root(), "a"), "one");
    let two = child(&tree, child(&tree, tree.root(), "b"), "two");

    assert_eq!(on_disk(&tree, tree.root()), 13);
    assert!(!tree.is_repeat_link(one));
    assert!(tree.is_repeat_link(two));
    assert_eq!(
        tree.sizes(two),
        Sizes {
            apparent: 0,
            on_disk: 0
        }
    );
}

#[test]
fn files_without_keys_are_never_merged() {
    let tree = tree([listed(0, vec![file("a", 10, None), file("b", 10, None)])]);

    assert_eq!(on_disk(&tree, tree.root()), 20);
}

fn odd_name() -> OsString {
    #[cfg(windows)]
    return std::os::windows::ffi::OsStringExt::from_wide(&[0x61, 0xD800, 0x62]);
    #[cfg(unix)]
    return std::os::unix::ffi::OsStringExt::from_vec(b"a\xFFb".to_vec());
}

#[test]
fn path_joins_names() {
    let tree = tree([
        listed(0, vec![folder("a", 1)]),
        listed(1, vec![file(odd_name(), 1, None)]),
    ]);
    let a = child(&tree, tree.root(), "a");
    let odd = child(&tree, a, odd_name());

    assert_eq!(tree.path(odd), Path::new("root").join("a").join(odd_name()));
    assert_eq!(tree.path(tree.root()), Path::new("root"));
    assert_eq!(tree.parent(odd), Some(a));
    assert_eq!(tree.parent(tree.root()), None);
}

#[test]
fn unread_folders_are_recorded() {
    let tree = tree([
        listed(0, vec![folder("locked", 1), file("f", 10, None)]),
        Message::Listed {
            dir: DirId(1),
            found: vec![],
            problem: Some("denied".into()),
        },
    ]);

    let locked = child(&tree, tree.root(), "locked");
    assert_eq!(tree.unread(), [(locked, "denied".to_string())]);
    assert_eq!(on_disk(&tree, tree.root()), 10);
}

#[test]
fn counts_files_and_folders() {
    let tree = tree([
        listed(0, vec![folder("a", 1), file("f", 1, None)]),
        listed(1, vec![file("g", 1, None)]),
    ]);

    assert_eq!(tree.counts(), (2, 1));
    assert_eq!(tree.kind(tree.root()), EntryKind::Dir);
    assert_eq!(tree.kind(child(&tree, tree.root(), "f")), EntryKind::File);
}

#[test]
fn finished_only_after_done() {
    let mut tree = tree([listed(0, vec![])]);
    assert!(!tree.is_finished());

    tree.apply(Message::Done);

    assert!(tree.is_finished());
}
