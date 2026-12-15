//! The simulated watch: a folder on disk that behaves like the watch, with
//! switches for the faults the real one can show.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::playlist::{Matcher, is_list_name, watch_form};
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
    /// Lists sent into the music folder that the watch has not rewritten
    /// yet, by path relative to the folder.
    rewrites: HashMap<PathBuf, Rewrite>,
    /// The tracks a list sent to the watch named, by path relative to the
    /// folder: the second handle each is listed under, and the unplug count
    /// it was made under. The real watch lists such a track twice (same
    /// name, same size, another handle) while it stays plugged in; it is
    /// one file. What happens after unplugging is not known yet; here the
    /// second handle is gone once the watch is plugged in anew.
    second_handles: HashMap<PathBuf, (u32, u64)>,
}

/// A list the watch will rewrite in its own form. The real watch does it
/// about two seconds after the send, sometimes more than four; the simulated
/// one counts reads instead, so tests never wait: the first read gives the
/// bytes as sent, and from the next read on the file holds the watch's form,
/// unless the rewrite was put off by more reads
/// ([`SimulatedWatch::put_off_list_rewrites`]).
struct Rewrite {
    /// How many reads gave the bytes as sent so far.
    reads: u32,
    /// How many more reads than one give the bytes as sent.
    put_off: u32,
    /// The list in the watch's own form.
    watch_form: Vec<u8>,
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
    /// Whether that is a break of a moment: the watch is there again at
    /// once. Then the next break, if any, counts from there.
    breaking: bool,
    more_breaks: std::collections::VecDeque<u64>,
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
    /// The next read between a list's first read and its rewrite breaks
    /// off.
    break_off_rewrite_read: bool,
    /// Every read of a list file is refused.
    lists_unreadable: bool,
    /// The first open after each break of the connection is refused.
    refusing_first_open_after_a_break: bool,
    /// The next open is refused (set by a break while the above is on).
    refuse_next_open: bool,
    /// Lists sent from now on are rewritten this many reads later than at
    /// their second read.
    list_rewrites_put_off: u32,
    /// Deletes wait before they delete until this is off again.
    holding_deletes: bool,
    /// A delete waits now.
    holding_a_delete: bool,
    /// Pull the cable at the delete after this many more deletes; whether
    /// that is a break of a moment.
    unplug_after_deletes: Option<(u32, bool)>,
}

impl Switches {
    fn pull_the_cable(&mut self) {
        self.unplugged = true;
        self.unplugs += 1;
        self.unplug_after = None;
        self.refuse_next_open = self.refusing_first_open_after_a_break;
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

    /// Breaks the connection for a moment, as the plug does now and then for
    /// a few milliseconds: the session open now fails with
    /// [`WatchError::Unplugged`], and the watch is there again at the next
    /// open.
    pub fn break_the_connection(&self) {
        self.switches(|s| {
            s.pull_the_cable();
            s.unplugged = false;
        });
    }

    /// From now on the first open after each break of the connection (or
    /// pull of the cable) is refused with an I/O error, as the real watch's
    /// was right after a break: the device was not ready yet. The open
    /// after it works.
    pub fn refuse_the_first_open_after_a_break(&self) {
        self.switches(|s| s.refusing_first_open_after_a_break = true);
    }

    /// Breaks the connection for a moment once `bytes[0]` more bytes have
    /// reached the watch in sends, then again once `bytes[1]` more have
    /// after that, and so on: each time the send that is running fails with
    /// [`WatchError::Unplugged`] and leaves the part it got, and the watch
    /// is there again at the next open.
    pub fn break_the_connection_after_bytes(&self, bytes: &[u64]) {
        self.switches(|s| {
            let mut breaks: std::collections::VecDeque<u64> = bytes.iter().copied().collect();
            s.unplug_after = breaks.pop_front();
            s.breaking = s.unplug_after.is_some();
            s.more_breaks = breaks;
        });
    }

    /// Pulls the cable once `bytes` more bytes have reached the watch in
    /// sends; the send that is running then fails with
    /// [`WatchError::Unplugged`] and leaves the part it got.
    pub fn unplug_after_bytes(&self, bytes: u64) {
        self.switches(|s| {
            s.unplug_after = Some(bytes);
            s.breaking = false;
        });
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

    /// Holds every delete before it deletes (or lets them go). A held
    /// delete still ends when it is stopped or the cable is pulled. For
    /// tests that need a removal caught mid-way.
    pub fn hold_deletes(&self, on: bool) {
        self.switches(|s| s.holding_deletes = on);
    }

    /// Whether a delete waits now, held by [`SimulatedWatch::hold_deletes`].
    pub fn holding_a_delete(&self) -> bool {
        self.inner.state.lock().unwrap().switches.holding_a_delete
    }

    /// Breaks the connection for a moment at the delete after `deletes`
    /// more deletes (of files or folders): that delete fails with
    /// [`WatchError::Unplugged`] and deletes nothing, and the watch is
    /// there again at the next open.
    pub fn break_the_connection_after_deletes(&self, deletes: u32) {
        self.switches(|s| s.unplug_after_deletes = Some((deletes, true)));
    }

    /// Pulls the cable at the delete after `deletes` more deletes: that
    /// delete fails with [`WatchError::Unplugged`] and deletes nothing.
    pub fn unplug_after_deletes(&self, deletes: u32) {
        self.switches(|s| s.unplug_after_deletes = Some((deletes, false)));
    }

    /// Holds every send before its first byte (or lets them go): a slow
    /// watch that still makes progress, so the no-progress limit does not
    /// apply. A held send still ends when it is stopped or the cable is
    /// pulled. For tests that need a copy caught mid-file.
    pub fn hold_sends(&self, on: bool) {
        self.switches(|s| s.holding_sends = on);
    }

    /// Whether a send under a name deleted before (in any case) is dropped
    /// silently, as the real watch is reported to do. On by default. Never
    /// for a list file (`.m3u`, `.m3u8`): the real watch took a list sent
    /// again under its deleted name at once.
    pub fn drop_reused_names(&self, on: bool) {
        self.switches(|s| s.keep_reused_names = !on);
    }

    /// The next read of a list in the music folder between its first read
    /// after the send and the watch's rewrite breaks off part-way with a
    /// general error, as a read can on the real watch in the two seconds it
    /// takes to rewrite a list. The session goes on, and the read after it
    /// gives the watch's form. Once.
    pub fn break_off_a_read_during_the_rewrite(&self) {
        self.switches(|s| s.break_off_rewrite_read = true);
    }

    /// Puts off the rewrite of every list sent from now on by `reads` more
    /// reads of that list: the first `reads + 1` reads give the bytes as
    /// sent, the next the watch's form. As the real watch can take more than
    /// four seconds to rewrite a list. `0` is the default: rewritten at the
    /// second read. A number beyond the reads a test makes stands for a
    /// watch that does not rewrite at all.
    pub fn put_off_list_rewrites(&self, reads: u32) {
        self.switches(|s| s.list_rewrites_put_off = reads);
    }

    /// Every read of a list file (`.m3u`, `.m3u8`) is refused with a general
    /// error from now on (or is given again): a list that was written but
    /// cannot be checked. Everything else works, and a list sent is still
    /// taken and gives its tracks second handles; since the rewrite counts
    /// reads, it waits until the list can be read again.
    pub fn refuse_to_read_lists(&self, on: bool) {
        self.switches(|s| s.lists_unreadable = on);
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

    /// Whether a session of this program holds the watch now: opened, and
    /// not closed yet.
    pub fn is_held(&self) -> bool {
        let switches = &self.inner.state.lock().unwrap().switches;
        switches.held_by_us == Some(switches.unplugs)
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
        if std::mem::take(&mut switches.refuse_next_open) {
            return Err(WatchError::Refused(Refusal::Other(
                "I/O error: failed to create IOKit PlugInInterface for device".into(),
            )));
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
                let breaking = switches.breaking;
                switches.pull_the_cable();
                if breaking {
                    switches.unplugged = false;
                    switches.unplug_after = switches.more_breaks.pop_front();
                    switches.breaking = switches.unplug_after.is_some();
                }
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
            let object_rel = rel.join(&name);
            let object = Object {
                handle: state.handle_for(&object_rel),
                is_folder,
                size: if is_folder { 0 } else { metadata.len() },
                modified: modified_secs(&metadata),
                tags: if is_folder {
                    ObjectTags::default()
                } else {
                    tags_of(&entry.path())
                },
                name,
            };
            let second = state
                .second_handles
                .get(&object_rel)
                .filter(|&&(_, unplugs)| unplugs == state.switches.unplugs && !is_folder)
                .map(|&(second, _)| Object {
                    handle: Handle(second),
                    ..object.clone()
                });
            objects.push(object);
            objects.extend(second);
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
        // A list sent again under a deleted name was taken at once by the
        // real watch (probe, second round).
        let reused = !state.switches.keep_reused_names
            && !is_list_name(name)
            && state.deleted.contains(&lower(&rel));
        if std::mem::take(&mut state.switches.drop_next_send) || reused {
            let _ = std::fs::remove_file(self.inner.folder.join(&rel));
            return Ok(state.handle_for_nothing());
        }
        if is_list_name(name) && in_music(&rel) {
            let sent = std::fs::read(self.inner.folder.join(&rel)).unwrap_or_default();
            let audio = audio_paths(&self.inner.folder);
            let matcher = Matcher::new(audio.iter().map(String::as_str));
            let (tracks, _) = matcher.content(&slashed(&rel), &sent);
            let plugged_in_as = state.switches.unplugs;
            for track in &tracks {
                let track = PathBuf::from_iter(track.split('/'));
                if state
                    .second_handles
                    .get(&track)
                    .is_some_and(|&(_, unplugs)| unplugs == plugged_in_as)
                {
                    continue;
                }
                let Handle(second) = state.handle_for_nothing();
                state.handles.insert(second, track.clone());
                state.second_handles.insert(track, (second, plugged_in_as));
            }
            let put_off = state.switches.list_rewrites_put_off;
            state.rewrites.insert(
                rel.clone(),
                Rewrite {
                    reads: 0,
                    put_off,
                    watch_form: watch_form(tracks.iter().map(String::as_str)),
                },
            );
        }
        Ok(state.handle_for(&rel))
    }

    fn delete(&mut self, object: Handle, stop: &Stop) -> Result<(), WatchError> {
        self.alive(stop)?;
        let held = |on: bool| self.inner.state.lock().unwrap().switches.holding_a_delete = on;
        while self.inner.state.lock().unwrap().switches.holding_deletes {
            held(true);
            if stop.is_stopped() {
                held(false);
                return Err(WatchError::Stopped);
            }
            if let Err(error) = self.alive(stop) {
                held(false);
                return Err(error);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        held(false);
        let mut state = self.inner.state.lock().unwrap();
        match state.switches.unplug_after_deletes {
            Some((0, breaking)) => {
                state.switches.pull_the_cable();
                state.switches.unplugged = !breaking;
                state.switches.unplug_after_deletes = None;
                return Err(WatchError::Unplugged);
            }
            Some((n, breaking)) => state.switches.unplug_after_deletes = Some((n - 1, breaking)),
            None => {}
        }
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
        if let Some((second, _)) = state.second_handles.remove(&rel) {
            state.handles.remove(&second);
        }
        state.rewrites.remove(&rel);
        state.deleted.insert(lower(&rel));
        Ok(())
    }

    fn read(&mut self, object: Handle, out: &mut dyn Write, stop: &Stop) -> Result<(), WatchError> {
        self.alive(stop)?;
        let path = self.file_path(object)?;
        {
            let mut state = self.inner.state.lock().unwrap();
            let rel = path
                .strip_prefix(&self.inner.folder)
                .unwrap_or(&path)
                .to_path_buf();
            let is_list = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_list_name);
            if is_list && state.switches.lists_unreadable {
                return Err(WatchError::Refused(Refusal::Other("general error".into())));
            }
            let break_off = state.switches.break_off_rewrite_read;
            if let Some(rewrite) = state.rewrites.get_mut(&rel) {
                if rewrite.reads > 0 && break_off {
                    // Part of the bytes, then the watch gives up on the read.
                    state.switches.break_off_rewrite_read = false;
                    let sent = std::fs::read(&path).unwrap_or_default();
                    let _ = out.write_all(&sent[..sent.len() / 2]);
                    return Err(WatchError::Refused(Refusal::Other(
                        "the read broke off".into(),
                    )));
                } else if rewrite.reads > rewrite.put_off {
                    std::fs::write(&path, &rewrite.watch_form)
                        .map_err(|e| WatchError::Refused(Refusal::Other(e.to_string())))?;
                    state.rewrites.remove(&rel);
                } else {
                    rewrite.reads += 1;
                }
            }
        }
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

/// A path relative to the watch's folder, with `/` between folders, as the
/// watch names it from the top.
fn slashed(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether `rel` is in or below the watch's music folder.
fn in_music(rel: &Path) -> bool {
    rel.components()
        .next()
        .is_some_and(|top| top.as_os_str().eq_ignore_ascii_case("music"))
}

/// Every audio file on the watch outside `GARMIN`, by path from the top
/// with `/` between folders, sorted.
fn audio_paths(folder: &Path) -> Vec<String> {
    fn walk(folder: &Path, rel: &Path, found: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(folder.join(rel)) else {
            return;
        };
        for entry in entries.flatten() {
            let rel = rel.join(entry.file_name());
            if entry.path().is_dir() {
                if !slashed(&rel).eq_ignore_ascii_case("GARMIN") {
                    walk(folder, &rel, found);
                }
            } else if crate::library::tags::audio_extension(&rel).is_some() {
                found.push(slashed(&rel));
            }
        }
    }
    let mut found = Vec::new();
    walk(folder, Path::new(""), &mut found);
    found.sort();
    found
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
