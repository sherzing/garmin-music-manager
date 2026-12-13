//! Playlists: the `.m3u` and `.m3u8` files in the playlist folders, each
//! read into its entries in order (spec PL1 to PL5).

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{AudioFile, Kind, tags, walk};

/// A named list of tracks in an order I chose, kept as a file in a playlist
/// folder. Not a pick unit of a kind: it lives beside the units.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    /// `playlist:<path below the playlist folder>`, like the unit ids.
    pub id: String,
    /// The file name without its ending.
    pub name: String,
    pub path: PathBuf,
    /// Seconds since the Unix epoch.
    pub modified: i64,
    /// False when the file could not be read; it then has no entries.
    pub readable: bool,
    /// In the order of the file; an entry that is there twice is here twice.
    pub entries: Vec<Entry>,
}

/// One line of a playlist: it names one file.
// Most entries are tracks, so boxing the track would only add allocations.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Entry {
    /// The library's own track, the same file with the same id.
    Track(AudioFile),
    /// A podcast episode or a file of an audiobook in the library: not
    /// music, so not part of the playlist on the watch.
    LeftOut {
        /// The path as written in the playlist file.
        written: String,
        kind: Kind,
    },
    /// No such file, not audio, not readable, or a URL.
    NotFound {
        /// The path as written in the playlist file.
        written: String,
    },
}

/// A playlist folder from the dotfile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistFolder {
    /// As the dotfile names it, with `~` expanded.
    pub path: PathBuf,
    /// `None` while the scan has not got to it yet.
    pub reachable: Option<bool>,
}

/// A playlist file found by the walk, not read yet.
pub(crate) struct Listed {
    /// The path below the playlist folder, `/` between names, with the
    /// prefix a `*` gives.
    rel: String,
    path: PathBuf,
    modified: i64,
    /// The folder the playlist folder stands for that holds this file, and
    /// its id prefix: the ids of tracks outside the library start there.
    root: PathBuf,
    prefix: String,
}

/// One playlist folder as listed: the folder and its playlist files.
pub(crate) struct ListedFolder {
    pub folder: PlaylistFolder,
    pub files: Vec<Listed>,
}

/// Lists the playlist files of one playlist folder. `other_folders` are the
/// library and playlist folders, whose own walk decides about them.
pub(crate) fn list(folder: &Path, other_folders: &[&Path]) -> ListedFolder {
    let roots = walk::resolve(folder);
    let reachable = roots.is_some();
    let roots = roots.unwrap_or_default();
    let mut files = Vec::new();
    for root in roots {
        walk::walk_playlists(&root.path, other_folders, &mut |l| {
            files.push(Listed {
                rel: walk::join(&root.prefix, &l.rel),
                path: l.path,
                modified: l.modified,
                root: normal(&root.path),
                prefix: root.prefix.clone(),
            });
        });
    }
    ListedFolder {
        folder: PlaylistFolder {
            path: folder.to_path_buf(),
            reachable: Some(reachable),
        },
        files,
    }
}

/// What the entries are checked against: the library's files by path.
pub(crate) struct Resolver<'a> {
    library: HashMap<PathBuf, (Kind, &'a AudioFile)>,
    /// The library's files by their whole path in lower case, for entries
    /// written in other upper and lower case.
    any_case: HashMap<String, Vec<(Kind, &'a AudioFile)>>,
}

impl<'a> Resolver<'a> {
    pub fn new(files: impl Iterator<Item = (Kind, &'a AudioFile)>) -> Resolver<'a> {
        let library: HashMap<PathBuf, (Kind, &'a AudioFile)> = files
            .map(|(kind, file)| (normal(&file.path), (kind, file)))
            .collect();
        let mut any_case: HashMap<String, Vec<(Kind, &'a AudioFile)>> = HashMap::new();
        for (path, &found) in &library {
            any_case.entry(lower(path)).or_default().push(found);
        }
        Resolver { library, any_case }
    }

    /// Reads one playlist file.
    pub fn read(&self, listed: &Listed) -> Playlist {
        let name = listed
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut playlist = Playlist {
            id: format!("playlist:{}", listed.rel),
            name,
            path: listed.path.clone(),
            modified: listed.modified,
            readable: false,
            entries: Vec::new(),
        };
        let Ok(bytes) = std::fs::read(&listed.path) else {
            return playlist;
        };
        playlist.readable = true;
        let text = decode(&bytes);
        let folder = listed.path.parent().unwrap_or(Path::new(""));
        for line in text.lines() {
            let written = line.trim();
            if written.is_empty() || written.starts_with('#') {
                continue;
            }
            playlist.entries.push(self.entry(listed, folder, written));
        }
        playlist
    }

    /// What the line `written` of a playlist in `folder` names.
    fn entry(&self, listed: &Listed, folder: &Path, written: &str) -> Entry {
        let not_found = || Entry::NotFound {
            written: written.to_string(),
        };
        if is_url(written) {
            return not_found();
        }
        // `\` between folders, as Windows programs write it.
        let path = normal(&folder.join(written.replace('\\', "/")));
        match self.library_file(&path) {
            Some((Kind::Music, file)) => Entry::Track((*file).clone()),
            Some((kind, _)) => Entry::LeftOut {
                written: written.to_string(),
                kind: *kind,
            },
            None => self
                .outside(listed, &path)
                .map_or_else(not_found, Entry::Track),
        }
    }

    /// The library's file at `path`; else the one library file whose path
    /// differs from it only in upper and lower case, when there is exactly
    /// one.
    fn library_file(&self, path: &Path) -> Option<&(Kind, &'a AudioFile)> {
        if let Some(found) = self.library.get(path) {
            return Some(found);
        }
        match self.any_case.get(&lower(path)).map(Vec::as_slice) {
            Some([one]) => Some(one),
            _ => None,
        }
    }

    /// The audio file at `path`, outside every library folder, taken by its
    /// tags as a loose track would be. `None` when there is no such file,
    /// it is not audio, or it cannot be read.
    fn outside(&self, listed: &Listed, path: &Path) -> Option<AudioFile> {
        let (extension, playable) = tags::audio_extension(path)?;
        let metadata = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
        std::fs::File::open(path).ok()?;
        let read = tags::read(path, &extension, playable);
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Some(AudioFile {
            id: format!(
                "playlist-track:{}",
                walk::join(&listed.prefix, &relative(&listed.root, path))
            ),
            path: path.to_path_buf(),
            title: read.tags.title.clone().unwrap_or(stem),
            tags: read.tags,
            size: metadata.len(),
            modified: walk::modified_secs(&metadata),
            format: read.format,
            needs_converting: read.needs_converting,
        })
    }
}

/// The path from `from` to `to`, both worked out by name, `/` between
/// names, with `..` for each folder of `from` that `to` is not below. So an
/// id built from it does not depend on where the share is mounted.
fn relative(from: &Path, to: &Path) -> String {
    let from: Vec<Component> = from.components().collect();
    let to: Vec<Component> = to.components().collect();
    let same = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = std::iter::repeat_n("..".to_string(), from.len() - same);
    let down = to[same..]
        .iter()
        .map(|c| c.as_os_str().to_string_lossy().into_owned());
    up.chain(down).collect::<Vec<_>>().join("/")
}

/// The whole path in lower case.
fn lower(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// Whether `line` is a URL: a scheme (a letter, then letters, digits, `+`,
/// `-` or `.`) followed by `://`.
fn is_url(line: &str) -> bool {
    line.split_once("://").is_some_and(|(scheme, _)| {
        let mut chars = scheme.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// The text of a playlist file: UTF-8, with or without a byte-order mark,
/// else Latin-1, where every byte is the character of the same number.
fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

/// `path` with `.` and `..` worked out by name, without asking the file
/// system.
fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}
