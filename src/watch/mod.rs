//! The watch port: the one boundary everything that touches the watch goes
//! through (ADR 001).
//!
//! A [`Watch`] is a way to reach a watch. [`Watch::open`] takes hold of it
//! and gives a [`Session`]; only one program can hold the watch at a time,
//! and dropping the session lets go of it. Objects on the watch (files and
//! folders) have [`Handle`]s that are valid for one session.
//!
//! The port is synchronous: USB calls block, so the app calls it from its own
//! threads, never from the async runtime that serves HTTP. Every operation
//! gives up with [`WatchError::NotAnswering`] when the watch makes no
//! progress for [`Limits::no_progress`], and ends early with
//! [`WatchError::Stopped`] when its [`Stop`] is pulled from another thread.
//!
//! Three things implement the port: [`mtp::MtpWatch`] for the real watch over
//! USB, [`simulated::SimulatedWatch`] for tests and development, and
//! [`NoWatch`] for tests that need no watch.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;

use crate::library::Kind;

pub(crate) mod keeper;
pub mod mtp;
pub mod playlist;
pub mod simulated;

/// A way to reach a watch.
pub trait Watch: Send + Sync + 'static {
    /// Takes hold of the watch. Fails with [`WatchError::NoWatch`] when none
    /// is plugged in, [`WatchError::NotOffering`] when it is plugged in but
    /// does not offer its music storage, and [`WatchError::HeldElsewhere`]
    /// when another program holds it.
    fn open(&self, limits: Limits) -> Result<Box<dyn Session>, WatchError>;

    /// Asks a watch that is plugged in but not offering its music storage to
    /// start again, so that it does. Only ever called because the person
    /// asked for it: on a computer with Garmin's own program a wake could cut
    /// its sync. Gives why when it could not be done: a short reason that
    /// names no device path or serial number. Does nothing by default.
    fn wake(&self) -> Result<(), String> {
        Ok(())
    }

    /// True for a simulated watch, so the app can label it as such.
    fn is_simulated(&self) -> bool {
        false
    }

    /// What the system's own USB listing shows of the watch now, read
    /// without opening anything, for the log. `None` when this watch has
    /// no USB listing to look at (a simulated watch).
    fn on_usb_now(&self) -> Option<OnUsbNow> {
        None
    }
}

/// What the system's USB listing shows of the watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnUsbNow {
    /// No Garmin device on USB.
    Gone,
    /// A Garmin device: the one that offers MTP, else the first.
    Garmin {
        product_id: u16,
        offers_mtp: bool,
        /// Its vendor and product id, product string and interfaces, such
        /// as `091e:50a1 "tactix 8"; interfaces: ff "MTP", 02`. Never its
        /// serial number.
        description: String,
    },
}

impl<W: Watch + ?Sized> Watch for Box<W> {
    fn open(&self, limits: Limits) -> Result<Box<dyn Session>, WatchError> {
        (**self).open(limits)
    }

    fn wake(&self) -> Result<(), String> {
        (**self).wake()
    }

    fn is_simulated(&self) -> bool {
        (**self).is_simulated()
    }

    fn on_usb_now(&self) -> Option<OnUsbNow> {
        (**self).on_usb_now()
    }
}

/// The watch, held by this program.
pub trait Session: Send {
    /// The watch's name as it gives it, such as its model.
    fn name(&self) -> String;

    /// The size of the watch's storage and how much of it is free.
    fn space(&mut self, stop: &Stop) -> Result<Space, WatchError>;

    /// The files and folders directly in `folder` ([`Handle::TOP`] for the
    /// top of the storage).
    fn list(&mut self, folder: Handle, stop: &Stop) -> Result<Vec<Object>, WatchError>;

    /// Makes a folder named `name` in `parent` and gives its handle.
    fn create_folder(
        &mut self,
        parent: Handle,
        name: &str,
        stop: &Stop,
    ) -> Result<Handle, WatchError>;

    /// Sends a new file named `name` into `parent`: `size` bytes, read from
    /// `data`. Nothing is ever overwritten: a name that is already in
    /// `parent` is refused with [`Refusal::AlreadyThere`] and the file there
    /// stays as it was. The watch may answer only long after the last byte.
    /// An `Ok` is the watch's word only: check the file by listing.
    fn send(
        &mut self,
        parent: Handle,
        name: &str,
        size: u64,
        data: &mut dyn Read,
        stop: &Stop,
    ) -> Result<Handle, WatchError>;

    /// Deletes a file, or an empty folder.
    fn delete(&mut self, object: Handle, stop: &Stop) -> Result<(), WatchError>;

    /// Reads a file from the watch into `out`.
    fn read(&mut self, object: Handle, out: &mut dyn Write, stop: &Stop) -> Result<(), WatchError>;
}

/// An object on the watch, valid for one session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Handle(pub u32);

impl Handle {
    /// The top of the watch's storage (MTP's "root", parent `0xFFFFFFFF`).
    pub const TOP: Handle = Handle(0xFFFF_FFFF);
}

/// A file or folder on the watch, as a listing gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Object {
    pub handle: Handle,
    pub name: String,
    pub is_folder: bool,
    /// Bytes; 0 for a folder.
    pub size: u64,
    /// Seconds since the Unix epoch, when the watch gives it.
    pub modified: Option<i64>,
    /// Title, artist and album, when the watch gives them.
    pub tags: ObjectTags,
}

/// The tags the watch may report for an audio file. Each may be missing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ObjectTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
}

/// The watch's storage, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Space {
    pub capacity: u64,
    pub free: u64,
}

impl Space {
    pub fn used(&self) -> u64 {
        self.capacity.saturating_sub(self.free)
    }
}

/// How long the app waits for the watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// An operation that makes no progress for this long is ended (spec W4).
    pub no_progress: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            no_progress: Duration::from_secs(30),
        }
    }
}

/// How the app keeps an eye on the watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatchTiming {
    /// How often the app looks for a watch being plugged in or unplugged.
    /// Spec W3 and W5 ask for 5 s at most.
    pub poll: Duration,
    pub limits: Limits,
    /// How long a watch may be seen not offering its music storage, look
    /// after look, before the app says what to do about it. Until then the
    /// app says calmly that it waits for the watch, so the seconds a watch
    /// takes to offer its storage after it is plugged in show no alarming
    /// message.
    pub not_offering_grace: Duration,
    /// How long after a wake the app says it asked the watch to start
    /// again, unless the watch is in before.
    pub after_wake: Duration,
    /// How the copy reads back a list it sent.
    pub list_check: ListCheck,
    /// How long the app tries to take a held watch again after it was lost
    /// as unplugged, before it shows it as unplugged: the connection at the
    /// plug breaks for a few milliseconds now and then, and the watch is
    /// back at once (decision D-81).
    pub ride_out: Duration,
    /// How long it waits between those tries.
    pub ride_out_step: Duration,
    /// How long a copy the connection broke waits for the watch to be
    /// plugged in again before it ends (decision D-81).
    pub resume_within: Duration,
}

/// How the copy reads back a list it sent (spec PC4). The watch rewrites a
/// list about two seconds after it gets it (once more than four), and a read
/// in that time can give the bytes as sent or break off. So the copy reads it
/// with `pause` between readings until two readings in a row agree and differ
/// from the bytes sent. Readings still as sent settle it only once the list
/// has been read `as_sent_after` times: a watch that does not rewrite. It
/// gives up once `limit` has passed since the send, whatever the readings.
/// Tests set the pause to zero: the simulated watch counts reads, not
/// seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListCheck {
    pub pause: Duration,
    pub limit: Duration,
    pub as_sent_after: u32,
}

impl Default for ListCheck {
    fn default() -> Self {
        ListCheck {
            pause: Duration::from_secs(1),
            limit: Duration::from_secs(20),
            // About five seconds with the pause above.
            as_sent_after: 6,
        }
    }
}

impl Default for WatchTiming {
    fn default() -> Self {
        WatchTiming {
            poll: Duration::from_secs(2),
            limits: Limits::default(),
            // The real watch took 47 s from plugging in to offering MTP.
            not_offering_grace: Duration::from_secs(90),
            after_wake: Duration::from_secs(90),
            list_check: ListCheck::default(),
            // With the poll, a pulled cable still shows within 5 s (spec
            // W5); the breaks measured lasted 4 to 8 ms.
            ride_out: Duration::from_millis(2500),
            ride_out_step: Duration::from_millis(200),
            resume_within: Duration::from_secs(120),
        }
    }
}

/// Ends watch operations early. Clones share the same switch: pulling it on
/// one thread stops the operations given any of the clones.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn new() -> Stop {
        Stop::default()
    }

    /// Asks the operations that use this stop to end as soon as they can.
    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// What can go wrong with the watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchError {
    /// No watch is plugged in: no Garmin device is on USB.
    NoWatch,
    /// A Garmin watch is plugged in but does not offer its music storage
    /// (it shows no MTP interface).
    NotOffering,
    /// Another program holds the watch.
    HeldElsewhere,
    /// The watch went away during the operation.
    Unplugged,
    /// The watch said no.
    Refused(Refusal),
    /// The watch made no progress within the limit.
    NotAnswering,
    /// The operation was stopped by this program.
    Stopped,
}

/// Why the watch said no.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Something with that name is already there; nothing was overwritten.
    AlreadyThere,
    /// Not enough free space.
    Full,
    /// No such object (any more).
    NotFound,
    /// The name cannot be used on the watch.
    BadName,
    /// A folder that is not empty cannot be deleted.
    NotEmpty,
    /// Anything else, as the watch put it.
    Other(String),
}

impl std::fmt::Display for WatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WatchError::NoWatch => write!(f, "No watch is plugged in."),
            WatchError::NotOffering => write!(
                f,
                "A Garmin watch is plugged in but is not offering its music storage."
            ),
            WatchError::HeldElsewhere => write!(f, "Another program holds the watch."),
            WatchError::Unplugged => write!(f, "The watch was unplugged."),
            WatchError::Refused(why) => write!(f, "The watch refused: {why}."),
            WatchError::NotAnswering => write!(f, "The watch stopped answering."),
            WatchError::Stopped => write!(f, "Stopped."),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::AlreadyThere => write!(f, "a file with that name is already there"),
            Refusal::Full => write!(f, "not enough free space"),
            Refusal::NotFound => write!(f, "no such file"),
            Refusal::BadName => write!(f, "the name cannot be used on the watch"),
            Refusal::NotEmpty => write!(f, "the folder is not empty"),
            Refusal::Other(what) => write!(f, "{what}"),
        }
    }
}

impl std::error::Error for WatchError {}

/// An audio file on the watch, in one of the folders for a kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WatchFile {
    pub kind: Kind,
    /// From the top of the watch, with `/` between folders, such as
    /// `Music/Band/Album/01.mp3`.
    pub path: String,
    pub size: u64,
    pub modified: Option<i64>,
    #[serde(flatten)]
    pub tags: ObjectTags,
}

/// The watch's folder for each kind. The watch treats names without regard
/// to case.
fn kind_of_top_folder(name: &str) -> Option<Kind> {
    match name.to_lowercase().as_str() {
        "music" => Some(Kind::Music),
        "podcasts" => Some(Kind::Podcast),
        "audiobooks" => Some(Kind::Audiobook),
        _ => None,
    }
}

/// What a walk of the watch's audio folders found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioFiles {
    /// The audio files, by path.
    pub files: Vec<WatchFile>,
    /// The folders the watch refused to list, by path from the top (such as
    /// `Music/Band`), sorted. What is in them is not in `files`.
    pub unreadable_folders: Vec<String>,
    /// The playlists in or below the music folder, by path.
    pub playlists: Vec<WatchPlaylist>,
}

/// A playlist on the watch: a `.m3u` or `.m3u8` file in or below the watch's
/// music folder, with what it names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WatchPlaylist {
    /// Valid for the session that listed it, for reading the list again
    /// ([`read_playlist`]) or deleting it.
    #[serde(skip)]
    pub handle: Handle,
    /// From the top of the watch, such as `Music/Run.m3u8`.
    pub path: String,
    /// The file name without its ending, such as `Run`.
    pub name: String,
    /// Bytes, as the listing gives them.
    pub size: u64,
    pub modified: Option<i64>,
    #[serde(flatten)]
    pub content: PlaylistContent,
}

/// What a list on the watch names, as read now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PlaylistContent {
    /// False when the list could not be read now: the watch refused it, the
    /// read broke off (as it can while the watch rewrites a list it was just
    /// sent), or it is bigger than [`MAX_PLAYLIST_BYTES`]. Then `tracks`
    /// and `not_found` are empty.
    pub readable: bool,
    /// The audio files the list names, in its order, each by its path as
    /// the listing gives it (such as `Music/Band/Album/01.mp3`). A file named
    /// twice is here twice.
    pub tracks: Vec<String>,
    /// The entries that name no audio file on the watch, as written, in
    /// order. After the watch rewrote a list it has none of those.
    pub not_found: Vec<String>,
}

/// The biggest list that is read: a list of 200 tracks in the watch's own
/// form takes some 20 KiB.
pub const MAX_PLAYLIST_BYTES: u64 = 1024 * 1024;

/// Every audio file in the watch's music, podcast and audiobook folders and
/// the folders below them, by path, and every playlist in or below the music
/// folder with its tracks. Nothing else on the watch is read. A file the
/// watch lists twice in one folder (as it does for a track a list named) is
/// one file, under its first handle. A folder whose listing the watch
/// refuses is skipped and named; a list it will not give now is listed as
/// not readable. When the watch is gone, stops answering or the walk is
/// stopped, the walk ends with that error.
pub fn audio_files(session: &mut dyn Session, stop: &Stop) -> Result<AudioFiles, WatchError> {
    let mut files = Vec::new();
    let mut unreadable_folders = Vec::new();
    let mut lists = Vec::new();
    for top in session.list(Handle::TOP, stop)? {
        let Some(kind) = kind_of_top_folder(&top.name).filter(|_| top.is_folder) else {
            continue;
        };
        let mut folders = vec![(top.handle, top.name)];
        while let Some((folder, path)) = folders.pop() {
            let listed = match session.list(folder, stop) {
                Ok(listed) => listed,
                Err(WatchError::Refused(_)) => {
                    unreadable_folders.push(path);
                    continue;
                }
                Err(error) => return Err(error),
            };
            // After a list named a track, the watch lists that one file a
            // second time under another handle while it stays plugged in
            // (spec PV5): the first handle stands for it.
            let mut seen = std::collections::HashSet::new();
            for object in listed {
                if !seen.insert(object.name.clone()) {
                    continue;
                }
                let object_path = format!("{path}/{}", object.name);
                if object.is_folder {
                    folders.push((object.handle, object_path));
                } else if crate::library::tags::audio_extension(Path::new(&object.name)).is_some() {
                    files.push(WatchFile {
                        kind,
                        path: object_path,
                        size: object.size,
                        modified: object.modified,
                        tags: object.tags,
                    });
                } else if kind == Kind::Music && playlist::is_list_name(&object.name) {
                    lists.push((object, object_path));
                }
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    unreadable_folders.sort();
    lists.sort_by(|a, b| a.1.cmp(&b.1));
    let mut playlists = Vec::new();
    for (object, path) in lists {
        let content = if object.size > MAX_PLAYLIST_BYTES {
            PlaylistContent::default()
        } else {
            read_playlist(session, object.handle, &path, &files, stop)?
        };
        playlists.push(WatchPlaylist {
            handle: object.handle,
            name: playlist::list_name(&object.name),
            path,
            size: object.size,
            modified: object.modified,
            content,
        });
    }
    Ok(AudioFiles {
        files,
        unreadable_folders,
        playlists,
    })
}

/// Reads the list at `handle` (its path from the top is `path`) and matches
/// its entries to `files`, the audio files on the watch. A list the watch
/// will not give now (it refuses, or the read breaks off), or one bigger
/// than [`MAX_PLAYLIST_BYTES`], is not readable; when the watch is gone,
/// stops answering or the read is stopped, that error.
pub fn read_playlist(
    session: &mut dyn Session,
    handle: Handle,
    path: &str,
    files: &[WatchFile],
    stop: &Stop,
) -> Result<PlaylistContent, WatchError> {
    let mut bytes = Capped(Vec::new());
    match session.read(handle, &mut bytes, stop) {
        Ok(()) => {}
        Err(WatchError::Refused(_)) => return Ok(PlaylistContent::default()),
        Err(error) => return Err(error),
    }
    let matcher = playlist::Matcher::new(files.iter().map(|f| f.path.as_str()));
    let (tracks, not_found) = matcher.content(path, &bytes.0);
    Ok(PlaylistContent {
        readable: true,
        tracks,
        not_found,
    })
}

/// Keeps what is written to it, up to [`MAX_PLAYLIST_BYTES`]; more is an
/// error.
struct Capped(Vec<u8>);

impl Write for Capped {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if (self.0.len() + buf.len()) as u64 > MAX_PLAYLIST_BYTES {
            return Err(std::io::Error::other("the list is too big to read"));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Refuses a name that is empty, `.` or `..`, or holds a path separator or
/// a NUL, so a name can never reach outside its folder. Every implementation
/// checks names with this before it touches the watch.
pub(crate) fn check_name(name: &str) -> Result<(), WatchError> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        Err(WatchError::Refused(Refusal::BadName))
    } else {
        Ok(())
    }
}

/// No watch at all: every open says [`WatchError::NoWatch`].
pub struct NoWatch;

impl Watch for NoWatch {
    fn open(&self, _limits: Limits) -> Result<Box<dyn Session>, WatchError> {
        Err(WatchError::NoWatch)
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;

    #[test]
    fn the_waits_outlast_the_time_the_real_watch_took_to_offer_its_storage() {
        // Measured on the real watch from macOS on 2026-12-13: 47 s from
        // plugging in to offering MTP, with nothing pressed. A wake starts
        // that time again, so neither wait may end before it, with room.
        let measured = Duration::from_secs(47);
        let room = Duration::from_secs(30);
        let timing = WatchTiming::default();

        assert!(timing.not_offering_grace >= measured + room);
        assert!(timing.after_wake >= measured + room);
    }

    #[test]
    fn a_pulled_cable_still_shows_as_unplugged_within_five_seconds() {
        // Spec W5: a watch that is unplugged shows so within 5 s. It is
        // noticed at the next look, and then the ride-out runs first.
        let timing = WatchTiming::default();
        assert!(timing.poll + timing.ride_out <= Duration::from_secs(5));
        // Room for the open refused right after a break of a moment.
        assert!(timing.ride_out >= 5 * timing.ride_out_step);
    }
}
