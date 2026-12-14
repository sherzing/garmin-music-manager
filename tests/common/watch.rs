//! Watches for the tests: the simulated watch in a temp folder, the real
//! watch's code over mtp-rs's virtual MTP device, the real watch itself when
//! `GMM_REAL_WATCH=1` says one is plugged in, and the things a contract test
//! needs to know about the watch it runs against.

use std::collections::HashSet;
use std::io::Write as _;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use garmin_music_manager::watch::mtp::MtpWatch;
use garmin_music_manager::watch::simulated::SimulatedWatch;
use garmin_music_manager::watch::{
    AudioFiles, Handle, Limits, Object, Session, Space, Stop, Watch, WatchError, audio_files,
};
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig};

/// A watch to run the contract suite against.
pub struct WatchUnderTest {
    pub watch: Box<dyn Watch>,
    pub limits: Limits,
    /// The switches, when the watch is simulated.
    pub simulated: Option<SimulatedWatch>,
    /// The serial number the watch reports over USB, so a test can check
    /// that it shows up nowhere. Never printed.
    pub serial: Option<String>,
    /// Whether this is the real watch: a test that fails part-way leaves
    /// its `gmm-test-*` files there, so they are removed on the way out.
    real: bool,
    _folder: Option<tempfile::TempDir>,
    /// Held while a test runs against the real watch: only one program, and
    /// one session in it, can hold the watch.
    _one_at_a_time: Option<MutexGuard<'static, ()>>,
}

/// The no-progress limit the tests use for the simulated watch.
pub const TEST_LIMIT: Duration = Duration::from_millis(200);

/// The no-progress limit for the virtual MTP device: it answers at once, but
/// it speaks the whole protocol, so it gets more room than the simulated
/// watch on a busy test machine.
pub const VIRTUAL_LIMIT: Duration = Duration::from_secs(5);

/// The serial number the virtual MTP device reports.
pub const VIRTUAL_SERIAL: &str = "VIRTUAL-SERIAL-NOT-A-REAL-ONE";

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
        serial: None,
        real: false,
        _folder: Some(folder),
        _one_at_a_time: None,
    }
}

pub fn simulated() -> WatchUnderTest {
    simulated_with_capacity(10_000_000)
}

/// A fresh virtual MTP device in its own temp folder, laid out like the
/// watch, reached through the real watch's adapter.
pub fn virtual_mtp() -> WatchUnderTest {
    virtual_mtp_with(|_| {})
}

/// Like [`virtual_mtp`], with `change` made to the device's configuration.
pub fn virtual_mtp_with(change: impl FnOnce(&mut VirtualDeviceConfig)) -> WatchUnderTest {
    let folder = tempfile::tempdir().unwrap();
    for name in ["Music", "Podcasts", "Audiobooks", "GARMIN"] {
        std::fs::create_dir_all(folder.path().join(name)).unwrap();
    }
    std::fs::write(
        folder.path().join("GARMIN").join("GarminDevice.xml"),
        SimulatedWatch::IDENTITY_SENTINEL,
    )
    .unwrap();
    let mut config = VirtualDeviceConfig {
        manufacturer: "Garmin".into(),
        model: "Virtual watch".into(),
        serial: VIRTUAL_SERIAL.into(),
        storages: vec![VirtualStorageConfig {
            description: "Internal Storage".into(),
            capacity: 64 * 1024 * 1024,
            backing_dir: folder.path().to_path_buf(),
            read_only: false,
        }],
        // Like the watch: no Android extensions, so a stopped send is ended
        // the way a camera or the watch ends it.
        android: false,
        supports_edit_objects: false,
        event_poll_interval: Duration::ZERO,
        watch_backing_dirs: false,
        ..Default::default()
    };
    change(&mut config);
    let watch =
        MtpWatch::opening_with(move |builder| Box::pin(builder.open_virtual(config.clone())));
    WatchUnderTest {
        watch: Box::new(watch),
        limits: Limits {
            no_progress: VIRTUAL_LIMIT,
        },
        simulated: None,
        serial: Some(VIRTUAL_SERIAL.into()),
        real: false,
        _folder: Some(folder),
        _one_at_a_time: None,
    }
}

/// The real watch over USB when `GMM_REAL_WATCH=1`. Otherwise says on the
/// terminal (past the test harness's capture) that `test` did not run, and
/// gives `None`. Tests on the real watch take turns.
pub fn real_watch(test: &str) -> Option<WatchUnderTest> {
    if std::env::var("GMM_REAL_WATCH").as_deref() != Ok("1") {
        let _ = writeln!(
            std::io::stderr(),
            "NOT RUN on the real watch: {test} (set GMM_REAL_WATCH=1 with the watch plugged in)"
        );
        return None;
    }
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    Some(WatchUnderTest {
        watch: Box::new(MtpWatch::new()),
        limits: Limits::default(),
        simulated: None,
        serial: real_serial(),
        real: true,
        _folder: None,
        _one_at_a_time: Some(turn),
    })
}

/// The serial number of the Garmin MTP device on USB, as its descriptor
/// gives it.
fn real_serial() -> Option<String> {
    mtp_rs::MtpDevice::list_devices()
        .ok()?
        .into_iter()
        .find(|d| d.vendor_id == 0x091e)
        .and_then(|d| d.serial_number)
}

/// A contract suite's way to get a watch for one test: `None` when that
/// watch is not there to test.
pub fn simulated_for(_test: &str) -> Option<WatchUnderTest> {
    Some(simulated())
}

pub fn virtual_mtp_for(_test: &str) -> Option<WatchUnderTest> {
    Some(virtual_mtp())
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

    /// The watch's audio files and playlists once two listings in a row
    /// agree. The real watch rewrites a list it was sent about two seconds
    /// later, and a read in that time can break off, so on the real watch
    /// this waits half a second between listings, for 20 s at most. The
    /// simulated watch counts reads instead of seconds, so it never waits.
    pub fn steady_listing(&self, session: &mut dyn Session) -> AudioFiles {
        let pause = if self.real {
            Duration::from_millis(500)
        } else {
            Duration::ZERO
        };
        let give_up = Instant::now() + Duration::from_secs(20);
        let mut last = audio_files(session, &Stop::new()).unwrap();
        loop {
            std::thread::sleep(pause);
            let now = audio_files(session, &Stop::new()).unwrap();
            if now == last {
                return now;
            }
            assert!(
                Instant::now() < give_up,
                "two listings in a row never agreed; the last: {now:?}"
            );
            last = now;
        }
    }
}

/// Test tracks sent into a new folder in `Music`, all under names from
/// [`unique_name`], so the suite can make and remove them on the real watch.
pub struct TestTracks {
    pub music: Handle,
    pub folder: Handle,
    pub folder_name: String,
    /// The tracks' names, in the order they were sent.
    pub names: Vec<String>,
}

impl TestTracks {
    /// Sends `n` short MP3s into a new folder in `Music`.
    pub fn send(session: &mut dyn Session, n: usize) -> TestTracks {
        let music = top_folder(session, "Music");
        let folder_name = unique_name("folder");
        let folder = session
            .create_folder(music, &folder_name, &Stop::new())
            .unwrap();
        let names: Vec<String> = (0..n).map(|_| unique_name("mp3")).collect();
        for (i, name) in names.iter().enumerate() {
            let audio = mp3(2000 + 500 * i);
            session
                .send(
                    folder,
                    name,
                    audio.len() as u64,
                    &mut &audio[..],
                    &Stop::new(),
                )
                .unwrap();
        }
        TestTracks {
            music,
            folder,
            folder_name,
            names,
        }
    }

    /// The path from the top of track `i`, as the listing gives it.
    pub fn path(&self, i: usize) -> String {
        format!("Music/{}/{}", self.folder_name, self.names[i])
    }

    /// Removes the tracks and their folder. The watch may list a track a
    /// second time after a list named it, so this deletes what is listed
    /// until the folder is empty.
    pub fn remove(self, session: &mut dyn Session) {
        for _ in 0..3 {
            let inside = session.list(self.folder, &Stop::new()).unwrap();
            if inside.is_empty() {
                break;
            }
            for object in inside {
                let _ = session.delete(object.handle, &Stop::new());
            }
        }
        session.delete(self.folder, &Stop::new()).unwrap();
    }
}

/// Sends a list file named `name` into `folder`, holding `lines` with `end`
/// after each.
pub fn send_list(
    session: &mut dyn Session,
    folder: Handle,
    name: &str,
    lines: &[String],
    end: &str,
) -> Handle {
    let text: String = lines.iter().map(|l| format!("{l}{end}")).collect();
    session
        .send(
            folder,
            name,
            text.len() as u64,
            &mut text.as_bytes(),
            &Stop::new(),
        )
        .unwrap()
}

impl Drop for WatchUnderTest {
    /// After a test on the real watch failed part-way, removes what this run
    /// made there: objects named by [`unique_name`] in this process, in the
    /// three audio folders, with what is in them. Nothing else is touched.
    fn drop(&mut self) {
        if !self.real || !std::thread::panicking() {
            return;
        }
        let Ok(mut session) = self.watch.open(self.limits) else {
            return;
        };
        let ours = NAMES_MADE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_default();
        let stop = Stop::new();
        let Ok(top) = session.list(Handle::TOP, &stop) else {
            return;
        };
        for folder in top
            .iter()
            .filter(|o| o.is_folder && ["Music", "Podcasts", "Audiobooks"].contains(&&*o.name))
        {
            let Ok(listed) = session.list(folder.handle, &stop) else {
                continue;
            };
            // Files (such as lists) first, then folders. After a list named
            // a track the watch lists it under a second handle too, so a
            // folder is emptied in a few passes.
            let mut ours_here: Vec<_> = listed.iter().filter(|o| ours.contains(&o.name)).collect();
            ours_here.sort_by_key(|o| o.is_folder);
            for object in ours_here {
                if object.is_folder {
                    for _ in 0..3 {
                        let inside = session.list(object.handle, &stop).unwrap_or_default();
                        if inside.is_empty() {
                            break;
                        }
                        for inside in inside {
                            let _ = session.delete(inside.handle, &stop);
                        }
                    }
                }
                let _ = session.delete(object.handle, &stop);
            }
        }
    }
}

/// The names [`unique_name`] gave out in this process.
static NAMES_MADE: Mutex<Option<HashSet<String>>> = Mutex::new(None);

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
    let name = format!("gmm-test-{nanos}-{n}.{extension}");
    NAMES_MADE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashSet::new)
        .insert(name.clone());
    name
}

/// An MP3 of at least `n` bytes: the fixture `morning.mp3` with its audio
/// frames repeated, one stream under one tag. The real watch reads every
/// file it is sent under an audio name; bytes that are not audio it drops,
/// or keeps as an object it then cannot describe. The app only ever sends
/// audio.
pub fn mp3(n: usize) -> Vec<u8> {
    let file = std::fs::read(super::fixture("morning.mp3")).unwrap();
    assert_eq!(&file[..3], b"ID3", "morning.mp3 starts with an ID3v2 tag");
    let tag = 10
        + file[6..10]
            .iter()
            .fold(0usize, |size, &b| (size << 7) | usize::from(b & 0x7f));
    let (head, frames) = file.split_at(tag);
    let copies = n.saturating_sub(head.len()).div_ceil(frames.len()).max(1);
    [head, &frames.repeat(copies)].concat()
}

/// A session that hands every call on to a real one, and first gives each
/// delete and send to a hook, by the object's name: the hook can do
/// something at that moment (pull the cable, cancel, look at the state
/// file) and can make the watch refuse the call. For what the simulated
/// watch has no switch for, such as a delete the watch refuses.
pub struct Hooked {
    inner: Box<dyn Session>,
    /// The name of each object listed so far, by handle.
    names: std::collections::HashMap<Handle, String>,
    before_delete: Hook,
    before_send: Hook,
}

/// What [`Hooked`] calls with an object's name; an error it gives is the
/// watch's answer.
type Hook = Box<dyn FnMut(&str) -> Option<WatchError> + Send>;

impl Hooked {
    pub fn new(inner: Box<dyn Session>) -> Hooked {
        Hooked {
            inner,
            names: Default::default(),
            before_delete: Box::new(|_| None),
            before_send: Box::new(|_| None),
        }
    }

    /// Calls `hook` with the name of each object before it is deleted; an
    /// error it gives is the delete's answer, and nothing is deleted.
    pub fn on_delete(
        mut self,
        hook: impl FnMut(&str) -> Option<WatchError> + Send + 'static,
    ) -> Hooked {
        self.before_delete = Box::new(hook);
        self
    }

    /// Calls `hook` with the name of each file before it is sent; an error
    /// it gives is the send's answer, and nothing is sent.
    pub fn on_send(
        mut self,
        hook: impl FnMut(&str) -> Option<WatchError> + Send + 'static,
    ) -> Hooked {
        self.before_send = Box::new(hook);
        self
    }
}

impl Session for Hooked {
    fn name(&self) -> String {
        self.inner.name()
    }

    fn space(&mut self, stop: &Stop) -> Result<Space, WatchError> {
        self.inner.space(stop)
    }

    fn list(&mut self, folder: Handle, stop: &Stop) -> Result<Vec<Object>, WatchError> {
        let listed = self.inner.list(folder, stop)?;
        for object in &listed {
            self.names.insert(object.handle, object.name.clone());
        }
        Ok(listed)
    }

    fn create_folder(
        &mut self,
        parent: Handle,
        name: &str,
        stop: &Stop,
    ) -> Result<Handle, WatchError> {
        self.inner.create_folder(parent, name, stop)
    }

    fn send(
        &mut self,
        parent: Handle,
        name: &str,
        size: u64,
        data: &mut dyn std::io::Read,
        stop: &Stop,
    ) -> Result<Handle, WatchError> {
        if let Some(error) = (self.before_send)(name) {
            return Err(error);
        }
        self.inner.send(parent, name, size, data, stop)
    }

    fn delete(&mut self, object: Handle, stop: &Stop) -> Result<(), WatchError> {
        let name = self.names.get(&object).cloned().unwrap_or_default();
        if let Some(error) = (self.before_delete)(&name) {
            return Err(error);
        }
        self.inner.delete(object, stop)
    }

    fn read(
        &mut self,
        object: Handle,
        out: &mut dyn std::io::Write,
        stop: &Stop,
    ) -> Result<(), WatchError> {
        self.inner.read(object, out, stop)
    }
}

/// A small M4B audiobook.
pub fn m4b() -> Vec<u8> {
    std::fs::read(super::fixture("book.m4b")).unwrap()
}

/// `n` bytes of test data, not all the same.
pub fn data(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i % 251) as u8).collect()
}
