//! Watches for the tests: the simulated watch in a temp folder, and the
//! things a contract test needs to know about the watch it runs against.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use garmin_music_manager::watch::simulated::SimulatedWatch;
use garmin_music_manager::watch::{Handle, Limits, Session, Stop, Watch};

/// A watch to run the contract suite against.
pub struct WatchUnderTest {
    pub watch: Box<dyn Watch>,
    pub limits: Limits,
    /// The switches, when the watch is simulated.
    pub simulated: Option<SimulatedWatch>,
    _folder: Option<tempfile::TempDir>,
}

/// The no-progress limit the tests use for the simulated watch.
pub const TEST_LIMIT: Duration = Duration::from_millis(200);

/// A fresh simulated watch in its own temp folder, with `capacity` bytes.
pub fn simulated_with_capacity(capacity: u64) -> WatchUnderTest {
    let folder = tempfile::tempdir().unwrap();
    let simulated = SimulatedWatch::with_capacity(folder.path(), capacity).unwrap();
    WatchUnderTest {
        watch: Box::new(simulated.clone()),
        limits: Limits {
            no_progress: TEST_LIMIT,
        },
        simulated: Some(simulated),
        _folder: Some(folder),
    }
}

pub fn simulated() -> WatchUnderTest {
    simulated_with_capacity(10_000_000)
}

impl WatchUnderTest {
    pub fn open(&self) -> Box<dyn Session> {
        self.watch
            .open(self.limits)
            .unwrap_or_else(|e| panic!("cannot open the watch: {e}"))
    }

    /// The simulated watch's switches; panics for a real watch.
    pub fn sim(&self) -> &SimulatedWatch {
        self.simulated.as_ref().expect("a simulated watch")
    }

    /// Puts a file on the watch the way another tool would, outside the port.
    /// Only a simulated watch can do that.
    pub fn put_foreign(&self, rel: &str, bytes: &[u8]) {
        let target = self.sim().folder().join(rel);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, bytes).unwrap();
    }

    /// Puts a fixture audio file on the watch the way another tool would.
    pub fn put_foreign_fixture(&self, rel: &str, fixture: &str) {
        let bytes = std::fs::read(super::fixture(fixture)).unwrap();
        self.put_foreign(rel, &bytes);
    }
}

/// The handle of the folder `name` at the top of the watch.
pub fn top_folder(session: &mut dyn Session, name: &str) -> Handle {
    session
        .list(Handle::TOP, &Stop::new())
        .unwrap()
        .into_iter()
        .find(|o| o.is_folder && o.name == name)
        .unwrap_or_else(|| panic!("no folder {name} at the top of the watch"))
        .handle
}

/// A name no earlier test run has used, so the suite can run on a real watch
/// without touching its files or reusing a deleted name.
pub fn unique_name(extension: &str) -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    format!("gmm-test-{nanos}-{n}.{extension}")
}

/// `n` bytes of test data, not all the same.
pub fn data(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i % 251) as u8).collect()
}
