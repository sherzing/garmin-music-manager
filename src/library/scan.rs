//! The scan: each library folder on its own thread, so one share that hangs
//! does not hold up the others, and at most a few tag reads at a time, so
//! the share is not hammered.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use super::{
    AudioFile, Folder, Kind, Library, Playlist, PlaylistFolder, cache, group, playlist, tags, walk,
};
use crate::config::LibraryConfig;

/// Tag reads in flight at once, over all library folders.
const READERS: usize = 4;

/// How often a first scan of a library folder publishes what it has read so
/// far: often enough that the list fills while a large share is read, not so
/// often that regrouping the folder costs much.
pub const PUBLISH_EVERY: Duration = Duration::from_secs(3);

/// How long a folder's tag reads wait for the other folders to be listed.
const LIST_FIRST_AT_MOST: Duration = Duration::from_secs(30);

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
    /// A library folder that had nothing before is being read for the first
    /// time: the library holds its units whose files have all been read so
    /// far, plus what [`ScanEvent::FolderDone`] would hold.
    Growing(&'a Library),
}

/// Scans the library folders. `previous` is the last scan, whose tags are
/// reused for files that have not changed. Never writes into the library.
pub fn scan(config: &LibraryConfig, previous: Option<&Library>) -> Library {
    scan_observed(config, previous, &|_| {})
}

/// [`scan`], telling `observer` how far it is, and publishing a folder that
/// is read for the first time every [`PUBLISH_EVERY`].
pub fn scan_observed(
    config: &LibraryConfig,
    previous: Option<&Library>,
    observer: &(dyn Fn(ScanEvent<'_>) + Sync),
) -> Library {
    scan_publishing(config, previous, PUBLISH_EVERY, observer)
}

/// [`scan_observed`], publishing a folder that is read for the first time
/// every `every` while it is read.
pub fn scan_publishing(
    config: &LibraryConfig,
    previous: Option<&Library>,
    every: Duration,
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
        before: folders
            .iter()
            .map(|(kind, path)| before(*kind, path))
            .collect(),
        current: Mutex::new(vec![None; folders.len()]),
        every,
        listing: Countdown::new(folders.len()),
        list_first_at_most: LIST_FIRST_AT_MOST,
        playlists_before: previous.map_or_else(
            || {
                let empty = Library::not_scanned(config);
                (empty.playlist_folders, Vec::new())
            },
            |p| (p.playlist_folders.clone(), p.playlists.clone()),
        ),
    };
    // Playlist folders are listed beside the library folders, each on its
    // own thread; their entries are read once the library is done.
    let other_folders: Vec<&Path> = shared
        .all_paths
        .iter()
        .copied()
        .chain(config.playlists.iter().map(PathBuf::as_path))
        .collect();
    let mut listed_playlists: Vec<playlist::ListedFolder> = Vec::new();
    std::thread::scope(|scope| {
        let listing: Vec<_> = config
            .playlists
            .iter()
            .map(|folder| {
                let other_folders = &other_folders;
                scope.spawn(move || playlist::list(folder, other_folders))
            })
            .collect();
        for (i, (kind, path)) in folders.iter().enumerate() {
            let shared = &shared;
            scope.spawn(move || {
                let folder = shared.scan_folder(i, *kind, path);
                shared.folders_done.fetch_add(1, Ordering::Relaxed);
                let partial = shared.publish(i, folder);
                shared.report();
                (shared.observer)(ScanEvent::FolderDone(&partial));
            });
        }
        listed_playlists = listing
            .into_iter()
            .map(|t| t.join().expect("the playlist folder thread finished"))
            .collect();
    });
    let library = Library::new(
        shared
            .current
            .into_inner()
            .unwrap()
            .into_iter()
            .map(|f| f.expect("every folder thread finished"))
            .collect(),
    );
    let resolver = playlist::Resolver::new(library.files_with_kind());
    let playlists: Vec<Playlist> = listed_playlists
        .iter()
        .flat_map(|f| &f.files)
        .map(|l| resolver.read(l))
        .collect();
    drop(resolver);
    let playlist_folders = listed_playlists.into_iter().map(|f| f.folder).collect();
    library.with_playlists(playlist_folders, playlists)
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
    /// Each folder as the last scan had it.
    before: Vec<Folder>,
    /// Each folder as far as this scan has got: done, growing, or not yet.
    current: Mutex<Vec<Option<Folder>>>,
    /// How often a folder read for the first time is published.
    every: Duration,
    /// The folders still being listed.
    listing: Countdown,
    /// How long tag reads wait for the other folders to be listed, so a
    /// share that hangs holds up the others only this long.
    list_first_at_most: Duration,
    /// The playlist folders and playlists of the last scan, shown until this
    /// scan has read them again.
    playlists_before: (Vec<PlaylistFolder>, Vec<Playlist>),
}

impl Shared<'_> {
    /// Puts `folder` in place `i` and gives the library as it now stands:
    /// for folders not got to yet, what the last scan had.
    fn publish(&self, i: usize, folder: Folder) -> Library {
        let mut current = self.current.lock().unwrap();
        current[i] = Some(folder);
        Library::new(
            current
                .iter()
                .zip(&self.before)
                .map(|(now, before)| now.clone().unwrap_or_else(|| before.clone()))
                .collect(),
        )
        .with_playlists(
            self.playlists_before.0.clone(),
            self.playlists_before.1.clone(),
        )
    }

    fn report(&self) {
        (self.observer)(ScanEvent::Progress(Progress {
            folders: self.folders,
            folders_done: self.folders_done.load(Ordering::Relaxed),
            files_found: self.files_found.load(Ordering::Relaxed),
            files_read: self.files_read.load(Ordering::Relaxed),
        }));
    }

    fn scan_folder(&self, i: usize, kind: Kind, path: &Path) -> Folder {
        let roots = walk::resolve(path);
        let reachable = roots.is_some();
        // List every root of the folder first, then read tags once all
        // folders are listed: tag reads of one folder slow down the listing
        // of the others on the same share.
        let mut walked = Vec::new();
        for root in roots.into_iter().flatten() {
            let mut listed = Vec::new();
            walk::walk(&root.path, &self.all_paths, &mut |l| {
                listed.push(l);
                self.files_found.fetch_add(1, Ordering::Relaxed);
                self.report();
            });
            walked.push((root, listed));
        }
        self.listing.done_and_wait(self.list_first_at_most);
        // Only a folder that showed nothing before grows while it is read: a
        // rescan keeps showing the last scan's units until it is done.
        let grows = self.before[i].units.is_empty();
        // The first whole unit is published at once, later ones at most
        // every `self.every`.
        let mut last_published: Option<Instant> = None;
        let mut units = Vec::new();
        for (root, listed) in walked {
            let root_name = root
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // Files not read yet per unit, and how many units are whole.
            let mut unread: HashMap<&str, usize> = HashMap::new();
            for l in &listed {
                *unread.entry(group::unit_key(kind, &l.rel)).or_default() += 1;
            }
            let mut whole = 0;
            let mut whole_published = 0;
            let read_so_far = |found: &[group::Found]| {
                if !grows {
                    return;
                }
                let newest = found.last().expect("called after each file read");
                if let Some(n) = unread.get_mut(group::unit_key(kind, &newest.rel)) {
                    *n -= 1;
                    if *n == 0 {
                        whole += 1;
                    }
                }
                let due = last_published.is_none_or(|at| at.elapsed() >= self.every);
                if whole == whole_published || !due {
                    return;
                }
                let read: Vec<group::Found> = found
                    .iter()
                    .filter(|f| unread.get(group::unit_key(kind, &f.rel)) == Some(&0))
                    .map(|f| group::Found {
                        rel: f.rel.clone(),
                        file: f.file.clone(),
                    })
                    .collect();
                let mut growing = units.clone();
                growing.extend(group::units(kind, &root.prefix, &root_name, read));
                let folder = Folder {
                    path: path.to_path_buf(),
                    kind,
                    reachable: Some(true),
                    units: growing,
                };
                let library = self.publish(i, folder);
                (self.observer)(ScanEvent::Growing(&library));
                whole_published = whole;
                last_published = Some(Instant::now());
            };
            let found = self.read_all(kind, &root.prefix, &listed, read_so_far);
            units.extend(group::units(kind, &root.prefix, &root_name, found));
        }
        Folder {
            path: path.to_path_buf(),
            kind,
            reachable: Some(reachable),
            units,
        }
    }

    /// Reads the tags of the listed files on a few threads, handing the files
    /// read so far to `read_so_far` after each one.
    fn read_all(
        &self,
        kind: Kind,
        prefix: &str,
        listed: &[walk::Listed],
        mut read_so_far: impl FnMut(&[group::Found]) + Send,
    ) -> Vec<group::Found> {
        let next = AtomicUsize::new(0);
        let found: Mutex<Vec<group::Found>> = Mutex::new(Vec::with_capacity(listed.len()));
        let read_so_far = Mutex::new(&mut read_so_far);
        std::thread::scope(|scope| {
            for _ in 0..READERS.min(listed.len()) {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(l) = listed.get(i) else {
                            return;
                        };
                        let f = self.read_file(kind, prefix, l);
                        let mut found = found.lock().unwrap();
                        found.push(f);
                        (read_so_far.lock().unwrap())(&found);
                    }
                });
            }
        });
        found.into_inner().unwrap()
    }

    /// Reads the tags of a listed file, or takes them from the last scan when
    /// the file has the same size and time as then.
    fn read_file(&self, kind: Kind, prefix: &str, listed: &walk::Listed) -> group::Found {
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
                path: listed.path.clone(),
                title: read.tags.title.clone().unwrap_or(stem),
                tags: read.tags,
                size: listed.size,
                modified: listed.modified,
                format: read.format,
                needs_converting: read.needs_converting,
            },
            rel: listed.rel.clone(),
        }
    }
}

/// Counts down to zero; waiters wake when it gets there.
struct Countdown {
    left: Mutex<usize>,
    zero: Condvar,
}

impl Countdown {
    fn new(n: usize) -> Countdown {
        Countdown {
            left: Mutex::new(n),
            zero: Condvar::new(),
        }
    }

    /// Counts one down, then waits until the count is zero or `at_most` has
    /// passed.
    fn done_and_wait(&self, at_most: Duration) {
        let mut left = self.left.lock().unwrap();
        *left = left.saturating_sub(1);
        if *left == 0 {
            self.zero.notify_all();
            return;
        }
        let _ = self
            .zero
            .wait_timeout_while(left, at_most, |left| *left > 0)
            .unwrap();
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
