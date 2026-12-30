use std::fs;

use storr::scanner::scan;
use storr::tree::Tree;
use tempfile::tempdir;

#[test]
fn real_folder_adds_up() {
    let dir = tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    fs::create_dir(path("a")).unwrap();
    fs::create_dir(path("b")).unwrap();
    fs::write(path("one"), vec![1; 1_000]).unwrap();
    fs::write(path("two"), vec![1; 2_000]).unwrap();
    fs::write(path("a/three"), vec![1; 3_000]).unwrap();
    fs::hard_link(path("a/three"), path("b/again")).unwrap();

    let scan = scan(dir.path(), 4).unwrap();
    let mut tree = Tree::new(dir.path().to_owned());
    scan.messages.iter().for_each(|message| tree.apply(message));

    assert!(tree.is_finished());
    assert_eq!(tree.sizes(tree.root()).apparent, 6_000);
    assert_eq!(tree.counts(), (4, 2));
    assert!(tree.unread().is_empty());
}
