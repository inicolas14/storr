//! The order of checks before an item reaches the bin, with a stand-in for the bin.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use storr::cleanup::identity::{ItemId, look};
use storr::cleanup::protected::Protected;
use storr::cleanup::{Bin, Cleanup, Step, Target, check, start_with};
use storr::entry::EntryKind;
use storr::listing::normalize_root;
use tempfile::{TempDir, tempdir};

fn folder(names: &[&str]) -> (TempDir, PathBuf) {
    let dir = tempdir().unwrap();
    let top = normalize_root(dir.path()).unwrap();
    for name in names {
        fs::write(top.join(name), "x").unwrap();
    }
    (dir, top)
}

fn target(path: PathBuf) -> Target {
    let seen = look(&path).unwrap();
    Target {
        path,
        kind: seen.kind,
        id: seen.id,
    }
}

type Received = Arc<Mutex<Vec<String>>>;

/// Remembers what it gets. Refuses `bad`, and crashes on `crash`.
struct TestBin(Received);

impl Bin for TestBin {
    fn put(&mut self, target: &Target) -> Result<(), String> {
        let name = target.path.file_name().unwrap().to_string_lossy();
        self.0.lock().unwrap().push(name.to_string());
        match &*name {
            "bad" => Err("no room".into()),
            "crash" => panic!("on purpose"),
            _ => Ok(()),
        }
    }
}

fn start(targets: Vec<Target>, protected: Protected) -> (Cleanup, Received) {
    let received = Received::default();
    let bin = TestBin(received.clone());
    let cleanup = start_with(targets, protected, || Ok(Box::new(bin))).unwrap();
    (cleanup, received)
}

fn steps(cleanup: &Cleanup) -> Vec<Step> {
    let mut steps = Vec::new();
    while steps.last() != Some(&Step::Done) {
        let step = cleanup.steps.recv_timeout(Duration::from_secs(10));
        steps.push(step.unwrap());
    }
    steps
}

fn kept(step: &Step) -> &str {
    match step {
        Step::Kept(_, reason) => reason,
        step => panic!("{step:?}"),
    }
}

#[test]
fn moves_each_and_reports() {
    let (_dir, top) = folder(&["a", "b"]);
    let targets = ["a", "b"].map(|name| target(top.join(name)));
    let (cleanup, received) = start(targets.into(), Protected::default());
    let expected = [
        Step::Moving(0),
        Step::Moved(0),
        Step::Moving(1),
        Step::Moved(1),
        Step::Done,
    ];
    assert_eq!(steps(&cleanup), expected);
    assert_eq!(*received.lock().unwrap(), ["a", "b"]);
}

#[test]
fn one_problem_does_not_stop_the_rest() {
    let (_dir, top) = folder(&["a", "bad", "c"]);
    let targets = ["a", "bad", "c"].map(|name| target(top.join(name)));
    let (cleanup, _) = start(targets.into(), Protected::default());
    let steps = steps(&cleanup);
    assert_eq!(steps[3], Step::Kept(1, "no room".into()));
    assert_eq!(steps[5], Step::Moved(2));
}

#[test]
fn a_crash_in_the_bin_is_reported() {
    let (_dir, top) = folder(&["crash", "b"]);
    let targets = ["crash", "b"].map(|name| target(top.join(name)));
    let (cleanup, _) = start(targets.into(), Protected::default());
    let steps = steps(&cleanup);
    assert_eq!(
        kept(&steps[1]),
        "Something went wrong here. Rescan to see if it's still there"
    );
    assert_eq!(steps[3], Step::Moved(1));
}

#[test]
fn a_bin_that_cannot_be_opened_keeps_everything() {
    let (_dir, top) = folder(&["a", "b"]);
    let targets = ["a", "b"].map(|name| target(top.join(name)));
    let bin = || Err(std::io::Error::other("no bin"));
    let cleanup = start_with(targets.into(), Protected::default(), bin).unwrap();
    let expected = [
        Step::Kept(0, "no bin".into()),
        Step::Kept(1, "no bin".into()),
        Step::Done,
    ];
    assert_eq!(steps(&cleanup), expected);
}

#[test]
fn checks_again_before_acting() {
    let (_dir, top) = folder(&["replaced", "gone", "kind", "linked"]);
    let (_other, elsewhere) = folder(&["keep"]);
    let targets = ["replaced", "gone", "kind", "linked"].map(|name| target(top.join(name)));
    for name in ["replaced", "kind", "linked"] {
        // Kept, so that their numbers cannot be used again.
        fs::rename(top.join(name), top.join(format!("old {name}"))).unwrap();
    }
    fs::write(top.join("replaced"), "new").unwrap();
    fs::remove_file(top.join("gone")).unwrap();
    fs::create_dir(top.join("kind")).unwrap();
    link(&top.join("linked"), &elsewhere);

    let (cleanup, received) = start(targets.into(), Protected::default());
    let steps = steps(&cleanup);
    let reasons: Vec<_> = (0..4).map(|i| kept(&steps[i * 2 + 1])).collect();
    let expected = [
        "Changed since you marked it",
        "It's not there any more",
        "Changed since you marked it",
        "This is a link now",
    ];
    assert_eq!(reasons, expected);
    assert!(received.lock().unwrap().is_empty());
}

#[test]
fn a_parent_that_became_a_link_is_refused() {
    let (_dir, top) = folder(&[]);
    let (_other, elsewhere) = folder(&["file"]);
    fs::create_dir(top.join("parent")).unwrap();
    fs::write(top.join("parent/file"), "x").unwrap();
    let item = target(top.join("parent").join("file"));
    fs::rename(top.join("parent"), top.join("old")).unwrap();
    link(&top.join("parent"), &elsewhere);

    let (cleanup, received) = start(vec![item], Protected::default());
    assert!(kept(&steps(&cleanup)[1]).contains("link"));
    assert!(received.lock().unwrap().is_empty());
    assert!(elsewhere.join("file").exists());
}

#[test]
fn protected_items_never_reach_the_bin() {
    let (_dir, top) = folder(&["a", "b"]);
    let protected = Protected {
        whole: vec![top.join("a")],
        ..Protected::default()
    };
    let targets = ["a", "b"].map(|name| target(top.join(name)));
    let (cleanup, received) = start(targets.into(), protected);
    assert_eq!(kept(&steps(&cleanup)[1]), "The system needs this");
    assert_eq!(*received.lock().unwrap(), ["b"]);
}

/// Says when it gets an item, and waits for permission to go on.
struct SlowBin(Sender<()>, Receiver<()>);

impl Bin for SlowBin {
    fn put(&mut self, _: &Target) -> Result<(), String> {
        self.0.send(()).unwrap();
        let wait = self.1.recv_timeout(Duration::from_secs(5));
        wait.map_err(|error| error.to_string())
    }
}

#[test]
fn stopping_leaves_the_rest() {
    let (_dir, top) = folder(&["a", "b", "c"]);
    let targets = ["a", "b", "c"].map(|name| target(top.join(name)));
    let (started, has_started) = channel();
    let (go_on, may_go_on) = channel();
    let bin = move || Ok(Box::new(SlowBin(started, may_go_on)) as Box<dyn Bin>);
    let cleanup = start_with(targets.into(), Protected::default(), bin).unwrap();
    has_started.recv().unwrap();
    cleanup.stop();
    go_on.send(()).unwrap();
    let stopped = "Not moved, because you stopped";
    let expected = [
        Step::Moving(0),
        Step::Moved(0),
        Step::Kept(1, stopped.into()),
        Step::Kept(2, stopped.into()),
        Step::Done,
    ];
    assert_eq!(steps(&cleanup), expected);
}

#[test]
fn dropping_waits_for_the_current_item() {
    let (_dir, top) = folder(&["a", "b"]);
    let targets = ["a", "b"].map(|name| target(top.join(name)));
    let finished = Arc::new(Mutex::new(0));
    struct Counting(Arc<Mutex<u32>>, Sender<()>);
    impl Bin for Counting {
        fn put(&mut self, _: &Target) -> Result<(), String> {
            self.1.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            *self.0.lock().unwrap() += 1;
            Ok(())
        }
    }
    let (started, has_started) = channel();
    let bin = Counting(finished.clone(), started);
    let cleanup = start_with(targets.into(), Protected::default(), || Ok(Box::new(bin))).unwrap();
    has_started.recv().unwrap();
    drop(cleanup);
    assert_eq!(*finished.lock().unwrap(), 1);
}

#[test]
fn only_plain_files_and_folders_can_be_marked() {
    let (_dir, top) = folder(&["file"]);
    fs::create_dir(top.join("sub")).unwrap();
    let nothing = Protected::default();
    let check =
        |name: &str, kind| -> Result<ItemId, String> { check(&top.join(name), kind, &nothing) };
    assert_eq!(
        check("file", EntryKind::File),
        Ok(look(&top.join("file")).unwrap().id)
    );
    assert!(check("sub", EntryKind::Dir).is_ok());
    let why = |name, kind| check(name, kind).unwrap_err();
    assert_eq!(
        why("file", EntryKind::Link),
        "Links stay. They take up no space"
    );
    assert_eq!(
        why("sub", EntryKind::Mount),
        "Another drive is mounted here"
    );
    assert_eq!(why("file", EntryKind::Other), "This is not a normal file");
    assert_eq!(why("gone", EntryKind::File), "It's not there any more");
    assert_eq!(
        why("sub", EntryKind::File),
        "Changed since the scan. Press R to rescan"
    );
}

#[test]
fn protected_places_cannot_be_marked() {
    let (_dir, top) = folder(&["file"]);
    let places = Protected {
        synced: vec![top.clone()],
        ..Protected::default()
    };
    let reason = check(&top.join("file"), EntryKind::File, &places).unwrap_err();
    assert!(reason.starts_with("This syncs with the cloud"));
}

#[cfg(windows)]
fn link(from: &Path, to: &Path) {
    let plain = |path: &Path| path.to_string_lossy().replacen(r"\\?\", "", 1);
    let output = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J", &plain(from), &plain(to)])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[cfg(not(windows))]
fn link(from: &Path, to: &Path) {
    std::os::unix::fs::symlink(to, from).unwrap();
}

/// Drives are listed as `C:\`. In paths that begin like that, Windows changes some names.
#[cfg(windows)]
#[test]
fn short_roots_lead_to_the_right_file() {
    let (_dir, top) = folder(&["dot", "dot."]);
    let short = PathBuf::from(top.to_string_lossy().replacen(r"\\?\", "", 1));
    let real = look(&top.join("dot.")).unwrap();
    let id = check(&short.join("dot."), EntryKind::File, &Protected::default());
    assert_eq!(id, Ok(real.id));

    struct Paths(Sender<PathBuf>);
    impl Bin for Paths {
        fn put(&mut self, target: &Target) -> Result<(), String> {
            self.0.send(target.path.clone()).unwrap();
            Ok(())
        }
    }
    let item = Target {
        path: short.join("dot."),
        ..target(top.join("dot."))
    };
    let (sender, paths) = channel();
    let bin = || Ok(Box::new(Paths(sender)) as Box<dyn Bin>);
    let cleanup = start_with(vec![item], Protected::default(), bin).unwrap();
    assert_eq!(steps(&cleanup)[1], Step::Moved(0));
    assert_eq!(paths.recv().unwrap(), top.join("dot."));
}

/// The Trash would hold a way to the original files, and emptying it would delete them. A folder
/// mounted from the same drive has the same device number, so the scan does not notice it.
#[cfg(target_os = "linux")]
#[test]
fn folders_with_a_mount_stay() {
    use std::process::Command;
    const TOP: &str = "STORR_TEST_MOUNTS";
    const MOUNTED: &str = "Something is mounted in it";

    if let Some(top) = std::env::var_os(TOP).map(PathBuf::from) {
        // The second run, in which only this process sees the mount.
        let nobody = Protected::default();
        let check = |path: &str| check(&top.join(path), EntryKind::Dir, &nobody);
        assert_eq!(check("folder").unwrap_err(), MOUNTED);
        assert_eq!(check("folder/a mount").unwrap_err(), MOUNTED);
        assert!(check("folder/a").is_ok());
        assert!(check("other").is_ok());
        // Mounted after it was marked.
        let (cleanup, received) = start(vec![target(top.join("folder"))], nobody);
        assert_eq!(kept(&steps(&cleanup)[1]), MOUNTED);
        assert!(received.lock().unwrap().is_empty());
        return;
    }

    let (_dir, top) = folder(&[]);
    for name in ["other", "folder/a", "folder/a mount"] {
        fs::create_dir_all(top.join(name)).unwrap();
    }
    let unshare = |command: &str| {
        let mut unshare = Command::new("unshare");
        unshare.args(["-rm", "sh", "-c", command]);
        unshare.arg(std::env::current_exe().unwrap()).arg(&top);
        unshare.env(TOP, &top).output()
    };
    const MOUNT: &str = r#"mount --bind "$1/other" "$1/folder/a mount""#;
    if !unshare(MOUNT).is_ok_and(|output| output.status.success()) {
        println!("skipped: this system doesn't let users mount anything");
        return;
    }
    let test = r#""$0" --exact folders_with_a_mount_stay"#;
    let output = unshare(&format!("{MOUNT} && {test}")).unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("1 passed"), "{output:?}");
}
