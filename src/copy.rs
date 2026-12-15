//! The copy (spec C1 to C10): picks in, a plan and then a result out.
//!
//! [`plan`] says what a copy of the picks would do: how many files, how many
//! bytes, the free space left afterwards, what is already on the watch, what
//! needs converting, whether it fits. [`run`] does it through the watch port,
//! file by file, and keeps [`Progress`] up to date as it goes.
//!
//! Files the watch cannot play are converted to MP3 during the run
//! ([`Action::Convert`]), into a temp file that is removed after its send.
//! Without ffmpeg they are planned as [`Action::NeedsConverting`] and left
//! out, and the rest still copies.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::Serialize;

use crate::convert::{Converter, TempFile};
use crate::library::{AudioFile, Entry, Kind, Library, Playlist, Unit};
use crate::on_watch::{Matches, PlaylistState, playlist_state};
use crate::store::{Copied, Kept, SendEnd, Sending};
use crate::watch::{
    Handle, ListCheck, Object, Session, Space, Stop, WatchError, WatchFile, WatchPlaylist,
    audio_files,
};

/// The watch as it is now: its space, its audio files and its playlists.
#[derive(Clone, Debug)]
pub struct WatchNow {
    pub space: Space,
    pub files: Vec<WatchFile>,
    pub playlists: Vec<WatchPlaylist>,
}

/// Reads the watch's space, audio files and playlists.
pub fn look(session: &mut dyn Session, stop: &Stop) -> Result<WatchNow, WatchError> {
    let space = session.space(stop)?;
    let walked = audio_files(session, stop)?;
    Ok(WatchNow {
        space,
        files: walked.files,
        playlists: walked.playlists,
    })
}

/// Whether the sent copy of an episode or a book file gets its kind as its
/// genre (`Podcast`, `Audiobook`), so the watch files it under that kind
/// (spec C4). Whether the watch needs this is open until the probe has run
/// on the real watch: this is the one place to switch it off.
pub const KIND_TAG: bool = true;

/// The genre the sent copy of a file of `kind` gets: none for music, which
/// keeps its own.
fn kind_genre(kind: Kind) -> Option<&'static str> {
    if !KIND_TAG {
        return None;
    }
    match kind {
        Kind::Music => None,
        Kind::Podcast => Some("Podcast"),
        Kind::Audiobook => Some("Audiobook"),
    }
}

/// What the copy works with besides the library and the watch.
#[derive(Clone, Debug)]
pub struct Tools {
    /// ffmpeg, for files the watch cannot play.
    pub converter: Converter,
    /// Where the files the copy sends from, other than library files, are
    /// made. Each is removed after its send.
    pub temp_folder: PathBuf,
    /// How a list sent is read back.
    pub list_check: ListCheck,
}

/// The number of tracks above which a playlist gets a warning (spec PV4):
/// lists of 250 to 300 entries are reported to freeze some watches.
pub const PLAYLIST_LIMIT: usize = 200;

/// The warning for a playlist of `tracks` tracks: set when it has more
/// than [`PLAYLIST_LIMIT`] (spec PV4).
pub(crate) fn playlist_warning(tracks: usize) -> Option<String> {
    (tracks > PLAYLIST_LIMIT).then(|| {
        format!(
            "This playlist has {tracks} tracks. Some watches are reported to freeze \
             with more than {PLAYLIST_LIMIT} in one playlist."
        )
    })
}

/// The file name a playlist named `name` gets on the watch, in its music
/// folder: the name made safe like a file name, ending `.m3u8` (spec PN1).
pub fn list_file_name(name: &str) -> String {
    safe_file_name(&format!("{name}.m3u8"))
}

/// The number of audio files above which the watch may not list them all
/// (spec C10, to be confirmed by the probe).
pub const FILE_LIMIT: usize = 500;

/// The step in which the watch's free space goes down: each file takes a
/// whole number of these (found by the probe: a file of 81,379 bytes took
/// 98,304).
pub const WATCH_STEP: u64 = 32 * 1024;

/// The space a file of `size` bytes takes on the watch.
pub(crate) fn on_watch_size(size: u64) -> u64 {
    size.div_ceil(WATCH_STEP) * WATCH_STEP
}

/// What the copy does with one library file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Copied as it is.
    Copy,
    /// Converted to MP3, then copied.
    Convert,
    /// Already on the watch: skipped.
    AlreadyOnWatch,
    /// The watch cannot play it as it is, and there is no ffmpeg to convert
    /// it: left out.
    NeedsConverting,
}

/// One library file of a planned item.
#[derive(Clone, Debug, Serialize)]
pub struct PlannedFile {
    pub id: String,
    pub title: String,
    /// Bytes to send: an estimate for a file to convert.
    pub size: u64,
    /// Whether `size` is an estimate (the file is converted first).
    pub estimated: bool,
    pub action: Action,
    /// The library file.
    #[serde(skip)]
    pub path: PathBuf,
    /// Its format, as the library gives it.
    #[serde(skip)]
    pub format: String,
    /// The folders below the watch's folder for the kind, as named in the
    /// library (made safe for the watch when copied).
    #[serde(skip)]
    pub folders: Vec<String>,
}

/// One pick: an album, a track, a show, an episode, a book or a file of one.
#[derive(Clone, Debug, Serialize)]
pub struct PlannedItem {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub files: Vec<PlannedFile>,
}

/// What the copy does with a picked playlist's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListAction {
    /// No list of its name is on the watch: it is written after the tracks.
    Write,
    /// The list of its name that this program wrote differs: it is deleted
    /// and written anew after the tracks.
    Replace,
    /// A list of its name with its tracks in order is on the watch, and so
    /// are its tracks: nothing is planned for it.
    AlreadyOnWatch,
    /// The playlist is left out of the copy, tracks and all: `why` says why.
    LeftOut,
}

/// One track entry of a planned playlist, for writing its list.
#[derive(Clone, Debug)]
pub(crate) struct ListEntry {
    pub id: String,
    pub title: String,
    /// The watch file it is before the copy, if it is on the watch.
    pub before: Option<String>,
}

/// A picked playlist in a plan.
#[derive(Clone, Debug, Serialize)]
pub struct PlannedPlaylist {
    pub id: String,
    pub name: String,
    /// The list's path on the watch, such as `Music/Road Trip.m3u8`: the
    /// list found there when it is already on the watch.
    pub watch_path: String,
    /// All its entries: tracks, not found and left out.
    pub entries: usize,
    /// Its track entries (an entry there twice counts twice).
    pub tracks: usize,
    /// Of those, the ones on the watch already.
    pub on_watch: usize,
    /// Of those, the ones this copy copies.
    pub to_copy: usize,
    /// The entries whose file is not there or is not audio, as written.
    pub not_found: Vec<String>,
    /// The entries that are podcast episodes or audiobook files, as written.
    pub left_out: Vec<String>,
    pub list: ListAction,
    /// Why it is left out, when it is.
    pub why: Option<String>,
    /// Set when it has more than [`PLAYLIST_LIMIT`] tracks.
    pub warning: Option<String>,
    /// One line for the UI, such as `21 tracks: 3 to copy, 18 on the watch;
    /// 2 not found. The playlist will be written.`
    pub line: String,
    /// Its track entries in order.
    #[serde(skip)]
    pub(crate) list_entries: Vec<ListEntry>,
    /// The list this program wrote that is replaced.
    #[serde(skip)]
    pub(crate) replaces: Option<String>,
    /// A list found on the watch with exactly its tracks that the record of
    /// lists does not know yet: the copy records it (spec PC8).
    #[serde(skip)]
    pub(crate) adopt: bool,
    #[serde(skip)]
    why_kind: LeftOutBy,
}

/// What a copy of the picks would do.
#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub items: Vec<PlannedItem>,
    /// The picked playlists, in the order picked.
    pub playlists: Vec<PlannedPlaylist>,
    /// Files to copy, converted or as they are.
    pub files: usize,
    /// Of those, the files converted first.
    pub converting: usize,
    /// Lists to write (or write anew) after the files.
    pub lists: usize,
    /// Bytes the copy takes on the watch: each file rounded up to
    /// [`WATCH_STEP`], and one step for each list to write. The sizes of the
    /// files themselves are in `items`.
    pub bytes: u64,
    /// Whether `bytes` holds estimates: the sizes of files to convert.
    pub estimated: bool,
    /// Free space on the watch now.
    pub free: u64,
    /// Free space after the copy; 0 when it does not fit.
    pub free_after: u64,
    pub fits: bool,
    /// How many bytes too much, when it does not fit; else 0.
    pub short_by: u64,
    /// Files skipped because they are on the watch already.
    pub already_on_watch: usize,
    /// Files left out because they need converting and there is no ffmpeg.
    pub needs_converting: usize,
    /// Why files that need converting are left out, when some are.
    pub convert_note: Option<String>,
    /// Audio files on the watch after the copy.
    pub watch_files_after: usize,
    /// Set when the copy takes the watch past [`FILE_LIMIT`] audio files.
    pub warning: Option<String>,
    /// One line for the UI: what Copy does, or why it is off.
    pub message: String,
}

/// Why there is no plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    /// No pick unit or library file has this id.
    Unknown(String),
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanError::Unknown(id) => write!(f, "Nothing with id {id} in the library."),
        }
    }
}

impl std::error::Error for PlanError {}

/// A pick, resolved: its name, kind and files, each with its watch folders.
pub(crate) struct Resolved<'a> {
    pub id: &'a str,
    pub kind: Kind,
    pub name: String,
    pub files: Vec<(&'a AudioFile, Vec<String>)>,
}

/// The folders below `Music` for a track of `album` (by name and artist).
fn album_folders(artist: Option<&str>, artists_mixed: bool, album: &str) -> Vec<String> {
    let artist = match artist {
        Some(artist) => Some(artist),
        None if artists_mixed => Some("Various Artists"),
        None => None,
    };
    artist
        .into_iter()
        .chain(std::iter::once(album))
        .map(str::to_string)
        .collect()
}

/// The folders below `Music` for a loose track: artist and album from the
/// tags, as far as it has them.
fn loose_folders(track: &AudioFile) -> Vec<String> {
    [&track.tags.artist, &track.tags.album]
        .into_iter()
        .flatten()
        .cloned()
        .collect()
}

/// The pick unit, or the file of an album, show or book, with id `id`.
pub(crate) fn resolve<'a>(library: &'a Library, id: &'a str) -> Result<Resolved<'a>, PlanError> {
    let all = |files: &'a [AudioFile], folders: Vec<String>| {
        files
            .iter()
            .map(|f| (f, folders.clone()))
            .collect::<Vec<_>>()
    };
    if let Some(unit) = library.unit(id) {
        let (name, files) = match unit {
            Unit::Album(album) => (
                album.name.clone(),
                all(
                    &album.tracks,
                    album_folders(album.artist.as_deref(), album.artists_mixed, &album.name),
                ),
            ),
            Unit::Track(track) => (track.title.clone(), vec![(track, loose_folders(track))]),
            Unit::Show(show) => (
                show.name.clone(),
                all(&show.episodes, vec![show.name.clone()]),
            ),
            Unit::Book(book) => (
                book.title.clone(),
                all(&book.files, vec![book.title.clone()]),
            ),
        };
        return Ok(Resolved {
            id,
            kind: unit.kind(),
            name,
            files,
        });
    }
    for unit in library.units() {
        let (files, folders): (&[AudioFile], Vec<String>) = match unit {
            Unit::Album(album) => (
                &album.tracks,
                album_folders(album.artist.as_deref(), album.artists_mixed, &album.name),
            ),
            Unit::Track(_) => continue,
            Unit::Show(show) => (&show.episodes, vec![show.name.clone()]),
            Unit::Book(book) => (&book.files, vec![book.title.clone()]),
        };
        if let Some(file) = files.iter().find(|f| f.id == id) {
            return Ok(Resolved {
                id,
                kind: unit.kind(),
                name: file.title.clone(),
                files: vec![(file, folders)],
            });
        }
    }
    Err(PlanError::Unknown(id.to_string()))
}

/// Plans a copy of `picks` (ids of albums, tracks, shows, episodes, books,
/// book files or playlists) onto the watch as it is `now`. `kept` holds the
/// copy record and the record of lists this program wrote. A file picked
/// twice is planned once.
///
/// A playlist's track entries are planned like picked tracks, each into the
/// folder it would get if picked by itself; its list is written after them
/// (spec PC1, PC2). See [`PlannedPlaylist`] for what the plan says about it.
pub fn plan(
    library: &Library,
    picks: &[String],
    now: &WatchNow,
    kept: &Kept,
    tools: &Tools,
) -> Result<Plan, PlanError> {
    let can_convert = tools.converter.ffmpeg().is_some();
    let picked_playlists: Vec<&Playlist> =
        picks.iter().filter_map(|id| library.playlist(id)).collect();
    let playlist_tracks = picked_playlists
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
    let folders = if picked_playlists.is_empty() {
        HashMap::new()
    } else {
        track_folders(library)
    };
    let mut seen = std::collections::HashSet::new();
    let mut actions: HashMap<String, Action> = HashMap::new();
    let mut items = Vec::new();
    let mut playlists: Vec<PlannedPlaylist> = Vec::new();
    let planned_file = |file: &AudioFile, folders: Vec<String>| {
        let action = if matches.has(file) {
            Action::AlreadyOnWatch
        } else if file.needs_converting && can_convert {
            Action::Convert
        } else if file.needs_converting {
            Action::NeedsConverting
        } else {
            Action::Copy
        };
        let estimated = action == Action::Convert;
        PlannedFile {
            id: file.id.clone(),
            title: file.title.clone(),
            size: if estimated {
                converted_size(file)
            } else {
                file.size
            },
            estimated,
            action,
            path: file.path.clone(),
            format: file.format.clone(),
            folders,
        }
    };
    for id in picks {
        if let Some(playlist) = library.playlist(id) {
            if playlists.iter().any(|p| &p.id == id) {
                continue;
            }
            let mut planned = planned_playlist(playlist, &matches);
            let state = playlist_state(playlist, &now.playlists, kept, &matches);
            let name_taken_by = playlists
                .iter()
                .filter(|p| !matches!(p.why_kind, LeftOutBy::Reading | LeftOutBy::NoTracks))
                .find(|p| p.watch_name().eq_ignore_ascii_case(&planned.watch_name()))
                .map(|p| p.name.clone());
            let left_out = if !playlist.readable {
                Some((
                    LeftOutBy::Reading,
                    "Left out: the playlist file could not be read.".to_string(),
                ))
            } else if planned.tracks == 0 {
                Some((
                    LeftOutBy::NoTracks,
                    "Left out: it has no tracks to copy.".to_string(),
                ))
            } else if let Some(other) = name_taken_by {
                Some((
                    LeftOutBy::SameName,
                    format!(
                        "Left out: the playlist {other} has the same name on the watch, \
                         and only one of them can be there."
                    ),
                ))
            } else if let PlaylistState::NameTaken(path) = &state {
                planned.watch_path = path.clone();
                Some((
                    LeftOutBy::NameTaken,
                    format!(
                        "Left out: a playlist named {} is on the watch and was not put \
                         there by this tool, so it is left as it is.",
                        planned.name
                    ),
                ))
            } else {
                None
            };
            if let Some((by, why)) = left_out {
                planned.list = ListAction::LeftOut;
                planned.why_kind = by;
                planned.why = Some(why);
            } else {
                match state {
                    PlaylistState::OnWatch(path) => {
                        planned.adopt = !kept.wrote_list(&path);
                        planned.watch_path = path;
                        planned.list = ListAction::AlreadyOnWatch;
                    }
                    PlaylistState::Changed(path) => {
                        planned.replaces = Some(path);
                        planned.list = ListAction::Replace;
                    }
                    _ => planned.list = ListAction::Write,
                }
            }
            if matches!(planned.list, ListAction::Write | ListAction::Replace) {
                let files: Vec<PlannedFile> = playlist
                    .entries
                    .iter()
                    .filter_map(|entry| match entry {
                        Entry::Track(file) => Some(file),
                        _ => None,
                    })
                    .filter(|file| seen.insert(file.id.clone()))
                    .map(|file| {
                        let folders = folders
                            .get(file.id.as_str())
                            .cloned()
                            .unwrap_or_else(|| loose_folders(file));
                        planned_file(file, folders)
                    })
                    .collect();
                for file in &files {
                    actions.insert(file.id.clone(), file.action);
                }
                if !files.is_empty() {
                    items.push(PlannedItem {
                        id: playlist.id.clone(),
                        kind: Kind::Music,
                        name: playlist.name.clone(),
                        files,
                    });
                }
            }
            playlists.push(planned);
            continue;
        }
        let resolved = resolve(library, id)?;
        let files: Vec<PlannedFile> = resolved
            .files
            .into_iter()
            .filter(|(file, _)| seen.insert(file.id.clone()))
            .map(|(file, folders)| planned_file(file, folders))
            .collect();
        for file in &files {
            actions.insert(file.id.clone(), file.action);
        }
        if files.is_empty() {
            continue;
        }
        items.push(PlannedItem {
            id: resolved.id.to_string(),
            kind: resolved.kind,
            name: resolved.name,
            files,
        });
    }
    for playlist in &mut playlists {
        if matches!(playlist.list, ListAction::Write | ListAction::Replace) {
            playlist.to_copy = playlist
                .list_entries
                .iter()
                .filter(|e| {
                    e.before.is_none()
                        && matches!(actions.get(&e.id), Some(Action::Copy | Action::Convert))
                })
                .count();
        }
        playlist.line = playlist.plan_line();
    }
    let lists = playlists
        .iter()
        .filter(|p| matches!(p.list, ListAction::Write | ListAction::Replace))
        .count();
    let all_files = || items.iter().flat_map(|i| &i.files);
    let count = |action: Action| all_files().filter(|f| f.action == action).count();
    let sent = |f: &&PlannedFile| matches!(f.action, Action::Copy | Action::Convert);
    let files = all_files().filter(sent).count();
    let bytes: u64 = all_files()
        .filter(sent)
        .map(|f| on_watch_size(f.size))
        .sum::<u64>()
        + lists as u64 * WATCH_STEP;
    let free = now.space.free;
    let fits = bytes <= free;
    let short_by = bytes.saturating_sub(free);
    let watch_files_after = now.files.len() + files;
    let warning = (watch_files_after > FILE_LIMIT).then(|| {
        format!(
            "After this copy the watch holds {watch_files_after} audio files. \
             It may not list more than {FILE_LIMIT}."
        )
    });
    let converting = count(Action::Convert);
    let estimated = converting > 0;
    let about = if estimated { "about " } else { "" };
    let message = if !fits {
        format!(
            "Does not fit: {about}{} too much. {about}{} to copy, {} free.",
            size_text(short_by),
            size_text(bytes),
            size_text(free)
        )
    } else if files == 0 && lists > 0 {
        format!(
            "Only {} to write. {} free after the copy.",
            count_text(lists, "playlist", "playlists"),
            size_text(free - bytes)
        )
    } else if files == 0 {
        "Nothing to copy.".to_string()
    } else if estimated {
        format!(
            "About {} free after the copy. Converted sizes are estimates.",
            size_text(free - bytes)
        )
    } else {
        format!("{} free after the copy.", size_text(free - bytes))
    };
    let plan = Plan {
        files,
        converting,
        lists,
        bytes,
        estimated,
        free,
        free_after: free.saturating_sub(bytes),
        fits,
        short_by,
        already_on_watch: count(Action::AlreadyOnWatch),
        needs_converting: count(Action::NeedsConverting),
        convert_note: (count(Action::NeedsConverting) > 0)
            .then(|| tools.converter.note().map(str::to_string))
            .flatten(),
        watch_files_after,
        warning,
        message,
        items,
        playlists,
    };
    Ok(plan)
}

/// `1 playlist`, `2 playlists`.
pub(crate) fn count_text(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The folders below `Music` each music file of the library gets when it is
/// picked by itself: an album's track its album's, a loose track by its
/// tags.
fn track_folders(library: &Library) -> HashMap<&str, Vec<String>> {
    let mut folders = HashMap::new();
    for unit in library.units() {
        match unit {
            Unit::Album(album) => {
                let of_album =
                    album_folders(album.artist.as_deref(), album.artists_mixed, &album.name);
                for track in &album.tracks {
                    folders.insert(track.id.as_str(), of_album.clone());
                }
            }
            Unit::Track(track) => {
                folders.insert(track.id.as_str(), loose_folders(track));
            }
            Unit::Show(_) | Unit::Book(_) => {}
        }
    }
    folders
}

/// Why a playlist is left out of a plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LeftOutBy {
    #[default]
    Not,
    Reading,
    NoTracks,
    SameName,
    NameTaken,
}

/// A picked playlist with its entries counted, before its state is known.
fn planned_playlist(playlist: &Playlist, matches: &Matches) -> PlannedPlaylist {
    let mut not_found = Vec::new();
    let mut left_out = Vec::new();
    let mut list_entries = Vec::new();
    for entry in &playlist.entries {
        match entry {
            Entry::Track(file) => list_entries.push(ListEntry {
                id: file.id.clone(),
                title: file.title.clone(),
                before: matches.watch_path(&file.id).map(str::to_string),
            }),
            Entry::NotFound { written } => not_found.push(written.clone()),
            Entry::LeftOut { written, .. } => left_out.push(written.clone()),
        }
    }
    let tracks = list_entries.len();
    PlannedPlaylist {
        id: playlist.id.clone(),
        name: playlist.name.clone(),
        watch_path: format!("Music/{}", list_file_name(&playlist.name)),
        entries: playlist.entries.len(),
        tracks,
        on_watch: list_entries.iter().filter(|e| e.before.is_some()).count(),
        to_copy: 0,
        not_found,
        left_out,
        list: ListAction::LeftOut,
        why: None,
        warning: playlist_warning(tracks),
        line: String::new(),
        list_entries,
        replaces: None,
        adopt: false,
        why_kind: LeftOutBy::Not,
    }
}

impl PlannedPlaylist {
    /// The name its list has on the watch, without its ending.
    fn watch_name(&self) -> String {
        crate::watch::playlist::list_name(&list_file_name(&self.name))
    }

    /// `21 tracks: 3 to copy, 18 on the watch; 2 not found. The playlist
    /// will be written.`
    fn plan_line(&self) -> String {
        if let Some(why) = &self.why {
            return why.clone();
        }
        let mut line = format!(
            "{}: {} to copy, {} on the watch",
            count_text(self.tracks, "track", "tracks"),
            self.to_copy,
            self.on_watch
        );
        line.push_str(&entries_left(self.not_found.len(), self.left_out.len()));
        line.push_str(match self.list {
            ListAction::Write => ". The playlist will be written.",
            ListAction::Replace => ". The playlist on the watch will be replaced.",
            ListAction::AlreadyOnWatch => ". Already on the watch.",
            ListAction::LeftOut => ".",
        });
        line
    }
}

/// `; 3 not found; 1 left out (not music)`, or nothing.
fn entries_left(not_found: usize, left_out: usize) -> String {
    let mut text = String::new();
    if not_found > 0 {
        text.push_str(&format!("; {not_found} not found"));
    }
    if left_out > 0 {
        text.push_str(&format!("; {left_out} left out (not music)"));
    }
    text
}

/// The estimated size of `file` converted to MP3 (VBR quality 2, about
/// 190 kbit/s), as a share of its size: about a third of a lossless file
/// (FLAC, ALAC) and more than a lossy one, which is usually smaller per
/// second (Ogg Vorbis and WMA by half again, Opus two and a half times).
/// Rounded up. The run uses the real size.
fn converted_size(file: &AudioFile) -> u64 {
    let percent: u64 = match file.format.as_str() {
        "flac" | "alac" => 30,
        "opus" => 250,
        _ => 150,
    };
    (file.size * percent).div_ceil(100)
}

/// A size for people: `512 B`, `1.5 kB`, `12.3 MB`, `1.2 GB` (powers of 1000,
/// like the watch's storage screen).
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 999.95 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// Where a copy is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// No copy yet.
    #[default]
    Idle,
    Running,
    /// Ran to the end. Single files may still have failed.
    Done,
    /// Cancelled: stopped after the file it was on.
    Cancelled,
    /// Broke part-way: the watch was unplugged or stopped answering.
    Stopped,
    /// Did not start: the picks do not fit, or there is no watch.
    Refused,
}

/// Where a file or an item is in the copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Waiting,
    Converting,
    Copying,
    Checking,
    Done,
    Failed,
    /// Left as it was: the copy was cancelled before it got there.
    NotCopied,
    /// Skipped: it is on the watch already.
    AlreadyOnWatch,
    /// Left out: the watch cannot play it as it is, and there is no ffmpeg.
    NeedsConverting,
}

/// One library file in a copy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileReport {
    pub id: String,
    pub title: String,
    pub size: u64,
    pub step: Step,
    /// Where it went on the watch, once it is there.
    pub watch_path: Option<String>,
    /// Why it failed.
    pub why: Option<String>,
}

/// One pick in a copy, with its files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ItemReport {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// Follows from the steps of its files.
    pub step: Step,
    /// Why it failed: the reason of its first failed file.
    pub why: Option<String>,
    pub files: Vec<FileReport>,
}

/// Where a picked playlist's list is in the copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListStep {
    /// Waits for the tracks.
    Waiting,
    Writing,
    /// Read back until the watch has rewritten it.
    Checking,
    /// Written and checked: the watch kept it (`dropped` names any track it
    /// left out).
    Written,
    /// Written, but it could not be read back within the limit.
    NotChecked,
    /// Its tracks in order are on the watch already: nothing written.
    AlreadyOnWatch,
    /// Not written: `why` says why.
    NotWritten,
    /// Left out of the copy, tracks and all: `why` says why.
    LeftOut,
}

/// A picked playlist in a copy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlaylistReport {
    pub id: String,
    pub name: String,
    /// The list's path on the watch.
    pub watch_path: String,
    /// All its entries, and of those its track entries.
    pub entries: usize,
    pub tracks: usize,
    /// The tracks the list on the watch holds (or would have held).
    pub in_list: usize,
    pub list: ListStep,
    /// The entries not found and left out, as written.
    pub not_found: Vec<String>,
    pub left_out: Vec<String>,
    /// The titles of its tracks that failed to copy, or need converting and
    /// could not be: not in the list.
    pub failed: Vec<String>,
    /// The titles of the tracks the watch dropped from the list.
    pub dropped: Vec<String>,
    /// Why it was not written, left out, or not checked.
    pub why: Option<String>,
    /// Set when it has more than [`PLAYLIST_LIMIT`] tracks.
    pub warning: Option<String>,
    /// One line, such as `18 of 21 tracks; 3 not found. The playlist is on
    /// the watch.`
    pub line: String,
    /// Whether Retry takes it up again: a track failed, or the list could
    /// not be written for a reason other than Cancel.
    #[serde(skip)]
    pub(crate) retry: bool,
}

/// Files and bytes, to copy and done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    /// Files to copy (not counting those already on the watch or needing
    /// converting).
    pub files: usize,
    pub files_done: usize,
    pub bytes: u64,
    /// Bytes of the files sent so far (counted when a send ends).
    pub bytes_done: u64,
}

/// A copy as the UI shows it: one polled response draws the tray.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub state: RunState,
    pub items: Vec<ItemReport>,
    /// The picked playlists, in the order picked.
    pub playlists: Vec<PlaylistReport>,
    pub totals: Totals,
    /// Picks with something to copy, and how many of them are done.
    pub copied: usize,
    pub of: usize,
    /// One line: `7 of 9 copied.`, or why the copy did not start.
    pub line: String,
    /// Set once a file was copied: the watch indexes new files only after it
    /// is unplugged.
    pub unplug: Option<String>,
    /// Why the copy stopped part-way or did not start.
    pub reason: Option<String>,
    /// How often the connection to the watch broke during the copy and the
    /// copy went on by itself afterwards (decision D-81).
    pub breaks: usize,
    /// Whether the copy waits for the watch to come back after the
    /// connection broke.
    pub waiting_for_watch: bool,
}

impl Report {
    /// The ids of the picks that failed: what Retry copies again. A
    /// playlist is among them when one of its tracks failed or its list
    /// could not be written (other than after Cancel).
    pub fn failed_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .items
            .iter()
            .filter(|i| i.step == Step::Failed)
            .map(|i| i.id.clone())
            .collect();
        for playlist in self.playlists.iter().filter(|p| p.retry) {
            if !ids.contains(&playlist.id) {
                ids.push(playlist.id.clone());
            }
        }
        ids
    }
}

/// Why a file that needs converting was not copied.
const NO_FFMPEG: &str = "needs converting, and ffmpeg was not found";

/// Why a file that would be sent as it is was not sent: its bytes are not
/// audio of the kind its name says.
const NOT_AUDIO: &str = "the file does not read as audio; it was not sent";

/// Why such a file was not sent when ffmpeg was there to repair it: ffmpeg
/// could not read it, or what it made does not read as audio either.
const DAMAGED: &str = "the file is damaged and could not be repaired; it was not sent";

/// The line that tells to unplug the watch (spec C9).
pub const UNPLUG: &str = "Unplug the watch so it can index the new files.";

/// A copy's progress, shared between the run and whoever shows it. Clones
/// share the same progress.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    report: std::sync::Arc<std::sync::Mutex<Report>>,
    cancelled: Stop,
    /// Stops what the copy asks of the watch at once, mid-file.
    halted: Stop,
}

impl Progress {
    pub fn new() -> Progress {
        Progress::default()
    }

    /// The copy as it is now.
    pub fn report(&self) -> Report {
        self.report.lock().unwrap().clone()
    }

    /// Asks the copy to stop after the file it is on.
    pub fn cancel(&self) {
        self.cancelled.stop();
    }

    /// Stops the copy at once, the way an unplug would: the files sent
    /// stay, and what is left of the file under way is removed the next
    /// time the app takes hold of the watch ([`clean_up`]).
    pub fn halt(&self) {
        self.cancelled.stop();
        self.halted.stop();
    }

    /// A progress that shows `plan` as about to run: every file waiting.
    pub fn waiting(plan: &Plan) -> Progress {
        let progress = Progress::new();
        progress.update(|r| start(r, plan));
        progress
    }

    /// Shows the copy as refused because of `why`.
    pub(crate) fn refuse(&self, why: String) {
        self.update(|r| refuse(r, why));
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.is_stopped()
    }

    /// Shows the copy as waiting for the watch to come back.
    pub(crate) fn wait_for_watch(&self) {
        self.update(|r| {
            r.waiting_for_watch = true;
            settle(r);
        });
    }

    /// Shows the copy as going on after a break, and gives how many files
    /// are left to copy.
    pub(crate) fn went_on(&self) -> usize {
        let mut left = 0;
        self.update(|r| {
            r.waiting_for_watch = false;
            r.breaks += 1;
            left = r
                .items
                .iter()
                .flat_map(|i| &i.files)
                .filter(|f| f.step == Step::Waiting)
                .count();
            settle(r);
        });
        left
    }

    fn update(&self, change: impl FnOnce(&mut Report)) {
        let mut report = self.report.lock().unwrap();
        change(&mut report);
    }
}

/// Copies `picks` onto the watch held in `session`, keeping `progress` up
/// to date, and adds each file to the copy record in `store` as soon as it
/// is checked on the watch. Gives the result, which `progress` also holds.
/// A copy the watch went away from ends here; the app instead waits for the
/// watch and goes on ([`begin`], [`go_on`]).
pub fn run(
    library: &Library,
    picks: &[String],
    session: &mut dyn Session,
    store: &crate::store::Store,
    tools: &Tools,
    progress: &Progress,
) -> Report {
    let Some(plan) = begin(library, picks, session, store, tools, progress) else {
        return progress.report();
    };
    if let PartEnd::Cut(error) = go_on(&plan, session, store, tools, progress) {
        stop_cut(progress, &error);
    }
    progress.report()
}

/// How one part of a copy ended.
#[derive(Debug)]
pub(crate) enum PartEnd {
    /// The copy is over: done, cancelled, or stopped by the watch.
    Over,
    /// The watch went away (unplugged): the files left are still waiting,
    /// and the copy can go on once the watch is back.
    Cut(WatchError),
}

/// Starts a copy of `picks`: looks at the watch, plans, and shows the plan
/// as about to run in `progress`. `None` when it is refused (the reason is
/// in `progress`).
pub(crate) fn begin(
    library: &Library,
    picks: &[String],
    session: &mut dyn Session,
    store: &crate::store::Store,
    tools: &Tools,
    progress: &Progress,
) -> Option<Plan> {
    let stop = Stop::new();
    // A failed clean-up leaves the note of the send under way for the next
    // time; the look below tells whether the watch is there.
    let _ = clean_up(session, store, &stop);
    let planned = look(session, &stop)
        .map_err(|e| e.to_string())
        .and_then(|now| {
            plan(library, picks, &now, &store.kept(), tools).map_err(|e| e.to_string())
        });
    let plan = match planned {
        Ok(plan) => plan,
        Err(why) => {
            progress.update(|r| refuse(r, why));
            return None;
        }
    };
    if !plan.fits {
        progress.update(|r| refuse(r, plan.message.clone()));
        return None;
    }
    progress.update(|r| start(r, &plan));
    // A list found on the watch with exactly a playlist's tracks becomes
    // this program's own, so a later change can replace it (spec PC8).
    for playlist in plan.playlists.iter().filter(|p| p.adopt) {
        let list = crate::store::WrittenList {
            watch_path: playlist.watch_path.clone(),
            playlist_id: playlist.id.clone(),
            written_at: now_secs(),
        };
        if let Err(error) = store.add_list(&list) {
            crate::log::stderr_line(&format!("gmm: cannot keep the record of lists: {error}"));
        }
    }
    Some(plan)
}

/// Whether the watch went away with `error`, so a copy can wait for it.
pub(crate) fn is_cut(error: &WatchError) -> bool {
    matches!(error, WatchError::Unplugged | WatchError::NoWatch)
}

/// Copies what is still waiting of `plan` (begun with [`begin`]): its files
/// not copied yet, then the lists. Ends the copy, unless the watch went
/// away: then the file it was on is waiting again.
pub(crate) fn go_on(
    plan: &Plan,
    session: &mut dyn Session,
    store: &crate::store::Store,
    tools: &Tools,
    progress: &Progress,
) -> PartEnd {
    let stop = progress.halted.clone();
    crate::convert::remove_left_over(&tools.temp_folder);
    let _ = clean_up(session, store, &stop);
    let waiting = progress.report();
    let is_waiting = |at: At| {
        waiting
            .items
            .get(at.item)
            .and_then(|i| i.files.get(at.file))
            .is_some_and(|f| f.step == Step::Waiting)
    };
    let mut copier = Copier {
        session,
        store,
        progress,
        tools,
        stop,
        folders: HashMap::new(),
    };
    let mut end = RunState::Done;
    'items: for (item, planned) in plan.items.iter().enumerate() {
        for (file, planned_file) in planned.files.iter().enumerate() {
            let at = At { item, file };
            if !matches!(planned_file.action, Action::Copy | Action::Convert) || !is_waiting(at) {
                continue;
            }
            if progress.is_cancelled() {
                progress.update(|r| {
                    for file in r.items.iter_mut().flat_map(|i| &mut i.files) {
                        if file.step == Step::Waiting {
                            file.step = Step::NotCopied;
                        }
                    }
                });
                end = RunState::Cancelled;
                break 'items;
            }
            if let Err(broke) = copier.copy_file(planned.kind, planned_file, at) {
                if is_cut(&broke) {
                    // Sent again from the start once the watch is back; the
                    // part it got is removed when the watch is opened.
                    progress.update(|r| {
                        let file = &mut r.items[at.item].files[at.file];
                        file.step = Step::Waiting;
                        file.why = None;
                        settle(r);
                    });
                    return PartEnd::Cut(broke);
                }
                stop_cut(progress, &broke);
                return PartEnd::Over;
            }
        }
    }
    if end == RunState::Done {
        end = match copier.write_lists(plan) {
            Ok(end) => end,
            Err(broke) if is_cut(&broke) => return PartEnd::Cut(broke),
            Err(broke) => {
                stop_cut(progress, &broke);
                return PartEnd::Over;
            }
        };
    } else {
        progress.update(|r| not_written(r, "the copy was cancelled before the playlist", false));
    }
    progress.update(|r| {
        r.state = end;
        settle(r);
    });
    PartEnd::Over
}

/// Ends a copy that waits for the watch as cancelled: what is still
/// waiting is not copied, and its lists are not written.
pub(crate) fn cancel_waiting(progress: &Progress) {
    progress.update(|r| {
        for file in r.items.iter_mut().flat_map(|i| &mut i.files) {
            if file.step == Step::Waiting {
                file.step = Step::NotCopied;
            }
        }
        not_written(r, "the copy was cancelled before the playlist", false);
        r.waiting_for_watch = false;
        r.state = RunState::Cancelled;
        settle(r);
    });
}

/// Ends a copy the watch went away from (or that it broke off otherwise)
/// as stopped: the files still waiting failed with the reason, and the
/// lists still waiting are not written.
pub(crate) fn stop_cut(progress: &Progress, error: &WatchError) {
    let why = reason(error);
    progress.update(|r| {
        for file in r.items.iter_mut().flat_map(|i| &mut i.files) {
            if file.step == Step::Waiting {
                file.step = Step::Failed;
                file.why = Some(why.clone());
            }
        }
        r.reason = Some(error.to_string());
        not_written(r, "the copy broke off before the playlist", true);
        r.waiting_for_watch = false;
        r.state = RunState::Stopped;
        settle(r);
    });
}

/// Marks every list still waiting as not written because of `why`.
fn not_written(report: &mut Report, why: &str, retry: bool) {
    for playlist in &mut report.playlists {
        if matches!(playlist.list, ListStep::Waiting | ListStep::Writing) {
            playlist.list = ListStep::NotWritten;
            playlist.why = Some(why.to_string());
            playlist.retry = retry;
        }
    }
}

/// How writing one list ended.
pub(crate) enum ListEnd {
    Written,
    /// The titles of the tracks the watch dropped, and how many lines.
    Dropped(Vec<String>, usize),
    NotChecked,
    NotWritten(String),
}

/// Settles a send that was under way when the program last let go of the
/// watch (cut off by an unplug, or the program ended before it noted the
/// end). The copy does this first; the app also does it whenever it takes
/// hold of the watch. What is at the noted path decides:
///
/// - nothing: the name is never used again;
/// - a file of exactly the full size: it arrived whole, so it is kept and
///   goes into the copy record;
/// - a smaller file: the part a cut-off send left, so it is removed and its
///   name never used again;
/// - a larger file, a folder, or any file when the note has no size (an
///   older state file): not this program's part, so it is left alone.
pub fn clean_up(
    session: &mut dyn Session,
    store: &crate::store::Store,
    stop: &Stop,
) -> Result<(), WatchError> {
    let Some(sending) = store.sending_now() else {
        return Ok(());
    };
    if sending.list {
        // A list this program was sending: whatever is at its path is its
        // own, since it is sent only under a free name. Its size says
        // nothing, as the watch rewrites a list. It is removed, and the next
        // copy of its playlist writes it again under the same name. Only
        // ever a list name directly in the music folder, where this program
        // writes lists: a damaged state file must not remove anything else.
        if is_list_path(&sending.watch_path)
            && let Some(object) = find(session, &sending.watch_path, stop)?
            && !object.is_folder
        {
            session.delete(object.handle, stop)?;
        }
        if let Err(error) = store.end_send(&sending.watch_path, SendEnd::LeftAlone) {
            crate::log::stderr_line(&format!("gmm: cannot keep the copy record: {error}"));
        }
        return Ok(());
    }
    let end = match find(session, &sending.watch_path, stop)? {
        None => SendEnd::Gone,
        // Never a list by the rule for audio: a list's size changes when
        // the watch rewrites it.
        Some(_) if crate::watch::playlist::is_list_name(&sending.watch_path) => SendEnd::LeftAlone,
        Some(object) if object.is_folder => SendEnd::LeftAlone,
        Some(object) => match (sending.size, &sending.library_id) {
            (Some(size), Some(library_id)) if object.size == size => SendEnd::Copied(Copied {
                library_id: library_id.clone(),
                watch_path: sending.watch_path.clone(),
                size,
                copied_at: now_secs(),
            }),
            (Some(size), _) if object.size < size => {
                session.delete(object.handle, stop)?;
                SendEnd::Gone
            }
            _ => SendEnd::LeftAlone,
        },
    };
    if let Err(error) = store.end_send(&sending.watch_path, end) {
        crate::log::stderr_line(&format!("gmm: cannot keep the copy record: {error}"));
    }
    Ok(())
}

/// Whether `path` (from the top of the watch) is a list name directly in
/// the watch's music folder, such as `Music/Road Trip.m3u8`.
fn is_list_path(path: &str) -> bool {
    match path.split_once('/') {
        Some((top, name)) => {
            top.eq_ignore_ascii_case("music")
                && !name.contains('/')
                && crate::watch::playlist::is_list_name(name)
        }
        None => false,
    }
}

/// The file or folder at `path` (folders by `/`) on the watch, names
/// compared without regard to case.
pub(crate) fn find(
    session: &mut dyn Session,
    path: &str,
    stop: &Stop,
) -> Result<Option<Object>, WatchError> {
    let mut handle = Handle::TOP;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        let found = session
            .list(handle, stop)?
            .into_iter()
            .find(|o| (last || o.is_folder) && o.name.to_lowercase() == part.to_lowercase());
        match found {
            Some(object) if last => return Ok(Some(object)),
            Some(object) => handle = object.handle,
            None => return Ok(None),
        }
    }
    Ok(None)
}

/// Where a file is in the report.
#[derive(Clone, Copy)]
struct At {
    item: usize,
    file: usize,
}

/// The run's working state.
struct Copier<'a> {
    session: &'a mut dyn Session,
    store: &'a crate::store::Store,
    progress: &'a Progress,
    tools: &'a Tools,
    stop: Stop,
    /// Folders found or made so far, by their path in lower case.
    folders: HashMap<String, (Handle, String)>,
}

impl Copier<'_> {
    fn set(&self, at: At, step: Step, why: Option<String>) {
        self.progress.update(|r| {
            let file = &mut r.items[at.item].files[at.file];
            file.step = step;
            file.why = why;
            settle(r);
        });
    }

    /// Copies one file: into its folder, under a free name, then checks it
    /// by listing. Fails with the watch's error when the watch is gone or
    /// stopped answering: then the run cannot go on.
    fn copy_file(&mut self, kind: Kind, planned: &PlannedFile, at: At) -> Result<(), WatchError> {
        let first = if planned.action == Action::Convert {
            Step::Converting
        } else {
            Step::Copying
        };
        self.set(at, first, None);
        match self.send_and_check(kind, planned, at) {
            Ok(watch_path) => {
                self.progress.update(|r| {
                    let file = &mut r.items[at.item].files[at.file];
                    file.step = Step::Done;
                    file.watch_path = Some(watch_path);
                    r.totals.files_done += 1;
                    settle(r);
                });
                Ok(())
            }
            Err(Failure { why, breaks }) => {
                self.set(at, Step::Failed, Some(why));
                breaks.map_or(Ok(()), Err)
            }
        }
    }

    fn send_and_check(
        &mut self,
        kind: Kind,
        planned: &PlannedFile,
        at: At,
    ) -> Result<String, Failure> {
        let prepared = self.prepare(kind, planned, at)?;
        let unreadable =
            |e: std::io::Error| Failure::file(format!("cannot read the library file: {e}"));
        let mut source = std::fs::File::open(prepared.path()).map_err(unreadable)?;
        let size = source.metadata().map_err(unreadable)?.len();
        if size != planned.size {
            // A converted file's real size replaces the estimate.
            self.progress.update(|r| {
                r.totals.bytes = (r.totals.bytes + size).saturating_sub(planned.size);
                r.items[at.item].files[at.file].size = size;
            });
        }
        if prepared.temp.is_some() {
            // The plan's fit check used an estimate: check the real size.
            let free = self.session.space(&self.stop)?.free;
            // The watch takes it in whole steps, as the plan counted it.
            let needed = on_watch_size(size);
            if needed > free {
                let once = if planned.action == Action::Convert {
                    " once converted"
                } else {
                    ""
                };
                return Err(Failure::file(format!(
                    "does not fit on the watch{once}: {} needed, {} free",
                    size_text(needed),
                    size_text(free)
                )));
            }
        }
        self.set(at, Step::Copying, None);
        let (folder, folder_path) = self.folder(kind, &planned.folders)?;
        let name = safe_file_name(&prepared.name);
        let listed = self.session.list(folder, &self.stop)?;
        let taken: std::collections::HashSet<String> =
            listed.iter().map(|o| o.name.to_lowercase()).collect();
        let kept = self.store.kept();
        let name = free_name(&name, |candidate| {
            taken.contains(&candidate.to_lowercase())
                || kept.was_deleted(&format!("{folder_path}/{candidate}"))
        });
        let watch_path = format!("{folder_path}/{name}");
        let sending = Sending {
            watch_path: watch_path.clone(),
            library_id: Some(planned.id.clone()),
            size: Some(size),
            list: false,
        };
        if let Err(error) = self.store.begin_send(&sending) {
            return Err(Failure::file(format!(
                "cannot keep the copy record, so nothing was sent: {error}"
            )));
        }
        if let Err(error) = self
            .session
            .send(folder, &name, size, &mut source, &self.stop)
        {
            if !matches!(error, WatchError::Unplugged | WatchError::NoWatch) {
                // Removes what the send may have left. When the watch is
                // gone, the send under way stays noted for `clean_up`.
                let _ = clean_up(self.session, self.store, &self.stop);
            }
            return Err(error.into());
        }
        self.progress.update(|r| r.totals.bytes_done += size);
        self.set(at, Step::Checking, None);
        let listed = self.session.list(folder, &self.stop)?;
        match listed.iter().find(|o| o.name == name && !o.is_folder) {
            Some(object) if object.size == size => {}
            Some(object) => {
                let why = format!(
                    "the file on the watch has the wrong size ({} of {size} bytes)",
                    object.size
                );
                // Left on the watch only if the delete fails: then the
                // record of the send under way lets a later look remove it.
                if let Err(error) = self.session.delete(object.handle, &self.stop) {
                    return Err(Failure {
                        why: format!("{why}, and could not be removed: {}", reason(&error)),
                        breaks: breaks(&error).then_some(error),
                    });
                }
                self.note(&watch_path, SendEnd::Gone);
                return Err(Failure::file(why));
            }
            None => {
                self.note(&watch_path, SendEnd::Gone);
                return Err(Failure::file("the file did not arrive on the watch"));
            }
        }
        self.note(
            &watch_path,
            SendEnd::Copied(Copied {
                library_id: planned.id.clone(),
                watch_path: watch_path.clone(),
                size,
                copied_at: now_secs(),
            }),
        );
        Ok(watch_path)
    }

    /// What to send for `planned`, a file of `kind`: a temp file converted
    /// from it, a temp copy of it with its kind as its genre, or the library
    /// file as it is.
    fn prepare(&self, kind: Kind, planned: &PlannedFile, at: At) -> Result<Prepared, Failure> {
        let file_name = planned
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let genre = kind_genre(kind);
        let as_it_is = |temp: Option<TempFile>| Prepared {
            name: file_name.clone(),
            library_file: planned.path.clone(),
            temp,
        };
        if planned.action == Action::Convert {
            let temp = TempFile::new(&self.tools.temp_folder, "mp3").map_err(|e| {
                Failure::file(format!("cannot make a temp file to convert into: {e}"))
            })?;
            self.tools
                .converter
                .to_mp3(&planned.path, genre, &temp)
                .map_err(|why| Failure::file(format!("could not convert it: {why}")))?;
            let (stem, _) = split_extension(&file_name);
            return Ok(Prepared {
                name: format!("{stem}.mp3"),
                library_file: planned.path.clone(),
                temp: Some(temp),
            });
        }
        // Sent as it is: on the real watch a file under an audio name whose
        // bytes are not audio is kept as an object nobody can list or
        // delete, so it is never sent.
        if !crate::library::tags::reads_as_audio(&planned.path, &planned.format) {
            return self
                .repair(planned, genre, at)
                .map(|temp| as_it_is(Some(temp)));
        }
        let Some(genre) = genre else {
            return Ok(as_it_is(None));
        };
        match crate::convert::with_genre(
            &self.tools.converter,
            &planned.path,
            &planned.format,
            genre,
            &self.tools.temp_folder,
        ) {
            Ok(temp) => Ok(as_it_is(temp)),
            Err(why) => {
                // The kind tag helps the watch file it; without it the file
                // still lands in the folder for its kind.
                crate::log::stderr_line(&format!(
                    "gmm: sending {} without the kind tag: {why}",
                    planned.path.display()
                ));
                Ok(as_it_is(None))
            }
        }
    }

    /// A file that would be sent as it is but does not read as audio: a real
    /// song with a damaged tag or container reads again once ffmpeg has
    /// rewritten it without re-encoding. The result is checked the same way
    /// and sent from a temp file; anything else is never sent. Shown as
    /// converting while ffmpeg runs.
    fn repair(
        &self,
        planned: &PlannedFile,
        genre: Option<&str>,
        at: At,
    ) -> Result<TempFile, Failure> {
        if self.tools.converter.ffmpeg().is_none() {
            return Err(Failure::file(NOT_AUDIO));
        }
        self.set(at, Step::Converting, None);
        let extension = planned
            .path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let temp = TempFile::new(&self.tools.temp_folder, &extension)
            .map_err(|e| Failure::file(format!("cannot make a temp file to repair into: {e}")))?;
        let repaired = self
            .tools
            .converter
            .repair(&planned.path, &planned.format, genre, &temp)
            .map_err(|why| {
                crate::log::stderr_line(&format!(
                    "gmm: cannot repair {}: {why}",
                    planned.path.display()
                ));
            })
            .is_ok()
            && crate::library::tags::reads_as_audio(temp.path(), &planned.format);
        if repaired {
            Ok(temp)
        } else {
            Err(Failure::file(DAMAGED))
        }
    }

    fn set_list(&self, at: usize, change: impl FnOnce(&mut PlaylistReport)) {
        self.progress.update(|r| {
            change(&mut r.playlists[at]);
            settle(r);
        });
    }

    /// Writes the lists of the planned playlists, after their tracks
    /// (spec PC2 to PC4). Gives how the copy ends: done, cancelled, or
    /// stopped when the watch went away.
    fn write_lists(&mut self, plan: &Plan) -> Result<RunState, WatchError> {
        for (at, planned) in plan.playlists.iter().enumerate() {
            // Only the lists still waiting: a part before this one may have
            // written some already.
            let waiting = self.progress.report().playlists[at].list == ListStep::Waiting;
            if !matches!(planned.list, ListAction::Write | ListAction::Replace) || !waiting {
                continue;
            }
            if self.progress.is_cancelled() {
                self.progress.update(|r| {
                    not_written(r, "the copy was cancelled before the playlist", false)
                });
                return Ok(RunState::Cancelled);
            }
            // Each track entry that is on the watch now, in order, as the
            // file it is there.
            let report = self.progress.report();
            let files: HashMap<&str, &FileReport> = report
                .items
                .iter()
                .flat_map(|i| &i.files)
                .map(|f| (f.id.as_str(), f))
                .collect();
            let mut lines: Vec<(String, String)> = Vec::new();
            let mut failed: Vec<String> = Vec::new();
            // Retry can help a track that failed, not one that needs
            // converting while there is no ffmpeg.
            let mut retry = false;
            for entry in &planned.list_entries {
                let file = files.get(entry.id.as_str());
                let copied = file
                    .filter(|f| f.step == Step::Done)
                    .and_then(|f| f.watch_path.clone());
                match entry.before.clone().or(copied) {
                    Some(path) => lines.push((path, entry.title.clone())),
                    None => {
                        retry |= file.is_some_and(|f| f.step == Step::Failed);
                        if !failed.contains(&entry.title) {
                            failed.push(entry.title.clone());
                        }
                    }
                }
            }
            let in_list = lines.len();
            self.set_list(at, |p| {
                p.failed = failed;
                p.in_list = in_list;
                p.retry = retry;
            });
            if lines.is_empty() {
                self.set_list(at, |p| {
                    p.list = ListStep::NotWritten;
                    p.why = Some("none of its tracks is on the watch".to_string());
                });
                continue;
            }
            self.set_list(at, |p| p.list = ListStep::Writing);
            let (end, broke) = match self.write_list(at, planned, &lines) {
                Ok(end) => (end, None),
                Err((end, error)) => (end, Some(error)),
            };
            let sent = !matches!(end, ListEnd::NotWritten(_));
            if let Some(error) = broke {
                // Written again once the watch is back, unless it was sent
                // already (then it is this program's own, not checked).
                self.set_list(at, |p| {
                    if sent {
                        p.list = ListStep::NotChecked;
                        p.why = Some("it could not be read back to check it".to_string());
                    } else {
                        p.list = ListStep::Waiting;
                    }
                });
                return Err(error);
            }
            self.set_list(at, |p| match end {
                ListEnd::Written => p.list = ListStep::Written,
                ListEnd::Dropped(dropped, dropped_lines) => {
                    p.list = ListStep::Written;
                    p.in_list = p.in_list.saturating_sub(dropped_lines);
                    p.dropped = dropped;
                }
                ListEnd::NotChecked => {
                    p.list = ListStep::NotChecked;
                    p.why = Some("it could not be read back to check it".to_string());
                }
                ListEnd::NotWritten(why) => {
                    p.list = ListStep::NotWritten;
                    p.why = Some(why);
                    p.retry = true;
                }
            });
        }
        Ok(RunState::Done)
    }

    /// Writes one list in the music folder (see [`write_list`]), and shows
    /// it as being checked once it is sent.
    fn write_list(
        &mut self,
        at: usize,
        planned: &PlannedPlaylist,
        lines: &[(String, String)],
    ) -> Result<ListEnd, (ListEnd, WatchError)> {
        let music = self
            .folder(Kind::Music, &[])
            .map_err(|error| (ListEnd::NotWritten(reason(&error)), error))?;
        let progress = self.progress;
        let list = ListToWrite {
            playlist_id: &planned.id,
            name: &planned.name,
            replaces: planned.replaces.as_deref(),
        };
        write_list(
            self.session,
            self.store,
            self.tools.list_check,
            &self.stop,
            music,
            &list,
            lines,
            |watch_path| {
                progress.update(|r| {
                    let p = &mut r.playlists[at];
                    p.list = ListStep::Checking;
                    p.watch_path = watch_path.to_string();
                    settle(r);
                })
            },
        )
    }

    /// Keeps how a send ended. A state file that cannot be written does not
    /// stop the copy: the file on the watch still matches by its tags.
    fn note(&self, watch_path: &str, end: SendEnd) {
        note(self.store, watch_path, end);
    }

    /// The folder for `kind` and `folders` below it, made where missing.
    /// Names that differ only in case are the same folder, as on the watch.
    fn folder(&mut self, kind: Kind, folders: &[String]) -> Result<(Handle, String), WatchError> {
        let mut handle = Handle::TOP;
        let mut path = String::new();
        let names = std::iter::once(kind_folder(kind).to_string())
            .chain(folders.iter().map(|f| safe_folder_name(f)));
        for name in names {
            let wanted = if path.is_empty() {
                name
            } else {
                format!("{path}/{name}")
            };
            let key = wanted.to_lowercase();
            if let Some((known, real)) = self.folders.get(&key) {
                (handle, path) = (*known, real.clone());
                continue;
            }
            let leaf = wanted.rsplit('/').next().unwrap_or(&wanted).to_string();
            let listed = self.session.list(handle, &self.stop)?;
            let found = listed
                .into_iter()
                .find(|o| o.is_folder && o.name.to_lowercase() == leaf.to_lowercase());
            let (next, real_leaf) = match found {
                Some(object) => (object.handle, object.name),
                None => (self.session.create_folder(handle, &leaf, &self.stop)?, leaf),
            };
            let real = if path.is_empty() {
                real_leaf
            } else {
                format!("{path}/{real_leaf}")
            };
            self.folders.insert(key, (next, real.clone()));
            (handle, path) = (next, real);
        }
        Ok((handle, path))
    }
}

/// A list to write: for the playlist with this id and name, in place of
/// the list this program wrote at `replaces`, if any.
pub(crate) struct ListToWrite<'a> {
    pub playlist_id: &'a str,
    pub name: &'a str,
    pub replaces: Option<&'a str>,
}

/// Writes one list into the music folder `folder` (at `folder_path`):
/// deletes the one this program wrote before when it is replaced, sends the
/// new one under its name, calls `checking` with its path, and reads it back
/// (spec PC4, PC6). `lines` are the watch paths of its tracks in order, each
/// with its title. Fails with how it ended and the watch's error when the
/// copy (or the removal) cannot go on.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_list(
    session: &mut dyn Session,
    store: &crate::store::Store,
    check: ListCheck,
    stop: &Stop,
    (folder, folder_path): (Handle, String),
    list: &ListToWrite,
    lines: &[(String, String)],
    checking: impl FnOnce(&str),
) -> Result<ListEnd, (ListEnd, WatchError)> {
    let broken = |error: WatchError| (ListEnd::NotWritten(reason(&error)), error);
    let not_written = |why: String| Ok(ListEnd::NotWritten(why));
    if let Some(old) = list.replaces {
        // A part of the copy before a break may have removed it already.
        match find(session, old, stop) {
            Ok(Some(object)) if !object.is_folder => {
                // Only ever a list the record says this program wrote.
                if !store.kept().wrote_list(old) {
                    return not_written(
                        "a playlist of that name on the watch was not put there by this tool"
                            .to_string(),
                    );
                }
                if let Err(error) = session.delete(object.handle, stop) {
                    if breaks(&error) {
                        return Err(broken(error));
                    }
                    return not_written(format!(
                        "the old playlist could not be removed: {}",
                        reason(&error)
                    ));
                }
            }
            Ok(_) => {}
            Err(error) if breaks(&error) => return Err(broken(error)),
            Err(error) => return not_written(reason(&error)),
        }
        if let Err(error) = store.remove_list(old) {
            crate::log::stderr_line(&format!("gmm: cannot keep the record of lists: {error}"));
        }
    }
    let name = list_file_name(list.name);
    let listed = session.list(folder, stop).map_err(broken)?;
    if listed.iter().any(|o| o.name.eq_ignore_ascii_case(&name)) {
        return not_written(format!(
            "something named {name} is on the watch already, and it is left as it is"
        ));
    }
    let bytes: Vec<u8> = lines
        .iter()
        .map(|(path, _)| format!("{path}\n"))
        .collect::<String>()
        .into_bytes();
    let watch_path = format!("{folder_path}/{name}");
    let sending = Sending {
        watch_path: watch_path.clone(),
        library_id: Some(list.playlist_id.to_string()),
        size: Some(bytes.len() as u64),
        list: true,
    };
    if let Err(error) = store.begin_send(&sending) {
        return not_written(format!(
            "cannot keep the copy record, so nothing was sent: {error}"
        ));
    }
    let sent = session.send(
        folder,
        &name,
        bytes.len() as u64,
        &mut bytes.as_slice(),
        stop,
    );
    let handle = match sent {
        Ok(handle) => handle,
        Err(WatchError::Refused(crate::watch::Refusal::AlreadyThere)) => {
            note(store, &watch_path, SendEnd::LeftAlone);
            return not_written(format!(
                "something named {name} is on the watch already, and it is left as it is"
            ));
        }
        Err(error @ (WatchError::Unplugged | WatchError::NoWatch)) => {
            // The send under way stays noted for `clean_up`.
            return Err(broken(error));
        }
        Err(error) => {
            // Removes what the send may have left: its own.
            let _ = clean_up(session, store, stop);
            if breaks(&error) {
                return Err(broken(error));
            }
            return not_written(reason(&error));
        }
    };
    note(
        store,
        &watch_path,
        SendEnd::ListWritten(crate::store::WrittenList {
            watch_path: watch_path.clone(),
            playlist_id: list.playlist_id.to_string(),
            written_at: now_secs(),
        }),
    );
    checking(&watch_path);
    let agreed = match read_back(session, check, stop, handle, &bytes) {
        Ok(Some(agreed)) => agreed,
        Ok(None) => return Ok(ListEnd::NotChecked),
        Err(error) => return Err((ListEnd::NotChecked, error)),
    };
    // What the watch kept, matched to what was sent: lines it left out
    // are the tracks it dropped.
    let matcher = crate::watch::playlist::Matcher::new(lines.iter().map(|(path, _)| path.as_str()));
    let (kept, _) = matcher.content(&watch_path, &agreed);
    let mut kept = kept.iter().peekable();
    let mut dropped = Vec::new();
    let mut dropped_lines = 0;
    for (path, title) in lines {
        if kept.peek().is_some_and(|k| k.eq_ignore_ascii_case(path)) {
            kept.next();
            continue;
        }
        dropped_lines += 1;
        if !dropped.contains(title) {
            dropped.push(title.clone());
        }
    }
    if dropped.is_empty() {
        Ok(ListEnd::Written)
    } else {
        Ok(ListEnd::Dropped(dropped, dropped_lines))
    }
}

/// Reads the list at `handle` until two readings in a row agree and
/// differ from `sent`, the bytes that were sent: the watch has rewritten
/// it. Readings still as sent settle it only from the reading
/// [`ListCheck::as_sent_after`] on. The pause of `check`
/// goes between readings. `None` when it did not settle within its
/// limit; the watch's error when it went away or stopped answering.
fn read_back(
    session: &mut dyn Session,
    check: ListCheck,
    stop: &Stop,
    handle: Handle,
    sent: &[u8],
) -> Result<Option<Vec<u8>>, WatchError> {
    let start = std::time::Instant::now();
    let mut last: Option<Vec<u8>> = None;
    let mut readings: u32 = 0;
    loop {
        let mut bytes = Vec::new();
        let read = session.read(handle, &mut bytes, stop);
        readings = readings.saturating_add(1);
        match read {
            Ok(())
                if last.as_ref() == Some(&bytes)
                    && (bytes != sent || readings >= check.as_sent_after) =>
            {
                return Ok(Some(bytes));
            }
            Ok(()) => last = Some(bytes),
            // Refused, or broke off while the watch rewrites it.
            Err(WatchError::Refused(_)) => last = None,
            Err(error) => return Err(error),
        }
        if start.elapsed() >= check.limit {
            return Ok(None);
        }
        std::thread::sleep(check.pause);
    }
}

/// Keeps how a send ended. A state file that cannot be written does not
/// stop the copy: the file on the watch still matches by its tags.
fn note(store: &crate::store::Store, watch_path: &str, end: SendEnd) {
    if let Err(error) = store.end_send(watch_path, end) {
        crate::log::stderr_line(&format!("gmm: cannot keep the copy record: {error}"));
    }
}

/// What a file's send reads from: the library file, or a temp file made
/// from it, which is removed when this is dropped.
struct Prepared {
    /// The file name it gets on the watch, before it is made safe.
    name: String,
    library_file: PathBuf,
    temp: Option<TempFile>,
}

impl Prepared {
    fn path(&self) -> &std::path::Path {
        self.temp
            .as_ref()
            .map_or(self.library_file.as_path(), TempFile::path)
    }
}

/// The longest name the copy gives a file or folder on the watch, in
/// characters (all ASCII).
const NAME_LIMIT: usize = 100;

/// Characters kept in names besides ASCII letters and digits. Until the probe
/// says what the watch takes, the copy keeps to these.
const KEPT: &[char] = &[' ', '-', '_', '.', '(', ')', '&', '\'', ','];

/// `raw` with every character the watch may not take replaced by `_`, runs
/// of `_` or of spaces made one, no space or dot at either end, and at most
/// `limit` characters. Never empty.
fn safe(raw: &str, limit: usize) -> String {
    let mut name = String::new();
    for c in raw.chars() {
        let c = if c.is_ascii_alphanumeric() || KEPT.contains(&c) {
            c
        } else {
            '_'
        };
        if (c == '_' || c == ' ') && name.ends_with(c) {
            continue;
        }
        name.push(c);
    }
    let trim = |name: &str| name.trim_matches([' ', '.']).to_string();
    let mut name = trim(&name);
    if name.len() > limit {
        name = trim(&name[..limit]);
    }
    if name.is_empty() {
        "_".to_string()
    } else {
        name
    }
}

/// A folder name made safe for the watch.
fn safe_folder_name(raw: &str) -> String {
    safe(raw, NAME_LIMIT)
}

/// A file name made safe for the watch, keeping its extension (in lower
/// case) within the length limit.
pub(crate) fn safe_file_name(raw: &str) -> String {
    let (stem, extension) = split_extension(raw);
    if extension.is_empty() {
        return safe(stem, NAME_LIMIT);
    }
    let extension = safe(&extension.to_ascii_lowercase(), 10);
    format!(
        "{}.{extension}",
        safe(stem, NAME_LIMIT - 1 - extension.len())
    )
}

/// `wanted`, or else the first of `stem-2.ext`, `stem-3.ext`, ... that is not
/// `taken`, within the length limit.
fn free_name(wanted: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(wanted) {
        return wanted.to_string();
    }
    let (stem, extension) = split_extension(wanted);
    let extension = if extension.is_empty() {
        String::new()
    } else {
        format!(".{extension}")
    };
    (2u32..)
        .map(|n| {
            let suffix = format!("-{n}{extension}");
            let room = NAME_LIMIT.saturating_sub(suffix.len()).min(stem.len());
            format!("{}{suffix}", stem[..room].trim_end_matches([' ', '.']))
        })
        .find(|candidate| !taken(candidate))
        .expect("some number is free")
}

/// `name` as stem and extension; the extension is empty when there is none.
fn split_extension(name: &str) -> (&str, &str) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.trim().is_empty() && !extension.is_empty() => {
            (stem, extension)
        }
        _ => (name, ""),
    }
}

/// Why a file failed, and the watch's error when the run cannot go on.
struct Failure {
    why: String,
    breaks: Option<WatchError>,
}

impl Failure {
    /// This file failed; the run goes on.
    fn file(why: impl Into<String>) -> Failure {
        Failure {
            why: why.into(),
            breaks: None,
        }
    }
}

impl From<WatchError> for Failure {
    fn from(error: WatchError) -> Failure {
        Failure {
            why: reason(&error),
            breaks: breaks(&error).then_some(error),
        }
    }
}

/// Whether after `error` no other file can be copied either.
fn breaks(error: &WatchError) -> bool {
    !matches!(error, WatchError::Refused(_))
}

/// The watch's folder for each kind.
fn kind_folder(kind: Kind) -> &'static str {
    match kind {
        Kind::Music => "Music",
        Kind::Podcast => "Podcasts",
        Kind::Audiobook => "Audiobooks",
    }
}

/// Why a file failed, in words for the UI.
pub(crate) fn reason(error: &WatchError) -> String {
    match error {
        WatchError::NoWatch | WatchError::Unplugged => "the watch was unplugged".to_string(),
        WatchError::NotAnswering => "the watch stopped answering".to_string(),
        WatchError::NotOffering => "the watch is not offering its music storage".to_string(),
        WatchError::HeldElsewhere => "another program holds the watch".to_string(),
        WatchError::Stopped => "stopped".to_string(),
        WatchError::Refused(why) => format!("the watch refused: {why}"),
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The report at the start of a run of `plan`.
fn start(report: &mut Report, plan: &Plan) {
    *report = Report {
        state: RunState::Running,
        items: plan
            .items
            .iter()
            .map(|item| ItemReport {
                id: item.id.clone(),
                kind: item.kind,
                name: item.name.clone(),
                step: Step::Waiting,
                why: None,
                files: item
                    .files
                    .iter()
                    .map(|f| FileReport {
                        id: f.id.clone(),
                        title: f.title.clone(),
                        size: f.size,
                        step: match f.action {
                            Action::Copy | Action::Convert => Step::Waiting,
                            Action::AlreadyOnWatch => Step::AlreadyOnWatch,
                            Action::NeedsConverting => Step::NeedsConverting,
                        },
                        watch_path: None,
                        why: (f.action == Action::NeedsConverting).then(|| NO_FFMPEG.to_string()),
                    })
                    .collect(),
            })
            .collect(),
        totals: Totals {
            files: plan.files,
            files_done: 0,
            // The files' own sizes, which the sends count up to.
            bytes: plan
                .items
                .iter()
                .flat_map(|i| &i.files)
                .filter(|f| matches!(f.action, Action::Copy | Action::Convert))
                .map(|f| f.size)
                .sum(),
            bytes_done: 0,
        },
        playlists: plan
            .playlists
            .iter()
            .map(|p| PlaylistReport {
                id: p.id.clone(),
                name: p.name.clone(),
                watch_path: p.watch_path.clone(),
                entries: p.entries,
                tracks: p.tracks,
                in_list: if p.list == ListAction::AlreadyOnWatch {
                    p.tracks
                } else {
                    0
                },
                list: match p.list {
                    ListAction::Write | ListAction::Replace => ListStep::Waiting,
                    ListAction::AlreadyOnWatch => ListStep::AlreadyOnWatch,
                    ListAction::LeftOut => ListStep::LeftOut,
                },
                not_found: p.not_found.clone(),
                left_out: p.left_out.clone(),
                failed: Vec::new(),
                dropped: Vec::new(),
                why: p.why.clone(),
                warning: p.warning.clone(),
                line: String::new(),
                retry: false,
            })
            .collect(),
        ..Report::default()
    };
    settle(report);
}

/// Whether a file is one the run copies (or tried to).
fn is_copied(step: Step) -> bool {
    !matches!(step, Step::AlreadyOnWatch | Step::NeedsConverting)
}

/// An item's step, from its files' steps.
fn item_step(files: &[FileReport]) -> Step {
    let has = |step: Step| files.iter().any(|f| f.step == step);
    let copied: Vec<Step> = files
        .iter()
        .map(|f| f.step)
        .filter(|s| is_copied(*s))
        .collect();
    if copied.is_empty() {
        return if has(Step::NeedsConverting) {
            Step::NeedsConverting
        } else {
            Step::AlreadyOnWatch
        };
    }
    let all = |step: Step| copied.iter().all(|s| *s == step);
    if has(Step::Converting) {
        Step::Converting
    } else if has(Step::Copying) {
        Step::Copying
    } else if has(Step::Checking) {
        Step::Checking
    } else if all(Step::Waiting) {
        Step::Waiting
    } else if has(Step::Waiting) {
        // Some files are done, the next is about to go.
        Step::Copying
    } else if has(Step::Failed) {
        Step::Failed
    } else if has(Step::NotCopied) {
        Step::NotCopied
    } else {
        Step::Done
    }
}

/// Brings the item steps, the counts and the line in line with the files.
fn settle(report: &mut Report) {
    for item in &mut report.items {
        item.step = item_step(&item.files);
        // The reason of its first file in the same step: why it failed,
        // or why it was not copied.
        item.why = item
            .files
            .iter()
            .filter(|f| f.step == item.step)
            .find_map(|f| f.why.clone());
    }
    let with_copies = report
        .items
        .iter()
        .filter(|i| i.files.iter().any(|f| is_copied(f.step)));
    report.of = with_copies.clone().count();
    report.copied = with_copies.filter(|i| i.step == Step::Done).count();
    let any_done = report
        .items
        .iter()
        .any(|i| i.files.iter().any(|f| f.step == Step::Done));
    let any_list = report
        .playlists
        .iter()
        .any(|p| matches!(p.list, ListStep::Written | ListStep::NotChecked));
    report.unplug = (any_done || any_list).then(|| UNPLUG.to_string());
    for playlist in &mut report.playlists {
        playlist.line = playlist_line(playlist);
    }
    report.line = line(report);
}

/// `18 of 21 tracks; 3 not found. The playlist is on the watch.`
fn playlist_line(p: &PlaylistReport) -> String {
    if p.list == ListStep::LeftOut {
        return p.why.clone().unwrap_or_default();
    }
    // The noun follows the total: `1 of 1 track`, `2 of 4 tracks`.
    let mut line = format!(
        "{} of {}",
        p.in_list,
        count_text(p.entries, "track", "tracks")
    );
    line.push_str(&entries_left(p.not_found.len(), p.left_out.len()));
    if !p.failed.is_empty() {
        line.push_str(&format!("; {} not copied", p.failed.len()));
    }
    if !p.dropped.is_empty() {
        line.push_str(&format!("; {} dropped by the watch", p.dropped.len()));
    }
    let why = p.why.as_deref().unwrap_or_default();
    let end = match p.list {
        ListStep::Waiting => "Waiting for its tracks.".to_string(),
        ListStep::Writing => "Writing the playlist.".to_string(),
        ListStep::Checking => "Checking the playlist on the watch.".to_string(),
        ListStep::Written => "The playlist is on the watch.".to_string(),
        ListStep::NotChecked => {
            "The playlist was written, but it could not be checked.".to_string()
        }
        ListStep::AlreadyOnWatch => "Already on the watch.".to_string(),
        ListStep::NotWritten => format!("The playlist was not written: {why}."),
        ListStep::LeftOut => String::new(),
    };
    format!("{line}. {end}")
}

/// ` 1 playlist written.`, and so on for each outcome, or nothing.
fn playlists_line(report: &Report) -> String {
    let count = |steps: &[ListStep]| {
        report
            .playlists
            .iter()
            .filter(|p| steps.contains(&p.list))
            .count()
    };
    let mut line = String::new();
    for (steps, what) in [
        (&[ListStep::Written, ListStep::NotChecked][..], "written"),
        (&[ListStep::AlreadyOnWatch][..], "already on the watch"),
        (&[ListStep::NotWritten][..], "not written"),
        (&[ListStep::LeftOut][..], "left out"),
    ] {
        let n = count(steps);
        if n > 0 {
            line.push_str(&format!(
                " {} {what}.",
                count_text(n, "playlist", "playlists")
            ));
        }
    }
    line
}

/// `7 of 9 copied.`, with what was skipped and why.
fn line(report: &Report) -> String {
    let count = |step: Step| report.items.iter().filter(|i| i.step == step).count();
    let already = count(Step::AlreadyOnWatch);
    let converting = report
        .items
        .iter()
        .flat_map(|i| &i.files)
        .filter(|f| f.step == Step::NeedsConverting)
        .count();
    if report.waiting_for_watch {
        return WAITING_FOR_WATCH.to_string();
    }
    if report.state == RunState::Running {
        return format!("Copying: {} of {} copied.", report.copied, report.of);
    }
    let mut line = result_line(report, already, converting);
    if report.breaks > 0 {
        let times = if report.breaks == 1 { "time" } else { "times" };
        line.push_str(&format!(
            " The connection broke {} {times}; the copy went on by itself.",
            report.breaks
        ));
    }
    line
}

/// The line while a copy waits for the watch after a break.
const WAITING_FOR_WATCH: &str =
    "The connection to the watch broke. Waiting for the watch to come back.";

/// `7 of 9 copied.` and what was skipped, for a copy that is over.
fn result_line(report: &Report, already: usize, converting: usize) -> String {
    let playlists_already = report
        .playlists
        .iter()
        .all(|p| p.list == ListStep::AlreadyOnWatch);
    if report.of == 0
        && converting == 0
        && (already > 0 || !report.playlists.is_empty())
        && playlists_already
    {
        return "Nothing copied: everything picked is already on the watch.".to_string();
    }
    let mut line = if report.of == 0 {
        "Nothing copied.".to_string()
    } else {
        format!("{} of {} copied.", report.copied, report.of)
    };
    if already > 0 {
        line.push_str(&format!(" {already} already on the watch."));
    }
    if converting > 0 {
        let files = if converting == 1 {
            "file needs converting and was"
        } else {
            "files need converting and were"
        };
        line.push_str(&format!(
            " {converting} {files} not copied: ffmpeg was not found."
        ));
    }
    line.push_str(&playlists_line(report));
    line
}

fn refuse(report: &mut Report, why: String) {
    report.state = RunState::Refused;
    report.line = why.clone();
    report.reason = Some(why);
}
