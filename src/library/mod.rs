//! The library: the audio files in the folders the dotfile names, as pick
//! units (albums, loose tracks, shows with their episodes, books).

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use playlist::{Entry, Playlist, PlaylistFolder};
pub use scan::{PUBLISH_EVERY, Progress, ScanEvent, scan, scan_observed, scan_publishing};
pub use search::Hit;

use crate::config::LibraryConfig;

mod cache;
mod group;
mod playlist;
mod scan;
mod search;
pub(crate) mod tags;
mod walk;

/// Whether an item is music, a podcast or an audiobook.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Music,
    Podcast,
    Audiobook,
}

/// The tags read from a file. Empty when the file has none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub number: Option<u32>,
    pub disc: Option<u32>,
}

/// One audio file in the library: a track, an episode, or a file of a book.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioFile {
    pub id: String,
    pub path: PathBuf,
    /// The title tag, else the file name without its extension.
    pub title: String,
    pub tags: Tags,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: i64,
    /// The file extension in lower case, or `alac` for Apple Lossless.
    pub format: String,
    /// The watch cannot play this format as it is.
    pub needs_converting: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub artist: Option<String>,
    pub artists_mixed: bool,
    pub tracks: Vec<AudioFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Show {
    pub id: String,
    pub name: String,
    /// Newest first.
    pub episodes: Vec<AudioFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub id: String,
    pub title: String,
    pub author: Option<String>,
    pub authors_mixed: bool,
    pub files: Vec<AudioFile>,
}

/// What the user picks: an album, a loose track, a show's episodes, a book.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unit {
    Album(Album),
    Track(AudioFile),
    Show(Show),
    Book(Book),
}

/// A library folder from the dotfile, with what its scan found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    /// As the dotfile names it, with `~` expanded.
    pub path: PathBuf,
    pub kind: Kind,
    /// `None` while the scan has not got to it yet.
    pub reachable: Option<bool>,
    units: Vec<Unit>,
}

/// The scan result: the library folders and the pick units in them, and
/// the playlist folders with their playlists.
///
/// Playlists are kept apart from the pick units on purpose: [`Library::units`],
/// [`Library::unit`], [`Library::search`] and [`Library::files`] never give a
/// playlist or a track that is only in a playlist, so the listing, the
/// search and the copy do not see them until they are built for it.
#[derive(Clone, Debug, Default)]
pub struct Library {
    folders: Vec<Folder>,
    playlist_folders: Vec<PlaylistFolder>,
    /// Sorted by id.
    playlists: Vec<Playlist>,
    /// Playlist id to its place in `playlists`.
    playlist_by_id: HashMap<String, usize>,
    /// (folder, unit) in listing order.
    order: Vec<(usize, usize)>,
    /// Unit id to (folder, unit).
    by_id: HashMap<String, (usize, usize)>,
    /// The search text of each unit, in listing order.
    search: Vec<search::UnitText>,
}

impl Library {
    fn new(folders: Vec<Folder>) -> Library {
        let mut order: Vec<(usize, usize)> = folders
            .iter()
            .enumerate()
            .flat_map(|(f, folder)| (0..folder.units.len()).map(move |u| (f, u)))
            .collect();
        order.sort_by_cached_key(|&(f, u)| {
            let unit = &folders[f].units[u];
            (unit.kind(), unit.id().to_lowercase())
        });
        let mut by_id = HashMap::new();
        for &(f, u) in &order {
            by_id
                .entry(folders[f].units[u].id().to_string())
                .or_insert((f, u));
        }
        let search = order
            .iter()
            .map(|&(f, u)| search::unit_text(&folders[f].units[u]))
            .collect();
        Library {
            folders,
            order,
            by_id,
            search,
            ..Library::default()
        }
    }

    /// This library with these playlist folders and playlists.
    fn with_playlists(
        mut self,
        playlist_folders: Vec<PlaylistFolder>,
        mut playlists: Vec<Playlist>,
    ) -> Library {
        playlists.sort_by(|a, b| a.id.cmp(&b.id));
        self.playlist_by_id = HashMap::new();
        for (i, playlist) in playlists.iter().enumerate() {
            self.playlist_by_id.entry(playlist.id.clone()).or_insert(i);
        }
        self.playlist_folders = playlist_folders;
        self.playlists = playlists;
        self
    }

    /// The playlists, sorted by id.
    pub fn playlists(&self) -> &[Playlist] {
        &self.playlists
    }

    /// The playlist with this id.
    pub fn playlist(&self, id: &str) -> Option<&Playlist> {
        self.playlist_by_id.get(id).map(|&i| &self.playlists[i])
    }

    /// The playlist folders, in the order of the dotfile.
    pub fn playlist_folders(&self) -> &[PlaylistFolder] {
        &self.playlist_folders
    }

    /// Every audio file in the library with its kind.
    fn files_with_kind(&self) -> impl Iterator<Item = (Kind, &AudioFile)> {
        self.folders.iter().flat_map(|folder| {
            folder
                .units
                .iter()
                .flat_map(move |unit| files_of(unit).iter().map(move |file| (folder.kind, file)))
        })
    }

    /// The pick unit with this id.
    pub fn unit(&self, id: &str) -> Option<&Unit> {
        self.by_id.get(id).map(|&(f, u)| &self.folders[f].units[u])
    }

    /// The pick units, music first, then podcasts, then audiobooks, each
    /// sorted by id.
    pub fn units(&self) -> Vec<&Unit> {
        self.order
            .iter()
            .map(|&(f, u)| &self.folders[f].units[u])
            .collect()
    }

    /// The library and playlist folders of `config`, none of them scanned
    /// yet.
    pub(crate) fn not_scanned(config: &LibraryConfig) -> Library {
        Library::new(
            cache::folder_list(config)
                .into_iter()
                .map(|(kind, path)| Folder {
                    path,
                    kind,
                    reachable: None,
                    units: Vec::new(),
                })
                .collect(),
        )
        .with_playlists(not_scanned_playlist_folders(config), Vec::new())
    }

    /// Every audio file in the library. Tracks that are only in a playlist
    /// are not in it.
    pub fn files(&self) -> impl Iterator<Item = &AudioFile> {
        self.folders
            .iter()
            .flat_map(|f| &f.units)
            .flat_map(|unit| files_of(unit).iter())
    }

    /// The library folders, in the order of the dotfile: music, podcasts,
    /// audiobooks.
    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }
}

/// The playlist folders of `config`, none of them scanned yet.
fn not_scanned_playlist_folders(config: &LibraryConfig) -> Vec<PlaylistFolder> {
    config
        .playlists
        .iter()
        .map(|path| PlaylistFolder {
            path: path.clone(),
            reachable: None,
        })
        .collect()
}

/// The audio files of a pick unit.
fn files_of(unit: &Unit) -> &[AudioFile] {
    match unit {
        Unit::Album(album) => &album.tracks,
        Unit::Track(track) => std::slice::from_ref(track),
        Unit::Show(show) => &show.episodes,
        Unit::Book(book) => &book.files,
    }
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Music => "music",
            Kind::Podcast => "podcast",
            Kind::Audiobook => "audiobook",
        }
    }
}

impl Unit {
    pub fn id(&self) -> &str {
        match self {
            Unit::Album(album) => &album.id,
            Unit::Track(track) => &track.id,
            Unit::Show(show) => &show.id,
            Unit::Book(book) => &book.id,
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            Unit::Album(_) | Unit::Track(_) => Kind::Music,
            Unit::Show(_) => Kind::Podcast,
            Unit::Book(_) => Kind::Audiobook,
        }
    }
}
