//! Walks folders on several threads and reports each one as soon as it has been listed.

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use crate::entry::{Entry, EntryKind};
use crate::listing::{Lister, OsLister, item_path, normalize_root};

/// How many messages may wait to be read before scanning pauses. Limits memory use when the
/// reader is slower than the disk.
const WAITING_MESSAGES: usize = 1024;

/// Identifies a folder within one scan. The root is `DirId(0)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DirId(pub u32);

/// An item in a listed folder.
#[derive(Debug)]
pub struct Found {
    pub entry: Entry,
    /// Set for folders that will be reported on in a later message.
    pub dir: Option<DirId>,
}

/// Scan progress. A folder always appears in a `Found` before it is `Listed`.
#[derive(Debug)]
pub enum Message {
    Listed {
        dir: DirId,
        found: Vec<Found>,
        /// Why the folder could not be read, or not completely. `found` holds what could be.
        problem: Option<String>,
    },
    /// Every folder has been reported on. Always the last message.
    Done,
}

/// A running scan. Dropping it stops the scan.
pub struct Scan {
    pub messages: Receiver<Message>,
    queue: Arc<Queue>,
}

impl Scan {
    /// A scan whose messages are produced elsewhere. Dropping it closes the channel.
    pub fn from_messages(messages: Receiver<Message>) -> Self {
        let queue = Arc::new(Queue::new(PathBuf::new()));
        Self { messages, queue }
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.queue.cancel();
    }
}

/// Starts scanning everything under `root`.
pub fn scan(root: &Path, threads: usize) -> io::Result<Scan> {
    let root = normalize_root(root)?;
    let lister = OsLister::for_root(&root)?;
    scan_with(root, Arc::new(lister), threads)
}

/// Starts a scan that reads folders through `lister`.
pub fn scan_with(root: PathBuf, lister: Arc<dyn Lister>, threads: usize) -> io::Result<Scan> {
    start(root, lister, threads, spawn)
}

type Work = Box<dyn FnOnce() + Send>;

fn spawn(work: Work) -> io::Result<()> {
    thread::Builder::new().spawn(work).map(drop)
}

/// A busy system may refuse to start more threads. Any number of them can do the work.
fn start(
    root: PathBuf,
    lister: Arc<dyn Lister>,
    threads: usize,
    mut spawn: impl FnMut(Work) -> io::Result<()>,
) -> io::Result<Scan> {
    let (sender, messages) = sync_channel(WAITING_MESSAGES);
    let queue = Arc::new(Queue::new(root));
    for started in 0..threads.max(1) {
        let (queue, lister, sender) = (queue.clone(), lister.clone(), sender.clone());
        match spawn(Box::new(move || work(&queue, &*lister, &sender))) {
            Err(error) if started == 0 => return Err(error),
            Err(_) => break,
            Ok(()) => {}
        }
    }
    Ok(Scan { messages, queue })
}

pub fn default_threads() -> usize {
    thread::available_parallelism()
        .map_or(2, |n| n.get())
        .clamp(2, 16)
}

fn work(queue: &Queue, lister: &dyn Lister, sender: &SyncSender<Message>) {
    while let Some((dir, path)) = queue.next() {
        let mut entries = Vec::new();
        // A crash must not leave the folder unfinished, or the scan would never end.
        let result = catch_unwind(AssertUnwindSafe(|| lister.list(&path, &mut entries)));
        let problem = match result {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error.to_string()),
            Err(_) => Some("storr ran into a bug while reading this folder".into()),
        };
        let mut ids = queue.new_ids(&entries);
        let mut subfolders = Vec::new();
        let found = entries
            .into_iter()
            .map(|entry| {
                let dir = (entry.kind == EntryKind::Dir).then(|| {
                    let id = DirId(ids.next().expect("one was reserved per folder"));
                    subfolders.push((id, item_path(&path, &entry.name)));
                    id
                });
                Found { entry, dir }
            })
            .collect();
        let message = Message::Listed {
            dir,
            found,
            problem,
        };
        // Sent before the subfolders are queued, so nobody can report on one of them first.
        if sender.send(message).is_err() {
            return queue.cancel();
        }
        if queue.finish(subfolders) {
            // If the reader has gone, there is nobody left to tell.
            let _ = sender.send(Message::Done);
        }
    }
}

/// Folders still to be listed, shared by all workers.
struct Queue {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    /// Last in, first out: finishing one branch before starting the next keeps this short.
    waiting: Vec<(DirId, PathBuf)>,
    /// Folders waiting or being listed right now.
    unfinished: usize,
    next_id: u32,
    cancelled: bool,
}

impl Queue {
    fn new(root: PathBuf) -> Self {
        let state = State {
            waiting: vec![(DirId(0), root)],
            unfinished: 1,
            next_id: 1,
            cancelled: false,
        };
        Self {
            state: Mutex::new(state),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for a folder to list. `None` once the scan is over.
    fn next(&self) -> Option<(DirId, PathBuf)> {
        let mut state = self.lock();
        loop {
            if state.cancelled || state.unfinished == 0 {
                return None;
            }
            if let Some(folder) = state.waiting.pop() {
                return Some(folder);
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Reserves an ID for each folder in `entries`.
    fn new_ids(&self, entries: &[Entry]) -> std::ops::Range<u32> {
        let folders = entries.iter().filter(|e| e.kind == EntryKind::Dir).count() as u32;
        let mut state = self.lock();
        let start = state.next_id;
        state.next_id += folders;
        start..state.next_id
    }

    /// Marks one folder as finished and queues what was found in it. True if it was the last one.
    fn finish(&self, subfolders: Vec<(DirId, PathBuf)>) -> bool {
        let mut state = self.lock();
        state.unfinished += subfolders.len();
        state.unfinished -= 1;
        let added = subfolders.len();
        state.waiting.extend(subfolders);
        let last = state.unfinished == 0;
        drop(state);
        if last || added > 1 {
            self.changed.notify_all();
        }
        last
    }

    fn cancel(&self) {
        self.lock().cancelled = true;
        self.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct OneFolder;
    impl Lister for OneFolder {
        fn list(&self, dir: &Path, out: &mut Vec<Entry>) -> io::Result<()> {
            if dir == Path::new("root") {
                out.push(Entry {
                    name: "sub".into(),
                    kind: EntryKind::Dir,
                    apparent: 0,
                    on_disk: 0,
                    key: None,
                });
            }
            Ok(())
        }
    }

    /// Starts real threads until `limit` is reached, then fails as a busy system would.
    fn limited(limit: usize) -> impl FnMut(Work) -> io::Result<()> {
        let mut started = 0;
        move |work| {
            if started == limit {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            started += 1;
            spawn(work)
        }
    }

    #[test]
    fn starts_with_fewer_threads() {
        let scan = start("root".into(), Arc::new(OneFolder), 8, limited(2)).unwrap();
        assert_eq!(scan.messages.iter().count(), 3); // two folders, then `Done`

        let none = start("root".into(), Arc::new(OneFolder), 8, limited(0));
        assert_eq!(none.err().unwrap().kind(), io::ErrorKind::WouldBlock);
    }
}
