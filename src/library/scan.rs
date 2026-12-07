//! The scan: each library folder on its own thread, so one share that hangs
//! does not hold up the others, and at most a few tag reads at a time, so
//! the share is not hammered.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

use super::{AudioFile, Folder, Kind, Library, cache, group, tags, walk};
use crate::config::LibraryConfig;

/// Tag reads in flight at once, over all library folders.
const READERS: usize = 4;

/// How far a scan is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub folders: usize,
    pub folders_done: usize,
    /// Audio files found so far.
    pub files_found: usize,
    /// Files whose tags were read; unchanged files reuse the last scan's.
    pub files_read: usize,
}

/// What a scan reports while it runs.
pub enum ScanEvent<'a> {
    Progress(Progress),
    /// A library folder is done. The library holds the folders done so far
    /// and, for the others, what `previous` had.
    FolderDone(&'a Library),
}

/// Scans the library folders. `previous` is the last scan, whose tags are
/// reused for files that have not changed. Never writes into the library.
pub fn scan(config: &LibraryConfig, previous: Option<&Library>) -> Library {
    scan_observed(config, previous, &|_| {})
}

/// [`scan`], telling `observer` how far it is.
pub fn scan_observed(
    config: &LibraryConfig,
    previous: Option<&Library>,
    observer: &(dyn Fn(ScanEvent<'_>) + Sync),
) -> Library {
    let folders = cache::folder_list(config);
    let all_paths: Vec<&Path> = folders.iter().map(|(_, p)| p.as_path()).collect();
    let known: HashMap<&Path, &AudioFile> = previous
        .map(|p| p.files().map(|f| (f.path.as_path(), f)).collect())
        .unwrap_or_default();
    let before = |kind: Kind, path: &Path| -> Folder {
        previous
            .and_then(|p| {
                p.folders()
                    .iter()
                    .find(|f| f.kind == kind && f.path == path)
            })
            .cloned()
            .unwrap_or_else(|| Folder {
                path: path.to_path_buf(),
                kind,
                reachable: None,
                units: Vec::new(),
            })
    };
    let shared = Shared {
        known,
        all_paths,
        readers: Limit::new(READERS),
        files_found: AtomicUsize::new(0),
        files_read: AtomicUsize::new(0),
        folders: folders.len(),
        folders_done: AtomicUsize::new(0),
        observer,
    };
    let done: Mutex<Vec<Option<Folder>>> = Mutex::new(vec![None; folders.len()]);
    std::thread::scope(|scope| {
        for (i, (kind, path)) in folders.iter().enumerate() {
            let shared = &shared;
            let done = &done;
            let before = &before;
            let folders = &folders;
            scope.spawn(move || {
                let folder = shared.scan_folder(*kind, path);
                let mut done = done.lock().unwrap();
                done[i] = Some(folder);
                shared.folders_done.fetch_add(1, Ordering::Relaxed);
                let partial = Library::new(
                    folders
                        .iter()
                        .zip(done.iter())
                        .map(|((kind, path), d)| d.clone().unwrap_or_else(|| before(*kind, path)))
                        .collect(),
                );
                shared.report();
                (shared.observer)(ScanEvent::FolderDone(&partial));
            });
        }
    });
    Library::new(
        done.into_inner()
            .unwrap()
            .into_iter()
            .map(|f| f.expect("every folder thread finished"))
            .collect(),
    )
}

struct Shared<'a> {
    known: HashMap<&'a Path, &'a AudioFile>,
    all_paths: Vec<&'a Path>,
    readers: Limit,
    files_found: AtomicUsize,
    files_read: AtomicUsize,
    folders: usize,
    folders_done: AtomicUsize,
    observer: &'a (dyn Fn(ScanEvent<'_>) + Sync),
}

impl Shared<'_> {
    fn report(&self) {
        (self.observer)(ScanEvent::Progress(Progress {
            folders: self.folders,
            folders_done: self.folders_done.load(Ordering::Relaxed),
            files_found: self.files_found.load(Ordering::Relaxed),
            files_read: self.files_read.load(Ordering::Relaxed),
        }));
    }

    fn scan_folder(&self, kind: Kind, path: &Path) -> Folder {
        let roots = walk::resolve(path);
        let reachable = roots.is_some();
        let mut units = Vec::new();
        for root in roots.into_iter().flatten() {
            let mut listed = Vec::new();
            walk::walk(&root.path, &self.all_paths, &mut |l| {
                listed.push(l);
                self.files_found.fetch_add(1, Ordering::Relaxed);
                self.report();
            });
            let found = self.read_all(kind, &root.prefix, listed);
            let root_name = root
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            units.extend(group::units(kind, &root.prefix, &root_name, found));
        }
        Folder {
            path: path.to_path_buf(),
            kind,
            reachable: Some(reachable),
            units,
        }
    }

    /// Reads the tags of the listed files on a few threads.
    fn read_all(&self, kind: Kind, prefix: &str, listed: Vec<walk::Listed>) -> Vec<group::Found> {
        let next = AtomicUsize::new(0);
        let listed: Vec<Mutex<Option<walk::Listed>>> =
            listed.into_iter().map(|l| Mutex::new(Some(l))).collect();
        let found: Mutex<Vec<group::Found>> = Mutex::new(Vec::with_capacity(listed.len()));
        std::thread::scope(|scope| {
            for _ in 0..READERS.min(listed.len()) {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(slot) = listed.get(i) else {
                            return;
                        };
                        let l = slot.lock().unwrap().take().expect("each file once");
                        let f = self.read_file(kind, prefix, l);
                        found.lock().unwrap().push(f);
                    }
                });
            }
        });
        found.into_inner().unwrap()
    }

    /// Reads the tags of a listed file, or takes them from the last scan when
    /// the file has the same size and time as then.
    fn read_file(&self, kind: Kind, prefix: &str, listed: walk::Listed) -> group::Found {
        let read = match self.known.get(listed.path.as_path()) {
            Some(old) if old.size == listed.size && old.modified == listed.modified => tags::Read {
                tags: old.tags.clone(),
                format: old.format.clone(),
                needs_converting: old.needs_converting,
            },
            _ => {
                let _reading = self.readers.take();
                let read = tags::read(&listed.path, &listed.extension, listed.playable);
                self.files_read.fetch_add(1, Ordering::Relaxed);
                self.report();
                read
            }
        };
        let stem = listed
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        group::Found {
            file: AudioFile {
                id: group::id(kind, prefix, &listed.rel),
                path: listed.path,
                title: read.tags.title.clone().unwrap_or(stem),
                tags: read.tags,
                size: listed.size,
                modified: listed.modified,
                format: read.format,
                needs_converting: read.needs_converting,
            },
            rel: listed.rel,
        }
    }
}

/// At most `n` holders at once.
struct Limit {
    free: Mutex<usize>,
    freed: Condvar,
}

struct Held<'a>(&'a Limit);

impl Limit {
    fn new(n: usize) -> Limit {
        Limit {
            free: Mutex::new(n),
            freed: Condvar::new(),
        }
    }

    fn take(&self) -> Held<'_> {
        let mut free = self.free.lock().unwrap();
        while *free == 0 {
            free = self.freed.wait(free).unwrap();
        }
        *free -= 1;
        Held(self)
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap() += 1;
        self.0.freed.notify_one();
    }
}
