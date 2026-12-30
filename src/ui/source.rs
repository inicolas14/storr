//! A drive or folder that can be explored, and the scan that fills it in.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

use super::text::root_name;
use crate::drives::Drive;
use crate::scanner::{Message, Scan};
use crate::tree::Tree;

/// Starts scanning a folder.
pub type StartScan = Box<dyn Fn(&Path) -> io::Result<Scan>>;

pub(super) struct Source {
    pub name: OsString,
    pub root: PathBuf,
    /// Used space, if this is a whole drive.
    pub used: Option<u64>,
    /// The same when the scan started. Only this can be compared with what the scan finds.
    pub used_at_start: Option<u64>,
    /// False for a drive that is gone.
    pub is_listed: bool,
    /// `None` until it is first opened.
    pub tree: Option<Tree>,
    /// Only while scanning.
    scan: Option<Scan>,
    /// Why the scan could not start.
    pub problem: Option<String>,
}

impl Source {
    pub fn drive(drive: Drive) -> Self {
        Self {
            name: drive.name.into(),
            root: drive.root,
            used: Some(drive.used),
            used_at_start: None,
            is_listed: true,
            tree: None,
            scan: None,
            problem: None,
        }
    }

    pub fn folder(root: PathBuf) -> Self {
        Self {
            name: root_name(&root),
            root,
            used: None,
            used_at_start: None,
            is_listed: true,
            tree: None,
            scan: None,
            problem: None,
        }
    }

    pub fn is_scanning(&self) -> bool {
        self.scan.is_some()
    }

    /// Forgets everything and scans again.
    pub fn start(&mut self, start_scan: &StartScan) -> io::Result<()> {
        self.forget();
        self.used_at_start = self.used;
        self.tree = Some(Tree::new(self.root.clone()));
        match start_scan(&self.root) {
            Ok(scan) => self.scan = Some(scan),
            Err(error) => {
                self.problem = Some(error.to_string());
                return Err(error);
            }
        }
        Ok(())
    }

    /// Stops an unfinished scan and drops what it found, because it would look complete.
    pub fn leave(&mut self) {
        if self.is_scanning() || self.problem.is_some() {
            self.forget();
        }
    }

    /// For a drive that is gone. Another one could take its place, so its scan goes too.
    pub fn unlist(&mut self) {
        self.is_listed = false;
        self.forget();
    }

    fn forget(&mut self) {
        self.scan = None;
        self.tree = None;
        self.problem = None;
    }

    /// Takes in what the scan has found, but not for longer than `limit`. True if there was
    /// anything new.
    pub fn receive(&mut self, limit: Duration) -> bool {
        let (Some(scan), Some(tree)) = (&self.scan, &mut self.tree) else {
            return false;
        };
        let start = Instant::now();
        let mut anything = false;
        while !tree.is_finished() {
            match scan.messages.try_recv() {
                Ok(message) => tree.apply(message),
                Err(TryRecvError::Empty) => break,
                // Nobody is left to finish it. Waiting forever would not help.
                Err(TryRecvError::Disconnected) => tree.apply(Message::Done),
            }
            anything = true;
            if start.elapsed() > limit {
                break;
            }
        }
        if tree.is_finished() {
            self.scan = None;
        }
        anything
    }
}
