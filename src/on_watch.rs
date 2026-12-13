//! Which library files are on the watch (spec F5), decided per file, and
//! which files on the watch have no match in the library (spec W2).

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::library::{AudioFile, Entry, Library, Playlist};
use crate::store::{Copied, Kept};
use crate::watch::{WatchFile, WatchPlaylist};

/// Whether a pick unit is on the watch: all of its files, some, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Placed {
    Yes,
    Partly,
    No,
}

/// The matches between the library and the files on the watch.
#[derive(Debug, Default)]
pub(crate) struct Matches {
    /// Library file ids that are on the watch, each with the paths of the
    /// watch files it matches, sorted.
    files: HashMap<String, Vec<String>>,
    /// Paths of watch files that match a library file.
    in_library: HashSet<String>,
}

/// Artist, album and title, compared without regard to case or the spaces
/// around them.
fn tag_key(artist: &str, album: &str, title: &str) -> (String, String, String) {
    let norm = |s: &str| s.trim().to_lowercase();
    (norm(artist), norm(album), norm(title))
}

/// A file name without its extension, in lower case, with only its letters
/// and digits: a copy may have changed case, spaces and punctuation to make
/// the name safe for the watch.
fn normalised_name(name: &str) -> String {
    let stem = match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    };
    stem.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Matches {
    /// Decides per library file, in this order: the copy record names a file
    /// at that path on the watch with the recorded size; else a watch file
    /// that gives artist, album and title has the same three; else a watch
    /// file that does not give them has the same normalised name and size.
    pub fn new(library: &Library, watch_files: &[WatchFile], copied: &[Copied]) -> Matches {
        Matches::of(library.files(), watch_files, copied)
    }

    /// Like [`Matches::new`], for `files`: such as the library's files and
    /// the tracks of playlists that lie outside the library. A file given
    /// twice is matched once.
    pub fn of<'a>(
        files: impl Iterator<Item = &'a AudioFile>,
        watch_files: &[WatchFile],
        copied: &[Copied],
    ) -> Matches {
        let by_path: HashMap<&str, &WatchFile> =
            watch_files.iter().map(|f| (f.path.as_str(), f)).collect();
        let mut by_record: HashMap<&str, Vec<&str>> = HashMap::new();
        for entry in copied {
            if by_path
                .get(entry.watch_path.as_str())
                .is_some_and(|f| f.size == entry.size)
            {
                by_record
                    .entry(&entry.library_id)
                    .or_default()
                    .push(&entry.watch_path);
            }
        }
        // Watch files that give artist, album and title match by those;
        // the others by name and size.
        let mut by_tags: HashMap<(String, String, String), Vec<&str>> = HashMap::new();
        let mut by_name: HashMap<(String, u64), Vec<&str>> = HashMap::new();
        for file in watch_files {
            if let (Some(artist), Some(album), Some(title)) =
                (&file.tags.artist, &file.tags.album, &file.tags.title)
            {
                by_tags
                    .entry(tag_key(artist, album, title))
                    .or_default()
                    .push(&file.path);
            } else {
                let name = file.path.rsplit('/').next().unwrap_or(&file.path);
                by_name
                    .entry((normalised_name(name), file.size))
                    .or_default()
                    .push(&file.path);
            }
        }
        let mut matches = Matches::default();
        for file in files {
            if matches.files.contains_key(&file.id) {
                continue;
            }
            let mut found: Vec<&str> = Vec::new();
            if let Some(paths) = by_record.get(file.id.as_str()) {
                found.extend(paths);
            } else if let (Some(artist), Some(album), Some(title)) =
                (&file.tags.artist, &file.tags.album, &file.tags.title)
                && let Some(paths) = by_tags.get(&tag_key(artist, album, title))
            {
                found.extend(paths);
            } else if let Some(name) = file.path.file_name()
                && let Some(paths) =
                    by_name.get(&(normalised_name(&name.to_string_lossy()), file.size))
            {
                found.extend(paths);
            }
            if !found.is_empty() {
                let mut paths: Vec<String> = found.into_iter().map(str::to_string).collect();
                paths.sort();
                paths.dedup();
                matches.in_library.extend(paths.iter().cloned());
                matches.files.insert(file.id.clone(), paths);
            }
        }
        matches
    }

    /// Whether the watch file at `path` matches a library file.
    pub fn in_library(&self, path: &str) -> bool {
        self.in_library.contains(path)
    }

    pub fn has(&self, file: &AudioFile) -> bool {
        self.files.contains_key(&file.id)
    }

    /// The paths of the watch files the file with id `id` matches, sorted:
    /// empty when it is not on the watch.
    pub fn watch_paths(&self, id: &str) -> &[String] {
        self.files.get(id).map_or(&[], Vec::as_slice)
    }

    /// The watch file that stands for the file with id `id`: of those it
    /// matches, the first by path.
    pub fn watch_path(&self, id: &str) -> Option<&str> {
        self.watch_paths(id).first().map(String::as_str)
    }

    /// How many of `files` are on the watch, and what that makes the unit.
    pub fn placed(&self, files: &[AudioFile]) -> (usize, Placed) {
        let on = files.iter().filter(|f| self.has(f)).count();
        let placed = if on == 0 {
            Placed::No
        } else if on == files.len() {
            Placed::Yes
        } else {
            Placed::Partly
        };
        (on, placed)
    }

    pub fn placed_one(&self, file: &AudioFile) -> Placed {
        if self.has(file) {
            Placed::Yes
        } else {
            Placed::No
        }
    }
}

/// Where a library playlist stands against the watch (spec PV2, PC7, PC8).
/// The watch path in each is the path of the list of its name found there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "state", content = "watch_path")]
pub(crate) enum PlaylistState {
    /// No list of its name is on the watch.
    NotOnWatch,
    /// A list of its name names the same tracks in the same order as the
    /// playlist's track entries have now, whoever wrote it.
    OnWatch(String),
    /// This program wrote the list of its name, and it differs (or cannot be
    /// read now). Only such a list is ever replaced.
    Changed(String),
    /// A list of its name is on the watch, differs (or cannot be read now),
    /// and this program did not write it: it is never touched.
    NameTaken(String),
}

/// The state of `playlist` against the lists on the watch (`watch_lists`),
/// the record of lists this program wrote (`written`), and `matches`, which
/// must cover the playlist's tracks.
///
/// A list "of its name" is a list directly in the watch's music folder whose
/// file name without its ending is the name the playlist gets on the watch
/// ([`crate::copy::list_file_name`]), without regard to case. When several
/// are there: one with the same tracks makes it on the watch; else a list
/// this program did not write makes the name taken; else it is changed.
///
/// A list that cannot be read now counts as differing: so a list this
/// program did not write is never replaced because it could not be read,
/// and one it wrote is written anew.
pub(crate) fn playlist_state(
    playlist: &Playlist,
    watch_lists: &[WatchPlaylist],
    written: &Kept,
    matches: &Matches,
) -> PlaylistState {
    let file_name = crate::copy::list_file_name(&playlist.name);
    let wanted = crate::watch::playlist::list_name(&file_name).to_lowercase();
    let of_its_name: Vec<&WatchPlaylist> = watch_lists
        .iter()
        .filter(|list| {
            let mut parts = list.path.split('/');
            let in_music = parts
                .next()
                .is_some_and(|top| top.eq_ignore_ascii_case("music"))
                && parts.next().is_some()
                && parts.next().is_none();
            in_music && list.name.to_lowercase() == wanted
        })
        .collect();
    let tracks: Vec<&str> = playlist
        .entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Track(file) => Some(file.id.as_str()),
            _ => None,
        })
        .collect();
    let same = |list: &WatchPlaylist| {
        list.content.readable
            && list.content.tracks.len() == tracks.len()
            && list.content.tracks.iter().zip(&tracks).all(|(line, id)| {
                matches
                    .watch_paths(id)
                    .iter()
                    .any(|path| path.eq_ignore_ascii_case(line))
            })
    };
    if let Some(list) = of_its_name.iter().find(|l| same(l)) {
        return PlaylistState::OnWatch(list.path.clone());
    }
    if let Some(list) = of_its_name.iter().find(|l| !written.wrote_list(&l.path)) {
        return PlaylistState::NameTaken(list.path.clone());
    }
    match of_its_name.first() {
        Some(list) => PlaylistState::Changed(list.path.clone()),
        None => PlaylistState::NotOnWatch,
    }
}
