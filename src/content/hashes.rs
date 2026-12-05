//! SHA-256 of content files, worked out on a thread of its own and kept while a file is
//! unchanged.

use crate::cdn;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::SystemTime;

/// A file's size and modification time: a changed one is hashed again.
pub type Stamp = (u64, Option<SystemTime>);

/// The stamp of the file at `path`; none for a folder.
pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    meta.is_file().then(|| (meta.len(), meta.modified().ok()))
}

/// What is known of a file's hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hash<'a> {
    Pending,
    Done(&'a str),
    /// It could not be read.
    Failed,
}

/// A file to hash.
type Ask = (PathBuf, Stamp);
/// A hashed file.
type Done = (PathBuf, Stamp, Option<String>);

#[derive(Default)]
pub struct Hashes {
    known: HashMap<PathBuf, (Stamp, Option<String>)>,
    asked: HashSet<PathBuf>,
    worker: Option<(Sender<Ask>, Receiver<Done>)>,
}

impl Hashes {
    /// The hash of `path` as of `stamp`, asking the worker for it the first time.
    pub fn get(&mut self, path: &Path, stamp: Stamp) -> Hash<'_> {
        if self.known.get(path).is_some_and(|(s, _)| *s == stamp) {
            return match &self.known[path].1 {
                Some(hash) => Hash::Done(hash),
                None => Hash::Failed,
            };
        }
        if self.asked.insert(path.to_path_buf()) {
            let (jobs, _) = self.worker.get_or_insert_with(spawn);
            let _ = jobs.send((path.to_path_buf(), stamp));
        }
        Hash::Pending
    }

    /// Takes in what the worker finished.
    pub fn poll(&mut self) {
        let Some((_, done)) = &self.worker else {
            return;
        };
        while let Ok((path, stamp, hash)) = done.try_recv() {
            self.asked.remove(&path);
            self.known.insert(path, (stamp, hash));
        }
    }
}

fn spawn() -> (Sender<Ask>, Receiver<Done>) {
    let (jobs, inbox) = mpsc::channel::<Ask>();
    let (outbox, done) = mpsc::channel();
    std::thread::spawn(move || {
        for (path, stamp) in inbox {
            let hash = cdn::sha256_file(&path);
            if outbox.send((path, stamp, hash)).is_err() {
                break;
            }
        }
    });
    (jobs, done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_hashed_once_and_again_when_it_changes() {
        let dir = crate::store::scratch("hashes");
        let path = dir.join("a.zip");
        std::fs::write(&path, b"abc").unwrap();
        let mut hashes = Hashes::default();
        let first = stamp(&path).unwrap();
        assert_eq!(hashes.get(&path, first), Hash::Pending);
        let mut tries = 0;
        while hashes.get(&path, first) == Hash::Pending && tries < 500 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            hashes.poll();
            tries += 1;
        }
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(hashes.get(&path, first), Hash::Done(abc));
        assert_eq!(hashes.get(&path, (4, None)), Hash::Pending);
        assert!(stamp(&dir).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
