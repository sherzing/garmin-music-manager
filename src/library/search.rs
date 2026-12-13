//! Search: every typed word, ignoring case, against title, artist, album,
//! show and author. The hit is the pick unit that holds the match.

use super::{AudioFile, Library, Playlist, Unit};

/// The lower-case text of one pick unit and of each file in it, made once
/// per scan so a search only compares.
#[derive(Clone, Debug, Default)]
pub(crate) struct UnitText {
    own: String,
    files: Vec<String>,
}

/// A search hit.
#[derive(Debug)]
pub struct Hit<'a> {
    pub unit: &'a Unit,
    /// `None` when the unit itself matches; otherwise the tracks, episodes
    /// or book files that match, each with the unit's own fields.
    pub matching: Option<Vec<&'a AudioFile>>,
}

fn text<'a>(parts: impl IntoIterator<Item = Option<&'a str>>) -> String {
    let mut text = String::new();
    for part in parts.into_iter().flatten() {
        text.push_str(&part.to_lowercase());
        text.push('\n');
    }
    text
}

fn file_text(file: &AudioFile) -> String {
    text([
        Some(file.title.as_str()),
        file.tags.artist.as_deref(),
        file.tags.album.as_deref(),
        file.tags.album_artist.as_deref(),
    ])
}

pub(crate) fn unit_text(unit: &Unit) -> UnitText {
    match unit {
        Unit::Album(album) => UnitText {
            own: text([Some(album.name.as_str()), album.artist.as_deref()]),
            files: album.tracks.iter().map(file_text).collect(),
        },
        Unit::Track(track) => UnitText {
            own: file_text(track),
            files: Vec::new(),
        },
        Unit::Show(show) => UnitText {
            own: text([Some(show.name.as_str())]),
            files: show.episodes.iter().map(file_text).collect(),
        },
        Unit::Book(book) => UnitText {
            own: text([Some(book.title.as_str()), book.author.as_deref()]),
            files: book.files.iter().map(file_text).collect(),
        },
    }
}

fn files_of(unit: &Unit) -> &[AudioFile] {
    match unit {
        Unit::Album(album) => &album.tracks,
        Unit::Track(_) => &[],
        Unit::Show(show) => &show.episodes,
        Unit::Book(book) => &book.files,
    }
}

impl Library {
    /// The playlists whose name holds every word of `query`, ignoring case,
    /// by id. Their entries are not searched.
    pub fn search_playlists(&self, query: &str) -> Vec<&Playlist> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.playlists()
            .iter()
            .filter(|p| {
                let name = p.name.to_lowercase();
                words.iter().all(|w| name.contains(w))
            })
            .collect()
    }

    /// The pick units that match every word of `query`, in listing order. A
    /// word matches when the unit's own fields or one file's fields hold it;
    /// all words must match the unit, or one file in it.
    pub fn search(&self, query: &str) -> Vec<Hit<'_>> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut hits = Vec::new();
        for (i, &(f, u)) in self.order.iter().enumerate() {
            let unit = &self.folders[f].units[u];
            let text = &self.search[i];
            let own: Vec<bool> = words.iter().map(|w| text.own.contains(w)).collect();
            if own.iter().all(|&b| b) {
                hits.push(Hit {
                    unit,
                    matching: None,
                });
                continue;
            }
            let matching: Vec<&AudioFile> = files_of(unit)
                .iter()
                .zip(&text.files)
                .filter(|(_, file_text)| {
                    words
                        .iter()
                        .zip(&own)
                        .all(|(w, &in_own)| in_own || file_text.contains(w))
                })
                .map(|(file, _)| file)
                .collect();
            if !matching.is_empty() {
                hits.push(Hit {
                    unit,
                    matching: Some(matching),
                });
            }
        }
        hits
    }
}
