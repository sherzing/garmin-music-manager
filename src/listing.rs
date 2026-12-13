//! The library listing the UI drives: search plus the kind, place and
//! listening filters (spec F1 to F5).

use serde::Deserialize;

use crate::library::{Kind, Library, Unit};
use crate::on_watch::Placed;
use crate::store::Listening;

/// Which kinds to list.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum KindFilter {
    #[default]
    All,
    Music,
    Podcasts,
    Audiobooks,
    /// Playlists only: no pick unit of a kind.
    #[serde(alias = "playlist")]
    Playlists,
}

impl KindFilter {
    pub fn lets_through(self, kind: Kind) -> bool {
        match self {
            KindFilter::All => true,
            KindFilter::Music => kind == Kind::Music,
            KindFilter::Podcasts => kind == Kind::Podcast,
            KindFilter::Audiobooks => kind == Kind::Audiobook,
            KindFilter::Playlists => false,
        }
    }

    /// Whether playlists are listed.
    pub fn lists_playlists(self) -> bool {
        matches!(self, KindFilter::All | KindFilter::Playlists)
    }
}

/// Where the listed items are.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlaceFilter {
    #[default]
    Everything,
    /// Units with all or some files on the watch.
    OnWatch,
    /// Units with all or some files not on the watch.
    NotOnWatch,
}

impl PlaceFilter {
    pub fn lets_through(self, placed: Placed) -> bool {
        match self {
            PlaceFilter::Everything => true,
            PlaceFilter::OnWatch => placed != Placed::No,
            PlaceFilter::NotOnWatch => placed != Placed::Yes,
        }
    }
}

/// Which listening states to list. Any listening filter hides music, which
/// has no listening state.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ListeningFilter {
    New,
    /// New or started.
    NotFinished,
    Finished,
}

impl ListeningFilter {
    pub fn lets_through(self, state: Listening) -> bool {
        match self {
            ListeningFilter::New => state == Listening::New,
            ListeningFilter::NotFinished => state != Listening::Finished,
            ListeningFilter::Finished => state == Listening::Finished,
        }
    }
}

/// Whether every search word is in the watch file's title, artist, album or
/// path, ignoring case. Watch files not in the library are searched this
/// way.
pub(crate) fn watch_file_matches(file: &crate::watch::WatchFile, query: &str) -> bool {
    let text = [
        file.tags.title.as_deref(),
        file.tags.artist.as_deref(),
        file.tags.album.as_deref(),
        Some(file.path.as_str()),
    ]
    .into_iter()
    .flatten()
    .map(str::to_lowercase)
    .collect::<Vec<_>>()
    .join("\n");
    query
        .split_whitespace()
        .all(|word| text.contains(&word.to_lowercase()))
}

/// What an id names, as far as the listening state goes.
pub(crate) enum Item {
    /// An episode or a book: it has a listening state.
    Listened,
    /// An album or track: music has no listening state.
    Music,
    /// A show: its episodes have the state, not the show.
    Show,
    /// A file of a book: the book has the state, not its files.
    BookFile,
    Unknown,
}

pub(crate) fn item(library: &Library, id: &str) -> Item {
    match library.unit(id) {
        Some(Unit::Book(_)) => return Item::Listened,
        Some(Unit::Show(_)) => return Item::Show,
        Some(Unit::Album(_) | Unit::Track(_)) => return Item::Music,
        None => {}
    }
    for unit in library.units() {
        let in_unit = match unit {
            Unit::Album(album) => album
                .tracks
                .iter()
                .any(|t| t.id == id)
                .then_some(Item::Music),
            Unit::Track(_) => None,
            Unit::Show(show) => show
                .episodes
                .iter()
                .any(|e| e.id == id)
                .then_some(Item::Listened),
            Unit::Book(book) => book
                .files
                .iter()
                .any(|f| f.id == id)
                .then_some(Item::BookFile),
        };
        if let Some(item) = in_unit {
            return item;
        }
    }
    Item::Unknown
}
