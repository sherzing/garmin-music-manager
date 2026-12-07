//! Which library files are on the watch (spec F5), decided per file, and
//! which files on the watch have no match in the library (spec W2).

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::library::{AudioFile, Library};
use crate::store::Copied;
use crate::watch::WatchFile;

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
    /// Library file ids that are on the watch.
    files: HashSet<String>,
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
        for file in library.files() {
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
                matches.files.insert(file.id.clone());
                matches
                    .in_library
                    .extend(found.into_iter().map(str::to_string));
            }
        }
        matches
    }

    /// Whether the watch file at `path` matches a library file.
    pub fn in_library(&self, path: &str) -> bool {
        self.in_library.contains(path)
    }

    pub fn has(&self, file: &AudioFile) -> bool {
        self.files.contains(&file.id)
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
