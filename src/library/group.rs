//! Grouping the files of one library folder into pick units: albums and
//! loose tracks, shows with episodes, books.

use std::collections::BTreeMap;

use super::{Album, AudioFile, Book, Kind, Show, Unit};

/// An audio file with its path below the root it was found in.
pub(crate) struct Found {
    pub rel: String,
    pub file: AudioFile,
}

/// `kind:prefix/rel`. The id never holds the absolute path of the library
/// folder, so the same library mounted elsewhere gives the same ids.
pub(crate) fn id(kind: Kind, prefix: &str, rel: &str) -> String {
    let path = super::walk::join(prefix, rel);
    let path = if path.is_empty() { "." } else { &path };
    format!("{}:{path}", kind.word())
}

/// The unit a file at `rel` belongs to, by the same rules as [`units`]: the
/// album folder (or the loose track itself), the show folder, the book
/// folder (or the single-file book itself).
pub(crate) fn unit_key(kind: Kind, rel: &str) -> &str {
    match kind {
        Kind::Music => rel.rsplit_once('/').map_or(rel, |(folder, _)| folder),
        Kind::Podcast => rel.split_once('/').map_or("", |(first, _)| first),
        Kind::Audiobook => rel.split_once('/').map_or(rel, |(first, _)| first),
    }
}

/// Groups the files of one root by kind. `root_name` names a show made of
/// files directly in a podcast folder.
pub(crate) fn units(kind: Kind, prefix: &str, root_name: &str, found: Vec<Found>) -> Vec<Unit> {
    match kind {
        Kind::Music => music(prefix, found),
        Kind::Podcast => shows(prefix, root_name, found),
        Kind::Audiobook => books(prefix, found),
    }
}

/// One album per folder that directly holds tracks; files directly in the
/// music folder are loose tracks.
fn music(prefix: &str, found: Vec<Found>) -> Vec<Unit> {
    let mut albums: BTreeMap<String, Vec<AudioFile>> = BTreeMap::new();
    let mut loose = Vec::new();
    for f in found {
        match f.rel.rsplit_once('/') {
            Some((folder, _)) => albums.entry(folder.to_string()).or_default().push(f.file),
            None => loose.push(Unit::Track(f.file)),
        }
    }
    let albums = albums.into_iter().map(|(folder, mut tracks)| {
        // Disc and track number when the tags have them, numbered tracks
        // first, then by file name.
        let key = |t: &AudioFile| {
            (
                t.tags.disc.unwrap_or(1),
                t.tags.number.is_none(),
                t.tags.number,
                t.path.clone(),
            )
        };
        tracks.sort_by_cached_key(key);
        let folder_name = folder.rsplit('/').next().unwrap_or(&folder).to_string();
        let name = agreed(tracks.iter().map(|t| t.tags.album.as_deref())).unwrap_or(folder_name);
        let (artist, artists_mixed) = artist_of(&tracks);
        Unit::Album(Album {
            id: id(Kind::Music, prefix, &folder),
            name,
            artist,
            artists_mixed,
            tracks,
        })
    });
    albums.chain(loose).collect()
}

/// One show per folder in the podcast folder, with every episode below it,
/// newest first. Files directly in the podcast folder make one show named
/// after that folder.
fn shows(prefix: &str, root_name: &str, found: Vec<Found>) -> Vec<Unit> {
    let mut shows: BTreeMap<String, Vec<AudioFile>> = BTreeMap::new();
    for f in found {
        let show = f.rel.split_once('/').map_or("", |(first, _)| first);
        shows.entry(show.to_string()).or_default().push(f.file);
    }
    shows
        .into_iter()
        .map(|(folder, mut episodes)| {
            episodes.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.path.cmp(&b.path)));
            let folder_name = if folder.is_empty() {
                root_name.to_string()
            } else {
                folder.clone()
            };
            let name =
                agreed(episodes.iter().map(|e| e.tags.album.as_deref())).unwrap_or(folder_name);
            Unit::Show(Show {
                id: id(Kind::Podcast, prefix, &folder),
                name,
                episodes,
            })
        })
        .collect()
}

/// One book per folder in the audiobook folder, with every file below it,
/// and one per file directly in it.
fn books(prefix: &str, found: Vec<Found>) -> Vec<Unit> {
    let mut books: BTreeMap<String, (bool, Vec<AudioFile>)> = BTreeMap::new();
    for f in found {
        let (book, single_file) = match f.rel.split_once('/') {
            Some((first, _)) => (first.to_string(), false),
            None => (f.rel.clone(), true),
        };
        let entry = books.entry(book).or_default();
        entry.0 = single_file;
        entry.1.push(f.file);
    }
    books
        .into_iter()
        .map(|(rel, (single_file, mut files))| {
            files.sort_by(|a, b| a.path.cmp(&b.path));
            let fallback = if single_file {
                files[0].title.clone()
            } else {
                rel.clone()
            };
            let title = agreed(files.iter().map(|f| f.tags.album.as_deref())).unwrap_or(fallback);
            let (author, authors_mixed) = artist_of(&files);
            Unit::Book(Book {
                id: id(Kind::Audiobook, prefix, &rel),
                title,
                author,
                authors_mixed,
                files,
            })
        })
        .collect()
}

/// The album artist, else the artist all files agree on. `true` when the
/// files name different artists.
fn artist_of(files: &[AudioFile]) -> (Option<String>, bool) {
    if let Some(artist) = agreed(files.iter().map(|f| f.tags.album_artist.as_deref())) {
        return (Some(artist), false);
    }
    if let Some(artist) = agreed(files.iter().map(|f| f.tags.artist.as_deref())) {
        return (Some(artist), false);
    }
    let any = files
        .iter()
        .any(|f| f.tags.artist.is_some() || f.tags.album_artist.is_some());
    (None, any)
}

/// The value every file that has one agrees on.
fn agreed<'a>(values: impl Iterator<Item = Option<&'a str>>) -> Option<String> {
    let mut seen: Option<&str> = None;
    for value in values.flatten() {
        match seen {
            None => seen = Some(value),
            Some(s) if s == value => {}
            Some(_) => return None,
        }
    }
    seen.map(str::to_string)
}
