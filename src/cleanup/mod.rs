//! Moves items to the Recycle Bin, or the Trash on Linux. Never deletes anything.

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};

use crate::entry::EntryKind;
use identity::{ItemId, Seen, has_mount, is_synced, look};
use protected::Protected;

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
}

/// Where items go.
pub trait Bin {
    /// Moves one item, or leaves it as it is and says why.
    fn put(&mut self, target: &Target) -> Result<(), String>;
}

/// Progress of a clean-up. Items are named by their place in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Moving(usize),
    Moved(usize),
    /// Still where it was, for this reason.
    Kept(usize, String),
    /// Always the last one.
    Done,
}

/// Items on their way to the bin. Dropping it waits for the current one, and leaves the rest.
pub struct Cleanup {
    pub steps: Receiver<Step>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Cleanup {
    /// A clean-up whose steps are produced elsewhere. `stop` is set when it should end.
    pub fn from_steps(steps: Receiver<Step>, stop: Arc<AtomicBool>) -> Self {
        Self {
            steps,
            stop,
            worker: None,
        }
    }

    /// Leaves everything after the current item.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Starts moving items to the bin of this PC, in order.
pub fn start(targets: Vec<Target>) -> io::Result<Cleanup> {
    let bin = || Ok(Box::new(OsBin::open()?) as Box<dyn Bin>);
    start_with(targets, Protected::here(), bin)
}

/// Starts moving items to a bin, which is opened on the thread that uses it.
pub fn start_with(
    mut targets: Vec<Target>,
    protected: Protected,
    bin: impl FnOnce() -> io::Result<Box<dyn Bin>> + Send + 'static,
) -> io::Result<Cleanup> {
    for target in &mut targets {
        target.path = full_form(&target.path);
    }
    let (sender, steps) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let should_stop = stop.clone();
    let worker = thread::Builder::new().spawn(move || {
        work(&targets, &protected, bin, &should_stop, &sender);
        let _ = sender.send(Step::Done);
    })?;
    Ok(Cleanup {
        steps,
        stop,
        worker: Some(worker),
    })
}

/// Nobody may be listening any more. That is no reason to stop halfway, `stop` is.
fn work(
    targets: &[Target],
    protected: &Protected,
    bin: impl FnOnce() -> io::Result<Box<dyn Bin>>,
    stop: &AtomicBool,
    steps: &Sender<Step>,
) {
    let mut bin = match bin() {
        Ok(bin) => bin,
        Err(error) => {
            for i in 0..targets.len() {
                let _ = steps.send(Step::Kept(i, error.to_string()));
            }
            return;
        }
    };
    for (i, target) in targets.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            let _ = steps.send(Step::Kept(i, "Not moved, because you stopped".into()));
            continue;
        }
        let _ = steps.send(Step::Moving(i));
        let result = catch_unwind(AssertUnwindSafe(|| {
            check_again(target, protected)?;
            bin.put(target)
        }));
        let result = result.unwrap_or_else(|_| {
            Err("Something went wrong here. Rescan to see if it's still there".into())
        });
        let _ = steps.send(match result {
            Ok(()) => Step::Moved(i),
            Err(reason) => Step::Kept(i, reason),
        });
    }
}

/// Any amount of time can pass between marking and moving.
fn check_again(target: &Target, protected: &Protected) -> Result<(), String> {
    let seen = look_if_allowed(&target.path, protected)?;
    if seen.kind == EntryKind::Link {
        Err("This is a link now".into())
    } else if (seen.kind, seen.id) != (target.kind, target.id) {
        Err("Changed since you marked it".into())
    } else {
        Ok(())
    }
}

/// Finds out whether an item may be marked. `kind` is what the scan found.
pub fn check(path: &Path, kind: EntryKind, protected: &Protected) -> Result<ItemId, String> {
    match kind {
        EntryKind::File | EntryKind::Dir => {}
        EntryKind::Link => return Err("Links stay. They take up no space".into()),
        EntryKind::Mount => return Err("Another drive is mounted here".into()),
        EntryKind::Other => return Err("This is not a normal file".into()),
    }
    let seen = look_if_allowed(&full_form(path), protected)?;
    if seen.kind != kind {
        return Err("Changed since the scan. Press R to rescan".into());
    }
    Ok(seen.id)
}

/// `\\?\C:\a.` for `C:\a.`, which Windows would read as `C:\a`.
#[cfg(windows)]
fn full_form(path: &Path) -> PathBuf {
    let text = path.as_os_str();
    match text.as_encoded_bytes() {
        [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic() => {
            let mut full = std::ffi::OsString::from(r"\\?\");
            full.push(text);
            full.into()
        }
        _ => path.into(),
    }
}

/// Paths have only one form here.
#[cfg(not(windows))]
fn full_form(path: &Path) -> PathBuf {
    path.into()
}

fn look_if_allowed(path: &Path, protected: &Protected) -> Result<Seen, String> {
    if let Some(reason) = protected.why_not(path) {
        return Err(reason);
    }
    if is_synced(path) {
        return Err(protected::SYNCED.into());
    }
    let seen = look(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => "It's not there any more".into(),
        _ => error.to_string(),
    })?;
    match has_mount(path) {
        Ok(false) => Ok(seen),
        Ok(true) => Err("Something is mounted in it".into()),
        Err(error) => Err(format!("storr can't tell what is mounted: {error}")),
    }
}
