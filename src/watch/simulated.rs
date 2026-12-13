//! The simulated watch: a folder on disk that behaves like the watch, with
//! switches for the faults the real one can show.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::{
    Handle, Limits, Object, ObjectTags, Refusal, Session, Space, Stop, Watch, WatchError,
    check_name,
};

/// A simulated watch backed by a folder. Clones share the folder and the
/// switches, so a test keeps one clone and gives another to the app.
#[derive(Clone)]
pub struct SimulatedWatch {
    inner: Arc<Inner>,
}

struct Inner {
    folder: PathBuf,
    capacity: u64,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Handles given out so far, to paths relative to the folder.
    handles: HashMap<u32, PathBuf>,
    by_path: HashMap<PathBuf, u32>,
    next_handle: u32,
    switches: Switches,
    /// Paths deleted so far, in lower case.
    deleted: HashSet<PathBuf>,
}

/// The faults the tests can switch on.
#[derive(Default)]
struct Switches {
    unplugged: bool,
    /// Counts the times the cable was pulled; a session lives only as long
    /// as the count it was opened under.
    unplugs: u64,
    held_elsewhere: bool,
    /// The watch is plugged in but does not offer its music storage.
    not_offering: bool,
    /// A wake leaves the watch not offering its storage.
    stays_not_offering: bool,
    /// A wake fails: nothing is reset.
    failing_wakes: bool,
    /// A session of this program holds the watch (under this unplug count).
    held_by_us: Option<u64>,
    /// Pull the cable once this many more bytes have been sent.
    unplug_after: Option<u64>,
    not_answering: bool,
    drop_next_send: bool,
    /// The next send keeps only this many bytes and says it went well.
    cut_next_send: Option<u64>,
    /// Sends wait before their first byte until this is off again.
    holding_sends: bool,
    /// Keep the watch's quirk: a send under a name that was deleted before
    /// is dropped silently. On by default.
    keep_reused_names: bool,
    /// Folders whose listing is refused with a general error, by their path
    /// from the top in lower case.
    unlistable: HashSet<PathBuf>,
}

impl Switches {
    fn pull_the_cable(&mut self) {
        self.unplugged = true;
        self.unplugs += 1;
        self.unplug_after = None;
    }
}

impl State {
    fn handle_for(&mut self, rel: &Path) -> Handle {
        if let Some(&n) = self.by_path.get(rel) {
            return Handle(n);
        }
        let n = self.next_handle;
        self.next_handle += 1;
        self.handles.insert(n, rel.to_path_buf());
        self.by_path.insert(rel.to_path_buf(), n);
        Handle(n)
    }

    /// A handle the watch gives for an object it then does not keep.
    fn handle_for_nothing(&mut self) -> Handle {
        let n = self.next_handle;
        self.next_handle += 1;
        Handle(n)
    }

    /// Drops the handle of a deleted object.
    fn forget(&mut self, rel: &Path) {
        if let Some(n) = self.by_path.remove(rel) {
            self.handles.remove(&n);
        }
    }

    /// The path of `handle`, relative to the folder.
    fn path_of(&self, handle: Handle) -> Option<PathBuf> {
        if handle == Handle::TOP {
            return Some(PathBuf::new());
        }
        self.handles.get(&handle.0).cloned()
    }
}

impl SimulatedWatch {
    /// The name the simulated watch gives.
    pub const NAME: &str = "Simulated watch";

    /// Text in the simulated identity file that must never show up in a
    /// response or a log line (spec W6).
    pub const IDENTITY_SENTINEL: &str = "SIMULATED-IDENTITY-SENTINEL-NOT-A-REAL-SERIAL-0000";

    /// A watch of 32 GB in `folder`. See [`SimulatedWatch::with_capacity`].
    pub fn new(folder: &Path) -> std::io::Result<SimulatedWatch> {
        SimulatedWatch::with_capacity(folder, 32_000_000_000)
    }

    /// A watch of `capacity` bytes in `folder`. Makes the folders `Music`,
    /// `Podcasts`, `Audiobooks` and `GARMIN`, and a made-up identity file
    /// `GARMIN/GarminDevice.xml`, when they are missing.
    pub fn with_capacity(folder: &Path, capacity: u64) -> std::io::Result<SimulatedWatch> {
        for name in ["Music", "Podcasts", "Audiobooks", "GARMIN"] {
            std::fs::create_dir_all(folder.join(name))?;
        }
        let identity = folder.join("GARMIN").join("GarminDevice.xml");
        if !identity.exists() {
            std::fs::write(&identity, identity_file())?;
        }
        Ok(SimulatedWatch {
            inner: Arc::new(Inner {
                folder: folder.to_path_buf(),
                capacity,
                state: Mutex::new(State {
                    next_handle: 1,
                    ..State::default()
                }),
            }),
        })
    }

    /// Pulls the cable: opening fails with [`WatchError::NoWatch`] until
    /// [`SimulatedWatch::plug_in`].
    pub fn unplug(&self) {
        self.switches(Switches::pull_the_cable);
    }

    /// Pulls the cable once `bytes` more bytes have reached the watch in
    /// sends; the send that is running then fails with
    /// [`WatchError::Unplugged`] and leaves the part it got.
    pub fn unplug_after_bytes(&self, bytes: u64) {
        self.switches(|s| s.unplug_after = Some(bytes));
    }

    /// The watch stops answering (or answers again): every operation then
    /// waits out the no-progress limit and fails with
    /// [`WatchError::NotAnswering`].
    pub fn stop_answering(&self, on: bool) {
        self.switches(|s| s.not_answering = on);
    }

    /// The next send says it went well, but the file is not kept.
    pub fn drop_next_send(&self) {
        self.switches(|s| s.drop_next_send = true);
    }

    /// The next send says it went well, but keeps only its first `bytes`
    /// bytes: the file on the watch has the wrong size.
    pub fn cut_next_send(&self, bytes: u64) {
        self.switches(|s| s.cut_next_send = Some(bytes));
    }

    /// Holds every send before its first byte (or lets them go): a slow
    /// watch that still makes progress, so the no-progress limit does not
    /// apply. A held send still ends when it is stopped or the cable is
    /// pulled. For tests that need a copy caught mid-file.
    pub fn hold_sends(&self, on: bool) {
        self.switches(|s| s.holding_sends = on);
    }

    /// Whether a send under a name deleted before (in any case) is dropped
    /// silently, as the real watch is reported to do. On by default.
    pub fn drop_reused_names(&self, on: bool) {
        self.switches(|s| s.keep_reused_names = !on);
    }

    /// Listing the folder at `folder` (from the top, `/` between folders,
    /// in any case) is refused from now on with a general error, as the real
    /// watch once refused one folder below `Music`. Everything else works.
    pub fn refuse_to_list(&self, folder: &str) {
        self.switches(|s| {
            s.unlistable.insert(lower(Path::new(folder)));
        });
    }

    /// Another program holds the watch (or lets go of it): opening fails
    /// with [`WatchError::HeldElsewhere`] while it does.
    pub fn hold_elsewhere(&self, held: bool) {
        self.switches(|s| s.held_elsewhere = held);
    }

    /// The watch is plugged in but does not offer its music storage until
    /// it is woken ([`Watch::wake`]): opening fails with
    /// [`WatchError::NotOffering`] until then.
    pub fn not_offering_until_woken(&self) {
        self.switches(|s| {
            s.not_offering = true;
            s.stays_not_offering = false;
        });
    }

    /// The watch is plugged in but does not offer its music storage, and a
    /// wake does not change that: opening fails with
    /// [`WatchError::NotOffering`] until [`SimulatedWatch::start_offering`].
    pub fn not_offering_even_when_woken(&self) {
        self.switches(|s| {
            s.not_offering = true;
            s.stays_not_offering = true;
        });
    }

    /// Every wake fails (or works again): it changes nothing and says
    /// "the simulated watch refused the reset".
    pub fn fail_wakes(&self, on: bool) {
        self.switches(|s| s.failing_wakes = on);
    }

    /// The watch offers its music storage by itself, without a wake (as it
    /// does on macOS a few seconds after it is plugged in).
    pub fn start_offering(&self) {
        self.switches(|s| s.not_offering = false);
    }

    /// Plugs the watch back in.
    pub fn plug_in(&self) {
        self.switches(|s| s.unplugged = false);
    }

    fn switches(&self, change: impl FnOnce(&mut Switches)) {
        change(&mut self.inner.state.lock().unwrap().switches);
    }

    /// The folder that holds the watch's files.
    pub fn folder(&self) -> &Path {
        &self.inner.folder
    }
}

impl Inner {
    fn space(&self) -> Space {
        Space {
            capacity: self.capacity,
            free: self.capacity.saturating_sub(bytes_below(&self.folder)),
        }
    }
}

/// The bytes all files below `folder` take.
fn bytes_below(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            Some(if metadata.is_dir() {
                bytes_below(&entry.path())
            } else {
                metadata.len()
            })
        })
        .sum()
}

impl Watch for SimulatedWatch {
    fn open(&self, limits: Limits) -> Result<Box<dyn Session>, WatchError> {
        if self.inner.state.lock().unwrap().switches.not_answering {
            return Err(no_answer(limits, &Stop::new()));
        }
        let mut state = self.inner.state.lock().unwrap();
        let switches = &mut state.switches;
        if switches.unplugged {
            return Err(WatchError::NoWatch);
        }
        if switches.not_offering {
            return Err(WatchError::NotOffering);
        }
        if switches.held_elsewhere || switches.held_by_us == Some(switches.unplugs) {
            return Err(WatchError::HeldElsewhere);
        }
        switches.held_by_us = Some(switches.unplugs);
        Ok(Box::new(SimulatedSession {
            inner: self.inner.clone(),
            limits,
            plugged_in_as: switches.unplugs,
        }))
    }

    fn wake(&self) -> Result<(), String> {
        let switches = &mut self.inner.state.lock().unwrap().switches;
        if switches.failing_wakes {
            return Err("the simulated watch refused the reset".into());
        }
        switches.not_offering &= switches.stays_not_offering;
        Ok(())
    }

    fn is_simulated(&self) -> bool {
        true
    }
}

struct SimulatedSession {
    inner: Arc<Inner>,
    limits: Limits,
    plugged_in_as: u64,
}

impl Drop for SimulatedSession {
    /// Lets go of the watch.
    fn drop(&mut self) {
        let switches = &mut self.inner.state.lock().unwrap().switches;
        if switches.held_by_us == Some(self.plugged_in_as) {
            switches.held_by_us = None;
        }
    }
}

impl SimulatedSession {
    /// How many of `n` bytes on their way reach the watch, and whether the
    /// cable is pulled on the way.
    fn bytes_arriving(&self, n: usize) -> (usize, bool) {
        let switches = &mut self.inner.state.lock().unwrap().switches;
        if switches.unplugs != self.plugged_in_as {
            return (0, true);
        }
        match switches.unplug_after {
            Some(budget) if budget < n as u64 => {
                switches.pull_the_cable();
                (budget as usize, true)
            }
            Some(budget) => {
                switches.unplug_after = Some(budget - n as u64);
                (n, false)
            }
            None => (n, false),
        }
    }

    /// Fails when the cable was pulled since the session began.
    fn alive(&self, stop: &Stop) -> Result<(), WatchError> {
        let (unplugs, not_answering) = {
            let switches = &self.inner.state.lock().unwrap().switches;
            (switches.unplugs, switches.not_answering)
        };
        if unplugs != self.plugged_in_as {
            return Err(WatchError::Unplugged);
        }
        if not_answering {
            return Err(no_answer(self.limits, stop));
        }
        Ok(())
    }

    /// Whether `folder` already holds something named `name`. Like the watch,
    /// names that differ only in case are the same name.
    fn name_taken(&self, folder: &Path, name: &str) -> bool {
        std::fs::read_dir(self.inner.folder.join(folder))
            .map(|entries| {
                entries.flatten().any(|entry| {
                    entry
                        .file_name()
                        .to_str()
                        .is_some_and(|n| n.to_lowercase() == name.to_lowercase())
                })
            })
            .unwrap_or(false)
    }

    /// The full path of a file on the watch.
    fn file_path(&self, file: Handle) -> Result<PathBuf, WatchError> {
        let rel = self
            .inner
            .state
            .lock()
            .unwrap()
            .path_of(file)
            .ok_or(WatchError::Refused(Refusal::NotFound))?;
        let path = self.inner.folder.join(rel);
        if path.is_file() {
            Ok(path)
        } else {
            Err(WatchError::Refused(Refusal::NotFound))
        }
    }

    /// The path of a folder, relative to the watch's folder.
    fn folder_path(&self, folder: Handle) -> Result<PathBuf, WatchError> {
        let rel = self
            .inner
            .state
            .lock()
            .unwrap()
            .path_of(folder)
            .ok_or(WatchError::Refused(Refusal::NotFound))?;
        if self.inner.folder.join(&rel).is_dir() {
            Ok(rel)
        } else {
            Err(WatchError::Refused(Refusal::NotFound))
        }
    }
}

impl Session for SimulatedSession {
    fn name(&self) -> String {
        SimulatedWatch::NAME.to_string()
    }

    fn space(&mut self, stop: &Stop) -> Result<Space, WatchError> {
        self.alive(stop)?;
        Ok(self.inner.space())
    }

    fn list(&mut self, folder: Handle, stop: &Stop) -> Result<Vec<Object>, WatchError> {
        self.alive(stop)?;
        let mut state = self.inner.state.lock().unwrap();
        let rel = state
            .path_of(folder)
            .ok_or(WatchError::Refused(Refusal::NotFound))?;
        if state.switches.unlistable.contains(&lower(&rel)) {
            return Err(WatchError::Refused(Refusal::Other("general error".into())));
        }
        let entries = std::fs::read_dir(self.inner.folder.join(&rel))
            .map_err(|_| WatchError::Refused(Refusal::NotFound))?;
        let mut objects = Vec::new();
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let is_folder = metadata.is_dir();
            objects.push(Object {
                handle: state.handle_for(&rel.join(&name)),
                is_folder,
                size: if is_folder { 0 } else { metadata.len() },
                modified: modified_secs(&metadata),
                tags: if is_folder {
                    ObjectTags::default()
                } else {
                    tags_of(&entry.path())
                },
                name,
            });
        }
        objects.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(objects)
    }

    fn create_folder(
        &mut self,
        parent: Handle,
        name: &str,
        stop: &Stop,
    ) -> Result<Handle, WatchError> {
        self.alive(stop)?;
        check_name(name)?;
        let folder = self.folder_path(parent)?;
        if self.name_taken(&folder, name) {
            return Err(WatchError::Refused(Refusal::AlreadyThere));
        }
        let rel = folder.join(name);
        std::fs::create_dir(self.inner.folder.join(&rel))
            .map_err(|e| WatchError::Refused(Refusal::Other(e.to_string())))?;
        Ok(self.inner.state.lock().unwrap().handle_for(&rel))
    }

    fn send(
        &mut self,
        parent: Handle,
        name: &str,
        size: u64,
        data: &mut dyn Read,
        stop: &Stop,
    ) -> Result<Handle, WatchError> {
        self.alive(stop)?;
        check_name(name)?;
        let folder = self.folder_path(parent)?;
        if self.name_taken(&folder, name) {
            return Err(WatchError::Refused(Refusal::AlreadyThere));
        }
        if size > self.inner.space().free {
            return Err(WatchError::Refused(Refusal::Full));
        }
        while self.inner.state.lock().unwrap().switches.holding_sends {
            if stop.is_stopped() {
                return Err(WatchError::Stopped);
            }
            self.alive(stop)?;
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let rel = folder.join(name);
        let mut file = std::fs::File::options()
            .write(true)
            .create_new(true)
            .open(self.inner.folder.join(&rel))
            .map_err(|e| WatchError::Refused(Refusal::Other(e.to_string())))?;
        let mut buffer = vec![0u8; 64 * 1024];
        let mut left = size;
        while left > 0 {
            let want = buffer.len().min(left as usize);
            let n = data
                .read(&mut buffer[..want])
                .map_err(|e| WatchError::Refused(Refusal::Other(e.to_string())))?;
            if n == 0 {
                break;
            }
            self.alive(stop)?;
            let (arrived, cable_pulled) = self.bytes_arriving(n);
            file.write_all(&buffer[..arrived])
                .map_err(|e| WatchError::Refused(Refusal::Other(e.to_string())))?;
            if cable_pulled {
                return Err(WatchError::Unplugged);
            }
            left -= n as u64;
        }
        let mut state = self.inner.state.lock().unwrap();
        if let Some(bytes) = state.switches.cut_next_send.take() {
            file.set_len(bytes.min(size))
                .map_err(|e| WatchError::Refused(Refusal::Other(e.to_string())))?;
        }
        drop(file);
        let reused = !state.switches.keep_reused_names && state.deleted.contains(&lower(&rel));
        if std::mem::take(&mut state.switches.drop_next_send) || reused {
            let _ = std::fs::remove_file(self.inner.folder.join(&rel));
            return Ok(state.handle_for_nothing());
        }
        Ok(state.handle_for(&rel))
    }

    fn delete(&mut self, object: Handle, stop: &Stop) -> Result<(), WatchError> {
        self.alive(stop)?;
        let mut state = self.inner.state.lock().unwrap();
        let rel = match state.path_of(object) {
            Some(rel) if object != Handle::TOP => rel,
            _ => return Err(WatchError::Refused(Refusal::NotFound)),
        };
        let path = self.inner.folder.join(&rel);
        let removed = if path.is_dir() {
            if std::fs::read_dir(&path).is_ok_and(|mut e| e.next().is_some()) {
                return Err(WatchError::Refused(Refusal::NotEmpty));
            }
            std::fs::remove_dir(&path)
        } else {
            std::fs::remove_file(&path)
        };
        removed.map_err(|_| WatchError::Refused(Refusal::NotFound))?;
        state.forget(&rel);
        state.deleted.insert(lower(&rel));
        Ok(())
    }

    fn read(&mut self, object: Handle, out: &mut dyn Write, stop: &Stop) -> Result<(), WatchError> {
        self.alive(stop)?;
        let path = self.file_path(object)?;
        let mut file =
            std::fs::File::open(path).map_err(|_| WatchError::Refused(Refusal::NotFound))?;
        std::io::copy(&mut file, out)
            .map_err(|e| WatchError::Refused(Refusal::Other(e.to_string())))?;
        Ok(())
    }
}

fn modified_secs(metadata: &std::fs::Metadata) -> Option<i64> {
    metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
}

/// The tags of an audio file, the way the watch would report them once it
/// has indexed the file. Other files have none.
fn tags_of(path: &Path) -> ObjectTags {
    let Some((extension, playable)) = crate::library::tags::audio_extension(path) else {
        return ObjectTags::default();
    };
    let tags = crate::library::tags::read(path, &extension, playable).tags;
    ObjectTags {
        title: tags.title,
        artist: tags.artist,
        album: tags.album,
    }
}

/// Waits out the no-progress limit, as a watch that does not answer makes
/// the app do.
fn no_answer(limits: Limits, stop: &Stop) -> WatchError {
    let start = std::time::Instant::now();
    while start.elapsed() < limits.no_progress {
        if stop.is_stopped() {
            return WatchError::Stopped;
        }
        std::thread::sleep(std::time::Duration::from_millis(5).min(limits.no_progress));
    }
    WatchError::NotAnswering
}

fn lower(rel: &Path) -> PathBuf {
    PathBuf::from(rel.to_string_lossy().to_lowercase())
}

/// A made-up identity file. The real one holds the serial number and unlock
/// codes; this one holds only sentinel text that tests look for.
fn identity_file() -> String {
    let sentinel = SimulatedWatch::IDENTITY_SENTINEL;
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!-- Made up by garmin-music-manager's simulated watch. Not a real watch. -->\n\
         <Device>\n  <Model><Description>{sentinel}</Description></Model>\n  \
         <Id>{sentinel}</Id>\n  <UnlockCode>{sentinel}</UnlockCode>\n</Device>\n"
    )
}
