//! What this program keeps besides the library index: the listening state
//! of every episode and book, and the record of what it copied to the watch
//! (spec S1, S2).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::config::LibraryConfig;

/// Bumped when the stored shape changes incompatibly. A file of another
/// version is never overwritten.
const VERSION: u32 = 1;

/// The hidden folder in the first music folder that holds the state file.
/// The scan skips hidden folders, so it never shows up as music.
pub const FOLDER: &str = ".garmin-music-manager";
const FILE: &str = "state.json";

/// The listening state of an episode or book. Music has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Listening {
    /// The default, however old the item is.
    #[default]
    New,
    Started,
    Finished,
}

impl Listening {
    /// The state one click leads to: new, started, finished, new.
    pub fn next(self) -> Listening {
        match self {
            Listening::New => Listening::Started,
            Listening::Started => Listening::Finished,
            Listening::Finished => Listening::New,
        }
    }
}

/// One entry of the copy record: this program copied a library file to
/// the watch. Written by the copy, read by the on-the-watch matching.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copied {
    /// The library file's id, free of where the library is mounted.
    pub library_id: String,
    /// Where it went, from the top of the watch with `/` between folders, as
    /// `/api/watch/files` gives it, such as `Music/Band/Album/01.mp3`.
    pub watch_path: String,
    /// The size of the file on the watch (after converting), in bytes.
    pub size: u64,
    /// When, in seconds since the Unix epoch.
    pub copied_at: i64,
}

/// One list this program wrote onto the watch (spec PC8): only such a list
/// is ever replaced or removed by it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrittenList {
    /// From the top of the watch, such as `Music/Road Trip.m3u8`.
    pub watch_path: String,
    /// The playlist's id, such as `playlist:Road Trip.m3u8`.
    pub playlist_id: String,
    /// When, in seconds since the Unix epoch.
    pub written_at: i64,
}

/// What is kept.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// By library id; items that are new are left out.
    #[serde(default)]
    listening: BTreeMap<String, Listening>,
    /// What this program copied to the watch, oldest first.
    #[serde(default)]
    copied: Vec<Copied>,
    /// Watch paths this program deleted or saw a send under go missing. The
    /// watch may drop a file sent under such a name again, so the copy never
    /// uses them again (compared without regard to case).
    #[serde(default)]
    deleted: Vec<String>,
    /// The send under way. Set before the send starts and cleared when it
    /// ends, so a send cut off by an unplug leaves a trace and its partial
    /// file can be removed when the watch is next seen.
    #[serde(default)]
    sending: Option<Sending>,
    /// The lists this program wrote onto the watch, oldest first. Missing
    /// in a state file written before playlists.
    #[serde(default)]
    lists: Vec<WrittenList>,
}

/// A send under way: where it goes, what it is and how big it is whole.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredSending")]
pub struct Sending {
    /// From the top of the watch, as in [`Copied::watch_path`].
    pub watch_path: String,
    /// The library file being sent. `None` in a state file written before
    /// the id was noted.
    pub library_id: Option<String>,
    /// The size of the whole file, in bytes. `None` in a state file written
    /// before the size was noted.
    pub size: Option<u64>,
    /// Whether it is a list (a playlist's file) rather than audio. The watch
    /// rewrites a list soon after it gets it, so its size on the watch
    /// says nothing about whether it arrived whole.
    pub list: bool,
}

/// A send under way as stored: the full note, or only the watch path, as
/// an older version of this program wrote it.
#[derive(Deserialize)]
#[serde(untagged)]
enum StoredSending {
    Full {
        watch_path: String,
        library_id: Option<String>,
        size: Option<u64>,
        #[serde(default)]
        list: bool,
    },
    PathOnly(String),
}

impl From<StoredSending> for Sending {
    fn from(stored: StoredSending) -> Sending {
        match stored {
            StoredSending::Full {
                watch_path,
                library_id,
                size,
                list,
            } => Sending {
                watch_path,
                library_id,
                size,
                list,
            },
            StoredSending::PathOnly(watch_path) => Sending {
                watch_path,
                library_id: None,
                size: None,
                list: false,
            },
        }
    }
}

/// How a send ended, for [`Store::end_send`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendEnd {
    /// The file is on the watch and checked: it goes into the copy record.
    Copied(Copied),
    /// The file is not on the watch (it went missing, or was removed): its
    /// name is not used again.
    Gone,
    /// Whatever is at the path was left alone: only the note is dropped.
    LeftAlone,
    /// A list arrived: it goes into the record of lists this program
    /// wrote, in place of an entry for the same path.
    ListWritten(WrittenList),
}

impl Kept {
    pub fn listening(&self, id: &str) -> Listening {
        self.listening.get(id).copied().unwrap_or_default()
    }

    pub fn copied(&self) -> &[Copied] {
        &self.copied
    }

    /// Whether this program deleted `watch_path` (or saw it go missing)
    /// before, compared without regard to case.
    pub fn was_deleted(&self, watch_path: &str) -> bool {
        let path = watch_path.to_lowercase();
        self.deleted.iter().any(|d| d.to_lowercase() == path)
    }

    /// The send that was under way and did not end.
    pub fn sending(&self) -> Option<&Sending> {
        self.sending.as_ref()
    }

    /// The lists this program wrote onto the watch.
    pub fn lists(&self) -> &[WrittenList] {
        &self.lists
    }

    /// Whether this program wrote the list at `watch_path`, compared without
    /// regard to case.
    pub fn wrote_list(&self, watch_path: &str) -> bool {
        let path = watch_path.to_lowercase();
        self.lists
            .iter()
            .any(|l| l.watch_path.to_lowercase() == path)
    }

    fn add_list(&mut self, list: &WrittenList) {
        self.remove_list(&list.watch_path);
        self.lists.push(list.clone());
    }

    fn remove_list(&mut self, watch_path: &str) {
        let path = watch_path.to_lowercase();
        self.lists.retain(|l| l.watch_path.to_lowercase() != path);
    }

    fn add_deleted(&mut self, watch_path: &str) {
        if !self.was_deleted(watch_path) {
            self.deleted.push(watch_path.to_string());
        }
    }

    fn set_listening(&mut self, id: &str, state: Listening) {
        if state == Listening::New {
            self.listening.remove(id);
        } else {
            self.listening.insert(id.to_string(), state);
        }
    }
}

/// The file as stored.
#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    #[serde(flatten)]
    kept: Kept,
}

/// Where the kept state is stored. One small interface, so the place can
/// move (onto the watch, once the probe says that is safe).
pub trait StatePlace: Send + Sync {
    /// The stored bytes; `None` when nothing is stored there yet.
    fn read(&self) -> std::io::Result<Option<Vec<u8>>>;
    /// Replaces the stored bytes in one step: a reader sees the old bytes or
    /// the new ones, never a mix.
    fn write(&self, bytes: &[u8]) -> std::io::Result<()>;
    /// Where it is, for the status.
    fn path(&self) -> PathBuf;
}

/// A file, replaced by writing a temp file beside it and renaming it.
pub struct FilePlace {
    path: PathBuf,
    /// Make the folders above the file's folder too. Off for a place in the
    /// library, so an unmounted share never gets a folder made in its place.
    make_parents: bool,
}

impl StatePlace for FilePlace {
    fn read(&self) -> std::io::Result<Option<Vec<u8>>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn write(&self, bytes: &[u8]) -> std::io::Result<()> {
        let folder = self.path.parent().expect("a file in a folder");
        let made = if self.make_parents {
            std::fs::create_dir_all(folder)
        } else {
            std::fs::create_dir(folder)
        };
        match made {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let temp = self
            .path
            .with_extension(format!("json.{}.tmp", std::process::id()));
        let written = (|| {
            let mut file = std::fs::File::create(&temp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temp, &self.path)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        written
    }

    fn path(&self) -> PathBuf {
        self.path.clone()
    }
}

/// The library folder's part above its first `*`: the folder a pattern
/// stands in.
fn fixed_part(folder: &Path) -> PathBuf {
    let mut fixed = PathBuf::new();
    for component in folder.components() {
        if let Component::Normal(name) = component
            && name.to_string_lossy().contains('*')
        {
            break;
        }
        fixed.push(component);
    }
    fixed
}

/// A place with whether it is the one in the library.
struct Place {
    place: Box<dyn StatePlace>,
    in_library: bool,
}

/// The places, in order of preference, and which one is in use.
struct Places {
    places: Vec<Place>,
    current: usize,
    /// Why the place in use is not the library, for the status.
    note: Option<String>,
}

impl Places {
    fn read(&self, at: usize) -> Result<Option<Kept>, String> {
        let place = &self.places[at].place;
        let bytes = place.read().map_err(|e| e.to_string())?;
        let Some(bytes) = bytes else {
            return Ok(None);
        };
        match serde_json::from_slice::<Stored>(&bytes) {
            Ok(stored) if stored.version == VERSION => Ok(Some(stored.kept)),
            Ok(stored) => Err(format!(
                "{} was written by another version of this program (version {})",
                place.path().display(),
                stored.version
            )),
            Err(e) => Err(format!("{} cannot be read: {e}", place.path().display())),
        }
    }

    /// Moves on to the next place, if there is one, because of `why`.
    fn fall_back(&mut self, why: &str) -> bool {
        if self.current + 1 >= self.places.len() {
            return false;
        }
        self.current += 1;
        let path = self.places[self.current].place.path();
        self.note = Some(format!(
            "The state file cannot be kept in the library ({why}), so the listening state \
             and the copy record are kept in {}, on this computer only.",
            path.display()
        ));
        crate::log::stderr_line(&format!(
            "gmm: {}",
            self.note.as_deref().unwrap_or_default()
        ));
        true
    }
}

/// Where the kept state is, for the status.
#[derive(Clone, Debug, Serialize)]
pub struct WhereKept {
    /// `None` when there is no place at all: then it lasts until the program
    /// ends.
    pub path: Option<PathBuf>,
    pub in_library: bool,
    pub note: Option<String>,
}

/// The kept state, shared by the HTTP handlers. Reads come from memory;
/// changes read the stored file again, apply the change and write it back,
/// so changes made from another computer in between are kept.
pub struct Store {
    memory: Mutex<Arc<Kept>>,
    places: Mutex<Places>,
}

impl Store {
    /// The store for a library: the state file in a hidden folder of the
    /// first music folder, else in `config_folder` (the user's config
    /// folder). Reads it in the background, since the library may be on a
    /// slow share.
    pub fn open(library: &LibraryConfig, config_folder: Option<&Path>) -> Arc<Store> {
        let mut places = Vec::new();
        if let Some(music) = library.music.first() {
            places.push(Place {
                place: Box::new(FilePlace {
                    path: fixed_part(music).join(FOLDER).join(FILE),
                    make_parents: false,
                }),
                in_library: true,
            });
        }
        if let Some(folder) = config_folder {
            places.push(Place {
                place: Box::new(FilePlace {
                    path: folder.join(FILE),
                    make_parents: true,
                }),
                in_library: false,
            });
        }
        let note = match (library.music.is_empty(), places.is_empty()) {
            (_, true) => Some(
                "There is no place to keep the listening state and the copy record, so they \
                 last until the program ends. Name a music folder in the dotfile."
                    .to_string(),
            ),
            (true, false) => Some(format!(
                "There is no music folder in the dotfile, so the listening state and the copy \
                 record are kept in {}, on this computer only.",
                places[0].place.path().display()
            )),
            (false, false) => None,
        };
        let store = Arc::new(Store {
            memory: Mutex::new(Arc::new(Kept::default())),
            places: Mutex::new(Places {
                places,
                current: 0,
                note,
            }),
        });
        let loading = store.clone();
        std::thread::Builder::new()
            .name("state loader".to_string())
            .spawn(move || loading.load())
            .expect("can start the state loader thread");
        store
    }

    /// Reads the first place that holds a state file. A library that could
    /// not be written last time left the state in the config folder: it is
    /// picked up from there.
    fn load(&self) {
        let mut places = self.places.lock().unwrap();
        let mut first_usable = None;
        let mut why_not = String::new();
        for at in 0..places.places.len() {
            match places.read(at) {
                Ok(Some(kept)) => {
                    *self.memory.lock().unwrap() = Arc::new(kept);
                    if at > 0 && places.places[0].in_library {
                        places.current = at - 1;
                        places.fall_back("it was not writable before");
                    }
                    return;
                }
                Ok(None) => {
                    first_usable.get_or_insert(at);
                }
                Err(why) => {
                    if why_not.is_empty() {
                        why_not = why;
                    }
                }
            }
        }
        if let Some(at) = first_usable
            && at > 0
        {
            places.current = at - 1;
            places.fall_back(&why_not);
        }
    }

    /// Where the state is kept.
    pub fn where_kept(&self) -> WhereKept {
        let places = self.places.lock().unwrap();
        let place = places.places.get(places.current);
        WhereKept {
            path: place.map(|p| p.place.path()),
            in_library: place.is_some_and(|p| p.in_library),
            note: places.note.clone(),
        }
    }

    /// What is kept now. Never touches the file system.
    pub fn kept(&self) -> Arc<Kept> {
        self.memory.lock().unwrap().clone()
    }

    /// Applies `change` to what is stored now and stores the result. When
    /// the place cannot be read or written, moves on to the next place,
    /// starting from what this program last saw.
    fn change(&self, mut change: impl FnMut(&mut Kept)) -> std::io::Result<Arc<Kept>> {
        let mut places = self.places.lock().unwrap();
        let mut from_memory = places.places.is_empty();
        loop {
            let at = places.current;
            let base = if from_memory {
                Ok(Some((**self.memory.lock().unwrap()).clone()))
            } else {
                places.read(at)
            };
            let mut kept = match base {
                Ok(kept) => kept.unwrap_or_default(),
                Err(why) => {
                    if places.fall_back(&why) {
                        from_memory = true;
                        continue;
                    }
                    return Err(std::io::Error::other(why));
                }
            };
            change(&mut kept);
            if let Some(place) = places.places.get(at) {
                let stored = Stored {
                    version: VERSION,
                    kept: kept.clone(),
                };
                let bytes = serde_json::to_vec_pretty(&stored).expect("serialisable");
                if let Err(error) = place.place.write(&bytes) {
                    if places.fall_back(&error.to_string()) {
                        from_memory = true;
                        continue;
                    }
                    return Err(error);
                }
            }
            let kept = Arc::new(kept);
            *self.memory.lock().unwrap() = kept.clone();
            return Ok(kept);
        }
    }

    /// Sets one listening state for every item in `ids`.
    pub fn set(&self, ids: &[String], state: Listening) -> std::io::Result<()> {
        self.change(|kept| {
            for id in ids {
                kept.set_listening(id, state);
            }
        })?;
        Ok(())
    }

    /// Adds to the copy record. An entry for a library file and watch path
    /// already in the record replaces it. The copy calls this after it has
    /// checked each file on the watch.
    pub fn add_copied(&self, entries: &[Copied]) -> std::io::Result<()> {
        self.change(|kept| {
            for entry in entries {
                kept.copied.retain(|c| {
                    c.library_id != entry.library_id || c.watch_path != entry.watch_path
                });
                kept.copied.push(entry.clone());
            }
        })?;
        Ok(())
    }

    /// The send that was under way and did not end, as stored now: read
    /// from the state file, so it is right even before the store has loaded.
    pub fn sending_now(&self) -> Option<Sending> {
        let places = self.places.lock().unwrap();
        if !places.places.is_empty()
            && let Ok(Some(kept)) = places.read(places.current)
        {
            return kept.sending;
        }
        self.memory.lock().unwrap().sending.clone()
    }

    /// Notes that a send starts, before the first byte goes.
    pub fn begin_send(&self, sending: &Sending) -> std::io::Result<()> {
        self.change(|kept| kept.sending = Some(sending.clone()))?;
        Ok(())
    }

    /// Notes how the send to `watch_path` ended: into the copy record, or
    /// among the names never used again. Clears the send under way.
    pub fn end_send(&self, watch_path: &str, end: SendEnd) -> std::io::Result<()> {
        self.change(|kept| {
            if kept
                .sending
                .as_ref()
                .is_some_and(|s| s.watch_path == watch_path)
            {
                kept.sending = None;
            }
            match &end {
                SendEnd::Copied(entry) => {
                    kept.copied.retain(|c| {
                        c.library_id != entry.library_id || c.watch_path != entry.watch_path
                    });
                    kept.copied.push(entry.clone());
                }
                SendEnd::Gone => kept.add_deleted(watch_path),
                SendEnd::LeftAlone => {}
                SendEnd::ListWritten(list) => kept.add_list(list),
            }
        })?;
        Ok(())
    }

    /// Adds a list to the record of lists this program wrote, in place of
    /// an entry for the same path: one found on the watch with exactly a
    /// playlist's tracks (spec PC8).
    pub fn add_list(&self, list: &WrittenList) -> std::io::Result<()> {
        self.change(|kept| kept.add_list(list))?;
        Ok(())
    }

    /// Drops the list at `watch_path` from the record, once this program
    /// deleted it from the watch.
    pub fn remove_list(&self, watch_path: &str) -> std::io::Result<()> {
        self.change(|kept| kept.remove_list(watch_path))?;
        Ok(())
    }

    /// Adds `watch_path` to the names never used again on the watch. The
    /// removal calls this before it deletes the file there, so a name stays
    /// unused even when the program ends in the middle of a removal.
    pub fn add_deleted(&self, watch_path: &str) -> std::io::Result<()> {
        self.change(|kept| kept.add_deleted(watch_path))?;
        Ok(())
    }

    /// Drops from the copy record every entry for `watch_path` (compared
    /// without regard to case), once the file there is removed.
    pub fn remove_copied(&self, watch_path: &str) -> std::io::Result<()> {
        let path = watch_path.to_lowercase();
        self.change(|kept| kept.copied.retain(|c| c.watch_path.to_lowercase() != path))?;
        Ok(())
    }

    /// Steps one episode or book to its next listening state, and gives it.
    pub fn step(&self, id: &str) -> std::io::Result<Listening> {
        let mut next = Listening::New;
        self.change(|kept| {
            next = kept.listening(id).next();
            kept.set_listening(id, next);
        })?;
        Ok(next)
    }
}
