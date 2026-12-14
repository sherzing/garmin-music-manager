//! The scanner: scans the library on its own thread, so the HTTP API never
//! waits on the file system. A network share that has gone away can make a
//! single `stat` hang for a long time; the API answers from what the
//! scanner last knew.

use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, RwLock};

use crate::config::LibraryConfig;
use crate::library::{self, Library, Progress, ScanEvent};

/// How far the scanner is.
#[derive(Clone, Debug, Default)]
pub(crate) struct ScanProgress {
    pub running: bool,
    pub scans_finished: u64,
    /// The scan running now, or else the last one.
    pub scan: Progress,
}

struct Shared {
    library: RwLock<Arc<Library>>,
    progress: Mutex<ScanProgress>,
}

/// The handle the API holds. Dropping it ends the scanner thread after the
/// scan it is in.
pub(crate) struct Scanner {
    shared: Arc<Shared>,
    requests: Mutex<mpsc::Sender<()>>,
}

impl Scanner {
    /// Shows the cached index at once (if there is one) and starts a scan in
    /// the background.
    pub fn start(config: LibraryConfig, cache_folder: Option<PathBuf>) -> Scanner {
        let cached = cache_folder
            .as_deref()
            .and_then(|folder| Library::load_index(folder, &config));
        let first = cached.unwrap_or_else(|| Library::not_scanned(&config));
        let shared = Arc::new(Shared {
            library: RwLock::new(Arc::new(first)),
            progress: Mutex::new(ScanProgress {
                running: true,
                ..ScanProgress::default()
            }),
        });
        let (requests, waiting) = mpsc::channel();
        let thread_shared = shared.clone();
        std::thread::Builder::new()
            .name("library scanner".to_string())
            .spawn(move || run(thread_shared, config, cache_folder, waiting))
            .expect("can start the scanner thread");
        Scanner {
            shared,
            requests: Mutex::new(requests),
        }
    }

    /// The last scan.
    pub fn library(&self) -> Arc<Library> {
        self.shared.library.read().unwrap().clone()
    }

    pub fn progress(&self) -> ScanProgress {
        self.shared.progress.lock().unwrap().clone()
    }

    /// Asks for another scan. Requests made while a scan runs give one more
    /// scan after it.
    pub fn rescan(&self) {
        let mut progress = self.shared.progress.lock().unwrap();
        progress.running = true;
        let _ = self.requests.lock().unwrap().send(());
    }
}

fn run(
    shared: Arc<Shared>,
    config: LibraryConfig,
    cache_folder: Option<PathBuf>,
    waiting: mpsc::Receiver<()>,
) {
    loop {
        let previous = shared.library.read().unwrap().clone();
        shared.progress.lock().unwrap().scan = Progress::default();
        let library = library::scan_observed(&config, Some(&previous), &|event| match event {
            ScanEvent::Progress(progress) => shared.progress.lock().unwrap().scan = progress,
            ScanEvent::FolderDone(partial) | ScanEvent::Growing(partial) => {
                *shared.library.write().unwrap() = Arc::new(partial.clone());
            }
        });
        if let Some(folder) = &cache_folder
            && let Err(error) = library.save_index(folder)
        {
            crate::log::stderr_line(&format!(
                "gmm: cannot keep the library index in {}: {error}",
                folder.display()
            ));
        }
        *shared.library.write().unwrap() = Arc::new(library);
        {
            let mut progress = shared.progress.lock().unwrap();
            progress.scans_finished += 1;
            // Requests that came in during the scan get one more scan.
            let mut asked_again = false;
            while waiting.try_recv().is_ok() {
                asked_again = true;
            }
            if asked_again {
                continue;
            }
            progress.running = false;
        }
        if waiting.recv().is_err() {
            return;
        }
    }
}
