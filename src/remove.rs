//! The removal (spec slice 03): picks in, a plan and then a result out.
//!
//! [`plan`] says what a removal of the picks would take off the watch, and
//! never touches the watch. [`run`] looks at the watch afresh, plans again,
//! and removes only when that plan is the one the owner confirmed (its
//! [`Plan::key`]): first the lists this program wrote that name a file about
//! to go are written again without it, then the files go, each checked by
//! listing its folder, then the folders they left empty.
//!
//! The only things ever deleted on the watch: what the app's own listing of
//! the music folders shows as an audio file or a list, and folders below
//! Music, Podcasts and Audiobooks that the removal left empty (spec RM3). A
//! pick that names anything else refuses the whole plan.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use serde::Serialize;

use crate::copy::{
    ListEnd, ListToWrite, RunState, WatchNow, count_text, find, look, on_watch_size, reason,
    resolve, size_text, write_list,
};
use crate::library::{Entry, Kind, Library};
use crate::on_watch::{Matches, PlaylistState, playlist_state};
use crate::store::{Kept, Store};
use crate::watch::playlist::is_list_name;
use crate::watch::{Handle, ListCheck, Object, Refusal, Session, Stop, WatchError};

/// What the owner ticked for removal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picks {
    /// Library ids, as the copy takes them, also of playlists
    /// (`playlist:…`).
    pub ids: Vec<String>,
    /// Paths on the watch ticked in the watch pane: files that are not in
    /// the library, and lists.
    pub watch_paths: Vec<String>,
    /// The tick of "The watch holds the only copy" (spec RP2).
    pub only_copies: bool,
}

/// A file on the watch that a removal takes off.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlannedFile {
    /// From the top of the watch, such as `Music/Band/Album/01.mp3`.
    pub watch_path: String,
    /// Bytes, as the listing gives them.
    pub size: u64,
}

/// One pick with its files on the watch: what the library ticked, a file
/// or list ticked in the watch pane, or a watch folder ticked whole there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlannedItem {
    /// The library id; for a pick in the watch pane the watch path of the
    /// file or list, or of the watch folder, such as `Music/Band/Album`.
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub files: Vec<PlannedFile>,
}

/// What the watch holds as the only copy (spec RP2): files not in the
/// library, and lists this program did not write that are no library
/// playlist.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OnlyCopies {
    /// The ticks in the watch pane for such things, in the order picked,
    /// the files of a watch folder ticked whole as one item.
    pub items: Vec<PlannedItem>,
    /// Whether they go: the tick of "The watch holds the only copy". Off,
    /// they stay, and they are not counted in the plan's files and bytes.
    pub go: bool,
}

/// What a removal does with a list on the watch that names a file about
/// to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListAction {
    /// This program wrote it: it is written again without those tracks,
    /// before they go.
    WriteAgain,
    /// This program wrote it, and no track would be left: it is taken off.
    TakeOff,
    /// It came from elsewhere: it is left as it is.
    LeaveAsItIs,
    /// This program wrote it, and it cannot be read now: whether it names
    /// a file about to go is not known. It is left as it is.
    NotRead,
}

/// A list on the watch that names a file about to go (spec RP3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlannedList {
    pub watch_path: String,
    /// The list's name: its file name without the ending.
    pub name: String,
    pub action: ListAction,
    /// How many of the files about to go it names.
    pub names: usize,
    /// One line for the UI, such as `Will be written again without 2
    /// tracks.`
    pub line: String,
    /// Bytes, as the listing gives them.
    #[serde(skip)]
    size: u64,
    /// The tracks it names that stay, in its order, as watch paths: what
    /// it is written again with.
    #[serde(skip)]
    keep: Vec<String>,
    /// The files about to go that it names, as watch paths: they stay when
    /// it cannot be written again.
    #[serde(skip)]
    named: Vec<String>,
}

/// What a removal of the picks would do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Plan {
    /// The picks that have files on the watch, in the order picked; what
    /// the watch holds as the only copy is apart, in `only_copies`.
    pub items: Vec<PlannedItem>,
    pub only_copies: OnlyCopies,
    /// The lists on the watch that name a file about to go and do not go
    /// themselves, and what happens to each (spec RP3), by path.
    pub lists: Vec<PlannedList>,
    /// Files that go: audio files and lists, the lists taken off included.
    pub files: usize,
    /// Bytes that come free: each file rounded up to
    /// [`crate::copy::WATCH_STEP`], as the watch takes it.
    pub bytes: u64,
    /// Free space on the watch now.
    pub free: u64,
    /// Free space after the removal.
    pub free_after: u64,
    /// Stands for exactly what would be removed, written again and taken
    /// off: the same for the same picks against the same watch.
    pub key: String,
    /// One line for the UI: what Remove does.
    pub message: String,
}

/// Why there is no plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    /// No pick unit, library file or playlist has this id.
    Unknown(String),
    /// A ticked watch path that is not an audio file or a list in the
    /// watch's music folders (spec RM3).
    NotRemovable(String),
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanError::Unknown(id) => write!(f, "Nothing with id {id} in the library."),
            PlanError::NotRemovable(path) => write!(
                f,
                "Only audio files and playlists in the watch's music folders can be removed, \
                 and {path:?} is not one. Nothing was removed."
            ),
        }
    }
}

impl std::error::Error for PlanError {}

/// Plans a removal of `picks` from the watch as it is `now`. `kept` holds
/// the copy record and the record of lists this program wrote.
///
/// The page ticks a watch folder file by file. When every file the listing
/// holds in a watch folder is ticked (at least 2), they are planned as one
/// item named like its row in the watch pane, one in each part: in the
/// library, and the watch's only copy. Files, bytes and key are those of the
/// files, however they are folded.
pub fn plan(
    library: &Library,
    picks: &Picks,
    now: &WatchNow,
    kept: &Kept,
) -> Result<Plan, PlanError> {
    if let Some(path) = picks.watch_paths.iter().find(|p| !removable_path(p)) {
        return Err(PlanError::NotRemovable(path.clone()));
    }
    // The tracks of every library playlist are in the library, also those
    // outside the music folders (spec 02 PV6), picked or not.
    let playlist_tracks = library
        .playlists()
        .iter()
        .flat_map(|p| &p.entries)
        .filter_map(|entry| match entry {
            Entry::Track(file) => Some(file),
            _ => None,
        });
    let matches = Matches::of(
        library.files().chain(playlist_tracks),
        &now.files,
        kept.copied(),
    );
    let sizes: std::collections::HashMap<&str, u64> = now
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.size))
        .collect();
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for id in &picks.ids {
        if let Some(playlist) = library.playlist(id) {
            // The list that counts as the playlist on the watch (spec PC8),
            // whoever wrote it: the library holds the playlist.
            let path = match playlist_state(playlist, &now.playlists, kept, &matches) {
                PlaylistState::OnWatch(path) | PlaylistState::Changed(path) => path,
                PlaylistState::NotOnWatch | PlaylistState::NameTaken(_) => continue,
            };
            let Some(list) = now.playlists.iter().find(|l| l.path == path) else {
                continue;
            };
            if seen.insert(list.path.to_lowercase()) {
                items.push(PlannedItem {
                    id: id.clone(),
                    kind: Kind::Music,
                    name: playlist.name.clone(),
                    files: vec![PlannedFile {
                        watch_path: list.path.clone(),
                        size: list.size,
                    }],
                });
            }
            continue;
        }
        let resolved = resolve(library, id).map_err(|_| PlanError::Unknown(id.clone()))?;
        let files: Vec<PlannedFile> = resolved
            .files
            .iter()
            .flat_map(|(file, _)| matches.watch_paths(&file.id))
            .filter(|path| seen.insert(path.to_lowercase()))
            .map(|path| PlannedFile {
                watch_path: path.clone(),
                size: sizes.get(path.as_str()).copied().unwrap_or(0),
            })
            .collect();
        if !files.is_empty() {
            items.push(PlannedItem {
                id: id.clone(),
                kind: resolved.kind,
                name: resolved.name,
                files,
            });
        }
    }
    let mut only_copies = OnlyCopies {
        items: Vec::new(),
        go: picks.only_copies,
    };
    let from_pane = items.len();
    for wanted in &picks.watch_paths {
        if let Some(list) = now
            .playlists
            .iter()
            .find(|l| l.path.eq_ignore_ascii_case(wanted))
        {
            if !seen.insert(list.path.to_lowercase()) {
                continue;
            }
            let item = PlannedItem {
                id: list.path.clone(),
                kind: Kind::Music,
                name: list.name.clone(),
                files: vec![PlannedFile {
                    watch_path: list.path.clone(),
                    size: list.size,
                }],
            };
            if kept.wrote_list(&list.path) || is_library_playlist(library, now, kept, &list.path) {
                items.push(item);
            } else {
                only_copies.items.push(item);
            }
            continue;
        }
        let Some(file) = now
            .files
            .iter()
            .find(|f| f.path.eq_ignore_ascii_case(wanted))
        else {
            continue;
        };
        if !seen.insert(file.path.to_lowercase()) {
            continue;
        }
        let item = PlannedItem {
            id: file.path.clone(),
            kind: file.kind,
            name: file_name(&file.path).to_string(),
            files: vec![PlannedFile {
                watch_path: file.path.clone(),
                size: file.size,
            }],
        };
        if matches.in_library(&file.path) {
            items.push(item);
        } else {
            only_copies.items.push(item);
        }
    }
    let items = fold_watch_folders(items, from_pane, now, &picks.watch_paths);
    only_copies.items = fold_watch_folders(
        std::mem::take(&mut only_copies.items),
        0,
        now,
        &picks.watch_paths,
    );
    let going_only_copies = if only_copies.go {
        only_copies.items.as_slice()
    } else {
        &[]
    };
    let all = || items.iter().chain(going_only_copies).flat_map(|i| &i.files);
    let lists = touched_lists(
        now,
        kept,
        &all().map(|f| f.watch_path.as_str()).collect::<Vec<_>>(),
    );
    let taken_off = || lists.iter().filter(|l| l.action == ListAction::TakeOff);
    let files = all().count() + taken_off().count();
    let bytes = all()
        .map(|f| f.size)
        .chain(taken_off().map(|l| l.size))
        .map(on_watch_size)
        .sum::<u64>();
    let free = now.space.free;
    let key = key_of(
        all()
            .map(|f| {
                // A list's size changes when the watch rewrites it in its own
                // form, seconds after it got it: that is the same list.
                if is_list_name(&f.watch_path) {
                    format!("remove\t{}", f.watch_path)
                } else {
                    format!("remove\t{}\t{}", f.watch_path, f.size)
                }
            })
            .chain(lists.iter().filter_map(|l| match l.action {
                ListAction::WriteAgain => Some(format!(
                    "write again\t{}\t{}",
                    l.watch_path,
                    l.keep.join("\t")
                )),
                ListAction::TakeOff => Some(format!("take off\t{}", l.watch_path)),
                ListAction::LeaveAsItIs | ListAction::NotRead => None,
            })),
    );
    let message = if files == 0 {
        "Nothing to remove: nothing picked is on the watch.".to_string()
    } else {
        format!(
            "{} to remove. {} comes free.",
            count_text(files, "file", "files"),
            size_text(bytes)
        )
    };
    Ok(Plan {
        files,
        bytes,
        free,
        free_after: free.saturating_add(bytes),
        key,
        message,
        items,
        only_copies,
        lists,
    })
}

/// What the plan and the result say of a list this program wrote that
/// cannot be read now.
const NOT_READ: &str = "This playlist could not be read, so the app cannot tell whether it \
                        names any of these. It is left as it is.";

/// The lists on the watch, other than those at `going`, that name a file
/// at `going` (spec RP3), by path. A list this program wrote is written
/// again without those files, or taken off when none of its tracks would be
/// left; a list from elsewhere is left as it is. A list that cannot be read
/// now names nothing that is known.
fn touched_lists(now: &WatchNow, kept: &Kept, going: &[&str]) -> Vec<PlannedList> {
    let going: HashSet<String> = going.iter().map(|p| p.to_lowercase()).collect();
    let mut lists = Vec::new();
    for list in &now.playlists {
        if going.contains(&list.path.to_lowercase()) {
            continue;
        }
        if !list.content.readable {
            if kept.wrote_list(&list.path) && !going.is_empty() {
                lists.push(PlannedList {
                    watch_path: list.path.clone(),
                    name: list.name.clone(),
                    action: ListAction::NotRead,
                    names: 0,
                    line: NOT_READ.to_string(),
                    size: list.size,
                    keep: Vec::new(),
                    named: Vec::new(),
                });
            }
            continue;
        }
        let (named, keep): (Vec<&String>, Vec<&String>) = list
            .content
            .tracks
            .iter()
            .partition(|t| going.contains(&t.to_lowercase()));
        let names = named
            .iter()
            .map(|t| t.to_lowercase())
            .collect::<HashSet<_>>()
            .len();
        if names == 0 {
            continue;
        }
        let (action, line) = if !kept.wrote_list(&list.path) {
            (
                ListAction::LeaveAsItIs,
                format!("Names {names} of these and is left as it is."),
            )
        } else if keep.is_empty() {
            (
                ListAction::TakeOff,
                "Will be taken off: no track left.".to_string(),
            )
        } else {
            (
                ListAction::WriteAgain,
                format!(
                    "Will be written again without {}.",
                    count_text(names, "track", "tracks")
                ),
            )
        };
        lists.push(PlannedList {
            watch_path: list.path.clone(),
            name: list.name.clone(),
            action,
            names,
            line,
            size: list.size,
            keep: keep.into_iter().cloned().collect(),
            named: named.into_iter().cloned().collect(),
        });
    }
    lists
}

/// Whether the list at `path` counts as a library playlist on the watch:
/// it names the same tracks in the same order (spec PC8).
fn is_library_playlist(library: &Library, now: &WatchNow, kept: &Kept, path: &str) -> bool {
    let tracks = library
        .playlists()
        .iter()
        .flat_map(|p| &p.entries)
        .filter_map(|entry| match entry {
            Entry::Track(file) => Some(file),
            _ => None,
        });
    let matches = Matches::of(library.files().chain(tracks), &now.files, kept.copied());
    library.playlists().iter().any(|playlist| {
        playlist_state(playlist, &now.playlists, kept, &matches)
            == PlaylistState::OnWatch(path.to_string())
    })
}

/// A key for a removal from one line per thing it does: the same lines in
/// any order give the same key. Two 64-bit FNV-1a hashes over the sorted
/// lines, with different starts.
fn key_of(lines: impl Iterator<Item = String>) -> String {
    let mut lines: Vec<String> = lines.collect();
    lines.sort();
    let text = lines.join("\n");
    let fnv = |start: u64| {
        text.bytes().fold(start, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    };
    format!(
        "{:016x}{:016x}",
        fnv(0xcbf2_9ce4_8422_2325),
        fnv(0x6c62_272e_07bb_0142)
    )
}

/// Why something was not removed that is not an audio file or a list in
/// the watch's music folders.
const NOT_REMOVABLE: &str =
    "only audio files and playlists in the watch's music folders are removed";

/// The watch's folders for the kinds, in lower case: nothing above or
/// beside them is ever removed (spec RM3).
const KIND_FOLDERS: [&str; 3] = ["music", "podcasts", "audiobooks"];

/// Whether `path` (from the top of the watch) can name something a removal
/// takes off: an audio file in or below one of the watch's music folders,
/// or a list in or below its music folder. Only by its form: whether it is
/// there is up to the listing.
fn removable_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    let well_formed = parts.len() >= 2 && parts.iter().all(|p| !matches!(*p, "" | "." | ".."));
    let top = parts[0].to_lowercase();
    let name = parts[parts.len() - 1];
    well_formed
        && KIND_FOLDERS.contains(&top.as_str())
        && (crate::library::tags::audio_extension(std::path::Path::new(name)).is_some()
            || (top == "music" && is_list_name(name)))
}

/// The watch folder of the file at `path`: the folder it lies in directly,
/// when that is below one of the kind folders (`Music/Band/Album`,
/// `Podcasts/Show`, `Audiobooks/Book`). None for a file directly in
/// `Music`, `Podcasts` or `Audiobooks`. The same rule makes the rows of the
/// watch pane (`watchRows` in `ui/app.js`): a change to one is made to both.
fn watch_folder(path: &str) -> Option<&str> {
    path.rsplit_once('/')
        .map(|(folder, _)| folder)
        .filter(|folder| folder.contains('/'))
}

/// `items` with the audio files ticked in the watch pane, those from `from`
/// on, folded per watch folder ticked whole: a watch folder where the
/// listing holds at least 2 files, all of them among `ticked`. The files of
/// such a folder become one item that stands where the first of them stood,
/// when at least 2 of them are in `items`; a single one keeps its own item.
/// Lists stay items of their own.
fn fold_watch_folders(
    items: Vec<PlannedItem>,
    from: usize,
    now: &WatchNow,
    ticked: &[String],
) -> Vec<PlannedItem> {
    let ticked: HashSet<String> = ticked.iter().map(|p| p.to_lowercase()).collect();
    // Per watch folder in lower case: how many files the listing holds
    // there, and whether every one of them is ticked.
    let mut listed: HashMap<String, (usize, bool)> = HashMap::new();
    for file in &now.files {
        if let Some(folder) = watch_folder(&file.path) {
            let seen = listed.entry(folder.to_lowercase()).or_insert((0, true));
            seen.0 += 1;
            seen.1 &= ticked.contains(&file.path.to_lowercase());
        }
    }
    // The watch folder ticked whole that the item at `at` can fold into.
    let folder_of = |at: usize, item: &PlannedItem| {
        let path = &item.files[0].watch_path;
        let folder = watch_folder(path)?;
        let whole = listed
            .get(&folder.to_lowercase())
            .is_some_and(|&(files, all)| files >= 2 && all);
        (at >= from && item.files.len() == 1 && !is_list_name(path) && whole)
            .then(|| folder.to_string())
    };
    let mut here: HashMap<String, usize> = HashMap::new();
    for (at, item) in items.iter().enumerate() {
        if let Some(folder) = folder_of(at, item) {
            *here.entry(folder.to_lowercase()).or_default() += 1;
        }
    }
    let mut folded: Vec<PlannedItem> = Vec::new();
    let mut folded_at: HashMap<String, usize> = HashMap::new();
    for (at, item) in items.into_iter().enumerate() {
        let Some(folder) = folder_of(at, &item).filter(|f| here[&f.to_lowercase()] >= 2) else {
            folded.push(item);
            continue;
        };
        if let Some(&first) = folded_at.get(&folder.to_lowercase()) {
            folded[first].files.extend(item.files);
            continue;
        }
        folded_at.insert(folder.to_lowercase(), folded.len());
        folded.push(PlannedItem {
            name: folder_name(now, &folder),
            id: folder,
            kind: item.kind,
            files: item.files,
        });
    }
    folded
}

/// The name of the watch folder `folder`, as its row in the watch pane
/// gives it (`watchGroupRow` in `ui/app.js`): the album that all the files
/// the listing holds there agree on, else the folder's last part.
fn folder_name(now: &WatchNow, folder: &str) -> String {
    let mut albums = now
        .files
        .iter()
        .filter(|f| watch_folder(&f.path).is_some_and(|w| w.eq_ignore_ascii_case(folder)))
        .map(|f| f.tags.album.as_deref().unwrap_or_default());
    let first = albums.next().unwrap_or_default();
    if !first.is_empty() && albums.all(|a| a == first) {
        first.to_string()
    } else {
        file_name(folder).to_string()
    }
}

/// The last part of a watch path.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Where a file is in a removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Waiting,
    /// Deleted, and a listing after the delete no longer shows it.
    Removed,
    /// Not on the watch when the removal got to it: counts as removed.
    AlreadyGone,
    /// Still on the watch: the watch refused, or still lists it. `why`
    /// says why.
    Refused,
    /// Left on the watch as it was: the removal stopped or was cancelled
    /// before it, or a list naming it could not be written again.
    Left,
}

/// One file in a removal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileReport {
    pub watch_path: String,
    pub size: u64,
    pub step: Step,
    pub why: Option<String>,
}

/// One pick in a removal, with its files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ItemReport {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// Whether the watch held the only copy (spec RP2).
    pub only_copy: bool,
    /// Follows from the steps of its files.
    pub step: Step,
    /// The reason of its first file in that step.
    pub why: Option<String>,
    pub files: Vec<FileReport>,
}

/// Where a list that names a file about to go is in a removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListStep {
    Waiting,
    /// Written again without the files that go, before they went.
    WrittenAgain,
    /// Taken off: none of its tracks was left.
    TakenOff,
    /// Could not be written again or taken off: the files it names stay.
    /// `why` says why.
    NotWritten,
    /// Left as it is: it came from elsewhere, or the removal ended before
    /// it.
    LeftAsItIs,
}

/// A list on the watch that names a file about to go, in a removal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ListReport {
    pub watch_path: String,
    pub name: String,
    pub action: ListAction,
    /// How many of the files about to go it names.
    pub names: usize,
    pub step: ListStep,
    pub why: Option<String>,
    /// One line, such as `Written again without 2 tracks.`
    pub line: String,
    #[serde(skip)]
    size: u64,
    /// Whether a list that could not be written again is no longer on the
    /// watch: the old one was deleted before the new one failed to arrive.
    #[serde(skip)]
    gone: bool,
}

/// Files to remove and done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub files: usize,
    /// Removed or already gone.
    pub removed: usize,
    /// Bytes that come free, each file rounded up to [`WATCH_STEP`].
    pub bytes: u64,
    /// Of those, the bytes of the files removed so far.
    pub bytes_done: u64,
}

/// A removal as the UI shows it: one polled response draws the tray.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub state: RunState,
    pub items: Vec<ItemReport>,
    /// The lists on the watch that name a file about to go (spec RP3), as
    /// in the plan.
    pub lists: Vec<ListReport>,
    pub totals: Totals,
    /// The folders the removal left empty and removed (spec RR4).
    pub folders: Vec<String>,
    /// The watch's free space as read again after the removal.
    pub free: Option<u64>,
    /// One line: `12 of 12 removed. 1.2 GB free now.`, or why nothing was
    /// removed.
    pub line: String,
    /// Why the removal stopped part-way or did not start.
    pub reason: Option<String>,
    /// Why it stopped part-way, in words for the line.
    #[serde(skip)]
    stopped_by: Option<String>,
}

/// A removal's progress, shared between the run and whoever shows it.
/// Clones share the same progress.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    report: Arc<Mutex<Report>>,
    cancelled: Stop,
    /// Stops what the removal asks of the watch at once.
    halted: Stop,
}

impl Progress {
    pub fn new() -> Progress {
        Progress::default()
    }

    /// The removal as it is now.
    pub fn report(&self) -> Report {
        self.report.lock().unwrap().clone()
    }

    /// The progress of a removal of `plan` that waits to start: running,
    /// with every file and list waiting.
    pub fn waiting(plan: &Plan) -> Progress {
        let progress = Progress::default();
        progress.update(|r| start(r, plan));
        progress
    }

    /// Ends the removal before it started, refused for `why`.
    pub fn refuse(&self, why: String) {
        self.update(|r| refuse(r, why));
    }

    /// Asks the removal to stop after the file it is on (spec RR8).
    pub fn cancel(&self) {
        self.cancelled.stop();
    }

    /// Stops the removal at once, the way an unplug would: what was
    /// removed stays removed, the rest stays on the watch.
    pub fn halt(&self) {
        self.cancelled.stop();
        self.halted.stop();
    }

    fn update(&self, change: impl FnOnce(&mut Report)) {
        let mut report = self.report.lock().unwrap();
        change(&mut report);
        settle(&mut report);
    }
}

/// Why a removal did not start: what it would remove now is not what the
/// owner confirmed (spec RP4).
pub const WATCH_CHANGED: &str = "The watch changed. Look again.";

/// Removes what the plan of `picks` shows, when its key is `key`: looks at
/// the watch afresh and plans again first. Keeps `progress` up to date and
/// gives the result, which `progress` also holds.
pub fn run(
    library: &Library,
    picks: &Picks,
    key: &str,
    session: &mut dyn Session,
    store: &Store,
    list_check: ListCheck,
    progress: &Progress,
) -> Report {
    let stop = progress.halted.clone();
    let planned = look(session, &stop)
        .map_err(|e| e.to_string())
        .and_then(|now| plan(library, picks, &now, &store.kept()).map_err(|e| e.to_string()));
    let plan = match planned {
        Ok(plan) if plan.key == key => plan,
        Ok(_) => {
            progress.update(|r| refuse(r, WATCH_CHANGED.to_string()));
            return progress.report();
        }
        Err(why) => {
            progress.update(|r| refuse(r, why));
            return progress.report();
        }
    };
    progress.update(|r| start(r, &plan));
    let mut remover = Remover {
        session,
        store,
        stop,
        folders: HashMap::new(),
    };
    // Lists first (spec RR1): every list this program wrote that names a
    // file about to go is written again without it, or taken off.
    for (at, list) in plan.lists.iter().enumerate() {
        if matches!(list.action, ListAction::LeaveAsItIs | ListAction::NotRead) {
            continue;
        }
        if progress.cancelled.is_stopped() {
            return cancel(&mut remover, progress);
        }
        match remover.list_again(list, list_check) {
            Ok(ListAgain { step, why, gone }) => progress.update(|r| {
                if step == ListStep::NotWritten {
                    let because = format!(
                        "the playlist {} could not be written again without it",
                        list.name
                    );
                    for file in r.items.iter_mut().flat_map(|i| &mut i.files) {
                        if file.step == Step::Waiting
                            && list
                                .named
                                .iter()
                                .any(|n| n.eq_ignore_ascii_case(&file.watch_path))
                        {
                            file.step = Step::Left;
                            file.why = Some(because.clone());
                        }
                    }
                }
                r.lists[at].step = step;
                r.lists[at].why = why;
                r.lists[at].gone = gone;
            }),
            Err(error) => {
                progress.update(|r| stop_cut(r, &error));
                return progress.report();
            }
        }
    }
    let report = progress.report();
    let at_files = report.items.iter().enumerate().flat_map(|(item, i)| {
        i.files
            .iter()
            .enumerate()
            .map(move |(file, f)| (item, file, f))
    });
    // Then the lists picked, then the audio files.
    let (lists, audio): (Vec<_>, Vec<_>) =
        at_files.partition(|(_, _, f)| is_list_name(&f.watch_path));
    for (item, file, planned_file) in lists.into_iter().chain(audio) {
        if planned_file.step != Step::Waiting {
            continue;
        }
        if progress.cancelled.is_stopped() {
            return cancel(&mut remover, progress);
        }
        match remover.remove_file(&planned_file.watch_path) {
            Ok((step, why)) => progress.update(|r| {
                let f = &mut r.items[item].files[file];
                f.step = step;
                f.why = why;
            }),
            Err(error) => {
                progress.update(|r| stop_cut(r, &error));
                return progress.report();
            }
        }
    }
    let gone: Vec<String> = progress
        .report()
        .items
        .iter()
        .flat_map(|i| &i.files)
        .filter(|f| is_gone(f.step))
        .map(|f| f.watch_path.clone())
        .collect();
    match remover.remove_empty_folders(&gone) {
        Ok(folders) => progress.update(|r| r.folders = folders),
        Err(error) => {
            progress.update(|r| stop_cut(r, &error));
            return progress.report();
        }
    }
    let free = remover.session.space(&remover.stop).ok().map(|s| s.free);
    progress.update(|r| {
        r.free = free;
        r.state = RunState::Done;
    });
    progress.report()
}

/// Ends a removal that was cancelled: what is still waiting is left as it
/// was, and the free space is read again.
fn cancel(remover: &mut Remover, progress: &Progress) -> Report {
    let free = remover.session.space(&remover.stop).ok().map(|s| s.free);
    progress.update(|r| {
        leave_waiting(r);
        r.free = free;
        r.state = RunState::Cancelled;
    });
    progress.report()
}

/// The run's working state.
struct Remover<'a> {
    session: &'a mut dyn Session,
    store: &'a Store,
    stop: Stop,
    /// Folders found so far, by their path in lower case.
    folders: HashMap<String, Option<Handle>>,
}

/// How writing a list again ended.
struct ListAgain {
    step: ListStep,
    why: Option<String>,
    /// Not written again, and no longer on the watch: the old one was
    /// deleted before the new one failed to arrive.
    gone: bool,
}

impl ListAgain {
    fn ended(step: ListStep, why: Option<String>) -> ListAgain {
        ListAgain {
            step,
            why,
            gone: false,
        }
    }
}

impl Remover<'_> {
    /// The folder at `path`, if it is there.
    fn folder(&mut self, path: &str) -> Result<Option<Handle>, WatchError> {
        let key = path.to_lowercase();
        if let Some(found) = self.folders.get(&key) {
            return Ok(*found);
        }
        let found = find(self.session, path, &self.stop)?
            .filter(|o| o.is_folder)
            .map(|o| o.handle);
        self.folders.insert(key, found);
        Ok(found)
    }

    /// Keeps that the file at `watch_path` is off the watch: its name is
    /// never used again (spec RR6), and the copy record no longer counts it
    /// (RR7). A state file that cannot be written does not stop the
    /// removal: the listing decides what is on the watch, and a record left
    /// over names a file that is not there.
    fn gone(&self, watch_path: &str) {
        // A list is written again under its own name, as slice 02 does: the
        // watch takes a list sent under a name used before.
        let kept = if is_list_name(watch_path) {
            self.store.remove_list(watch_path)
        } else {
            self.store
                .add_deleted(watch_path)
                .and_then(|()| self.store.remove_copied(watch_path))
        };
        if let Err(error) = kept {
            crate::log::stderr_line(&format!("gmm: cannot keep the copy record: {error}"));
        }
    }

    /// Deletes the file at `watch_path` and looks for it again by listing
    /// its folder. Gives how that ended; fails with the watch's error when
    /// the run cannot go on.
    fn remove_file(&mut self, watch_path: &str) -> Result<(Step, Option<String>), WatchError> {
        // Only ever an audio file or a list in the watch's music folders,
        // whatever the plan says (spec RM3).
        let Some((folder_path, name)) = watch_path
            .rsplit_once('/')
            .filter(|_| removable_path(watch_path))
        else {
            return Ok((Step::Refused, Some(NOT_REMOVABLE.to_string())));
        };
        let Some(folder) = self.folder(folder_path)? else {
            self.gone(watch_path);
            return Ok((Step::AlreadyGone, None));
        };
        let is_it = |o: &Object| !o.is_folder && o.name.eq_ignore_ascii_case(name);
        let listed = self.session.list(folder, &self.stop)?;
        let Some(object) = listed.iter().find(|o| is_it(o)) else {
            self.gone(watch_path);
            return Ok((Step::AlreadyGone, None));
        };
        // The watch may drop a file sent again under a name used before:
        // the name is kept from use before the delete is issued (spec RR6).
        if !is_list_name(name)
            && let Err(error) = self.store.add_deleted(watch_path)
        {
            return Ok((
                Step::Left,
                Some(format!(
                    "the state file cannot be written, so it was not removed: {error}"
                )),
            ));
        }
        let refused = match self.session.delete(object.handle, &self.stop) {
            Ok(()) => None,
            Err(WatchError::Refused(why)) => Some(why),
            Err(error) => return Err(error),
        };
        let still_there = self.session.list(folder, &self.stop)?.iter().any(is_it);
        if !still_there {
            self.gone(watch_path);
        }
        Ok(match (still_there, refused) {
            (false, Some(Refusal::NotFound)) => (Step::AlreadyGone, None),
            (false, _) => (Step::Removed, None),
            (true, Some(why)) => (Step::Refused, Some(format!("the watch refused: {why}"))),
            (true, None) => (
                Step::Refused,
                Some("the watch still lists it after the delete".to_string()),
            ),
        })
    }
}

impl Remover<'_> {
    /// Removes the folders above the files at `gone` that are empty now,
    /// deepest first, up to but not including the watch's folders for the
    /// kinds (spec RR4). Gives the folders removed. A folder the watch
    /// refuses to remove stays.
    fn remove_empty_folders(&mut self, gone: &[String]) -> Result<Vec<String>, WatchError> {
        let mut above: Vec<String> = Vec::new();
        for path in gone {
            let mut path = path.as_str();
            while let Some((folder, _)) = path.rsplit_once('/') {
                if !folder.contains('/') {
                    break;
                }
                if !above.iter().any(|f| f.eq_ignore_ascii_case(folder)) {
                    above.push(folder.to_string());
                }
                path = folder;
            }
        }
        above.sort_by_key(|f| std::cmp::Reverse(f.matches('/').count()));
        let mut removed = Vec::new();
        for path in above {
            // A folder the watch refuses to list or remove is skipped: the
            // files are gone already. Only a break ends the run.
            match self.remove_folder_if_empty(&path) {
                Ok(true) => removed.push(path),
                Ok(false) | Err(WatchError::Refused(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(removed)
    }

    /// Removes the folder at `path` when a listing shows it empty, and
    /// looks for it again by listing its parent. Gives whether it is gone.
    /// Only ever a folder below one of the watch's folders for the kinds.
    fn remove_folder_if_empty(&mut self, path: &str) -> Result<bool, WatchError> {
        let Some((parent_path, name)) = path.rsplit_once('/') else {
            return Ok(false);
        };
        let in_kind_folder = path
            .split('/')
            .next()
            .is_some_and(|top| KIND_FOLDERS.contains(&top.to_lowercase().as_str()));
        if !in_kind_folder {
            return Ok(false);
        }
        let (Some(parent), Some(folder)) = (self.folder(parent_path)?, self.folder(path)?) else {
            return Ok(false);
        };
        if !self.session.list(folder, &self.stop)?.is_empty() {
            return Ok(false);
        }
        self.session.delete(folder, &self.stop)?;
        let is_it = |o: &Object| o.is_folder && o.name.eq_ignore_ascii_case(name);
        if self.session.list(parent, &self.stop)?.iter().any(is_it) {
            return Ok(false);
        }
        self.folders.insert(path.to_lowercase(), None);
        Ok(true)
    }
}

impl Remover<'_> {
    /// Writes `list` (one this program wrote) again without the files about
    /// to go, the way the copy writes a changed playlist (spec RL1, PC6),
    /// or takes it off when none of its tracks is left. Fails with the
    /// watch's error when the run cannot go on.
    fn list_again(
        &mut self,
        list: &PlannedList,
        check: ListCheck,
    ) -> Result<ListAgain, WatchError> {
        if list.action == ListAction::TakeOff {
            return Ok(match self.remove_file(&list.watch_path)? {
                (Step::Removed | Step::AlreadyGone, _) => {
                    ListAgain::ended(ListStep::TakenOff, None)
                }
                (_, why) => ListAgain::ended(ListStep::NotWritten, why),
            });
        }
        let playlist_id = self
            .store
            .kept()
            .lists()
            .iter()
            .find(|l| l.watch_path.eq_ignore_ascii_case(&list.watch_path))
            .map(|l| l.playlist_id.clone());
        let Some(playlist_id) = playlist_id else {
            return Ok(ListAgain::ended(
                ListStep::NotWritten,
                Some("the record of lists no longer names it".to_string()),
            ));
        };
        let top = list.watch_path.split('/').next().unwrap_or("Music");
        let Some(music) = self.folder(top)? else {
            return Ok(ListAgain::ended(
                ListStep::NotWritten,
                Some("the music folder is not there".to_string()),
            ));
        };
        let lines: Vec<(String, String)> = list
            .keep
            .iter()
            .map(|path| (path.clone(), file_name(path).to_string()))
            .collect();
        let written = write_list(
            self.session,
            self.store,
            check,
            &self.stop,
            (music, top.to_string()),
            &ListToWrite {
                playlist_id: &playlist_id,
                name: &list.name,
                replaces: Some(&list.watch_path),
            },
            &lines,
            |_| {},
        );
        Ok(match written {
            Ok(ListEnd::Written | ListEnd::Dropped(..)) => {
                ListAgain::ended(ListStep::WrittenAgain, None)
            }
            Ok(ListEnd::NotChecked) => ListAgain::ended(
                ListStep::WrittenAgain,
                Some("it could not be read back to check it".to_string()),
            ),
            Ok(ListEnd::NotWritten(why)) => ListAgain {
                step: ListStep::NotWritten,
                why: Some(why),
                // Writing it again deletes the old one first (as the copy
                // does): it may be gone now.
                gone: find(self.session, &list.watch_path, &self.stop)?.is_none(),
            },
            Err((_, error)) => return Err(error),
        })
    }
}

/// The report at the start of a run of `plan`: every file that goes
/// waiting.
fn start(report: &mut Report, plan: &Plan) {
    let item = |planned: &PlannedItem, only_copy: bool| ItemReport {
        id: planned.id.clone(),
        kind: planned.kind,
        name: planned.name.clone(),
        only_copy,
        step: Step::Waiting,
        why: None,
        files: planned
            .files
            .iter()
            .map(|f| FileReport {
                watch_path: f.watch_path.clone(),
                size: f.size,
                step: Step::Waiting,
                why: None,
            })
            .collect(),
    };
    let only_copies: &[PlannedItem] = if plan.only_copies.go {
        &plan.only_copies.items
    } else {
        &[]
    };
    *report = Report {
        state: RunState::Running,
        items: plan
            .items
            .iter()
            .map(|i| item(i, false))
            .chain(only_copies.iter().map(|i| item(i, true)))
            .collect(),
        lists: plan
            .lists
            .iter()
            .map(|l| ListReport {
                watch_path: l.watch_path.clone(),
                name: l.name.clone(),
                action: l.action,
                names: l.names,
                step: match l.action {
                    ListAction::LeaveAsItIs | ListAction::NotRead => ListStep::LeftAsItIs,
                    _ => ListStep::Waiting,
                },
                why: None,
                line: String::new(),
                size: l.size,
                gone: false,
            })
            .collect(),
        totals: Totals {
            files: plan.files,
            bytes: plan.bytes,
            ..Totals::default()
        },
        ..Report::default()
    };
}

/// Ends a removal the watch went away from, or that broke off otherwise
/// (spec RR5): what is still waiting is left as it was. It does not go on
/// by itself; the owner starts it again.
fn stop_cut(report: &mut Report, error: &WatchError) {
    leave_waiting(report);
    report.state = RunState::Stopped;
    report.reason = Some(error.to_string());
    report.stopped_by = Some(reason(error));
}

/// Leaves what is still waiting as it was: files and lists.
fn leave_waiting(report: &mut Report) {
    for file in report.items.iter_mut().flat_map(|i| &mut i.files) {
        if file.step == Step::Waiting {
            file.step = Step::Left;
        }
    }
    for list in &mut report.lists {
        if list.step == ListStep::Waiting {
            list.step = ListStep::LeftAsItIs;
            list.why = Some("the removal ended before it".to_string());
        }
    }
}

/// Nothing was removed: the report holds only why.
fn refuse(report: &mut Report, why: String) {
    *report = Report {
        state: RunState::Refused,
        reason: Some(why),
        ..Report::default()
    };
}

/// Whether a file of this step is off the watch.
fn is_gone(step: Step) -> bool {
    matches!(step, Step::Removed | Step::AlreadyGone)
}

/// An item's step, from its files' steps.
fn item_step(files: &[FileReport]) -> Step {
    let has = |step: Step| files.iter().any(|f| f.step == step);
    if files.iter().all(|f| is_gone(f.step)) {
        Step::Removed
    } else if has(Step::Refused) {
        Step::Refused
    } else if has(Step::Waiting) {
        Step::Waiting
    } else {
        Step::Left
    }
}

/// Brings the item steps, the totals and the line in line with the files.
fn settle(report: &mut Report) {
    for item in &mut report.items {
        item.step = item_step(&item.files);
        item.why = item
            .files
            .iter()
            .filter(|f| f.step == item.step)
            .find_map(|f| f.why.clone());
    }
    let gone = || {
        report
            .items
            .iter()
            .flat_map(|i| &i.files)
            .filter(|f| is_gone(f.step))
    };
    let taken_off = || report.lists.iter().filter(|l| l.step == ListStep::TakenOff);
    report.totals.removed = gone().count() + taken_off().count();
    report.totals.bytes_done = gone()
        .map(|f| f.size)
        .chain(taken_off().map(|l| l.size))
        .map(on_watch_size)
        .sum();
    for list in &mut report.lists {
        list.line = list_line(list);
    }
    report.line = line(report);
}

/// `Written again without 2 tracks.`, and so on.
fn list_line(list: &ListReport) -> String {
    let tracks = count_text(list.names, "track", "tracks");
    let why = list.why.as_deref().unwrap_or_default();
    match (list.step, list.action) {
        (ListStep::Waiting, ListAction::TakeOff) => "Will be taken off: no track left.".to_string(),
        (ListStep::Waiting, _) => format!("Will be written again without {tracks}."),
        (ListStep::WrittenAgain, _) => format!("Written again without {tracks}."),
        (ListStep::TakenOff, _) => "Taken off: no track left.".to_string(),
        (ListStep::NotWritten, ListAction::TakeOff) => {
            format!("Could not be taken off ({why}), so the tracks it names stay.")
        }
        (ListStep::NotWritten, _) if list.gone => format!(
            "Could not be written again ({why}). It is no longer on the watch, and the tracks \
             it named stay. Copy the playlist again to bring it back."
        ),
        (ListStep::NotWritten, _) => {
            format!("Could not be written again ({why}), so the tracks it names stay.")
        }
        (_, ListAction::NotRead) => NOT_READ.to_string(),
        (ListStep::LeftAsItIs, ListAction::LeaveAsItIs) => {
            format!("Names {} of these and is left as it is.", list.names)
        }
        (ListStep::LeftAsItIs, _) => format!("Left as it was: {why}."),
    }
}

/// `12 of 12 removed. 1.2 GB free now.`, or why nothing was removed.
fn line(report: &Report) -> String {
    let totals = report.totals;
    if report.state == RunState::Refused {
        return report.reason.clone().unwrap_or_default();
    }
    if totals.files == 0 && report.state != RunState::Running {
        return "Nothing removed: nothing picked is on the watch.".to_string();
    }
    let count = |step: Step| {
        report
            .items
            .iter()
            .flat_map(|i| &i.files)
            .filter(|f| f.step == step)
            .count()
    };
    if report.state == RunState::Stopped {
        let why = report
            .stopped_by
            .as_deref()
            .unwrap_or("the watch stopped answering");
        let left = totals.files - totals.removed;
        return format!(
            "Stopped: {why}. {} of {} removed, {left} left.",
            totals.removed, totals.files
        );
    }
    let mut line = format!("{} of {} removed.", totals.removed, totals.files);
    if report.state == RunState::Cancelled {
        let left = totals.files - totals.removed;
        line = format!(
            "Cancelled. {} of {} removed, {left} left.",
            totals.removed, totals.files
        );
    }
    let refused = count(Step::Refused);
    if refused > 0 {
        line.push_str(&format!(" {refused} refused by the watch."));
    }
    let left = count(Step::Left);
    if left > 0 && report.state == RunState::Done {
        if report.lists.iter().any(|l| l.step == ListStep::NotWritten) {
            line.push_str(&format!(
                " {left} left: a playlist that names it could not be written again."
            ));
        } else {
            line.push_str(&format!(" {left} left."));
        }
    }
    if let Some(free) = report.free {
        line.push_str(&format!(" {} free now.", size_text(free)));
    }
    line
}
