//! The index cache: the last scan, kept in the user's cache folder so a later
//! start shows it at once. Never written into a library folder.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Folder, Kind, Library, Playlist, PlaylistFolder};
use crate::config::LibraryConfig;

/// Bumped when the stored shape changes; an index of another version is
/// ignored and the library is scanned afresh.
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    folders: Vec<Folder>,
    /// Missing in an index written before there were playlists.
    #[serde(default)]
    playlist_folders: Vec<PlaylistFolder>,
    #[serde(default)]
    playlists: Vec<Playlist>,
}

/// The library folders of a config, in scan order.
pub(crate) fn folder_list(config: &LibraryConfig) -> Vec<(Kind, PathBuf)> {
    let mut list = Vec::new();
    for (kind, folders) in [
        (Kind::Music, &config.music),
        (Kind::Podcast, &config.podcasts),
        (Kind::Audiobook, &config.audiobooks),
    ] {
        list.extend(folders.iter().map(|f| (kind, f.clone())));
    }
    list
}

/// One index file per set of library folders, so two configs on one
/// computer do not share an index.
fn index_path(cache_folder: &Path, folders: &[(Kind, PathBuf)]) -> PathBuf {
    // FNV-1a: stable across runs and Rust versions, unlike the std hasher.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for (kind, path) in folders {
        let bytes = format!("{}\0{}\0", kind.word(), path.display());
        for byte in bytes.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    cache_folder.join(format!("index-{hash:016x}.json"))
}

impl Library {
    /// Writes this scan into `cache_folder` (made if missing), replacing the
    /// index for the same library folders in one step.
    pub fn save_index(&self, cache_folder: &Path) -> std::io::Result<()> {
        let folders: Vec<(Kind, PathBuf)> = self
            .folders
            .iter()
            .map(|f| (f.kind, f.path.clone()))
            .collect();
        let path = index_path(cache_folder, &folders);
        std::fs::create_dir_all(cache_folder)?;
        let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let stored = Stored {
            version: VERSION,
            folders: self.folders.clone(),
            playlist_folders: self.playlist_folders.clone(),
            playlists: self.playlists.clone(),
        };
        let mut file = std::io::BufWriter::new(std::fs::File::create(&temp)?);
        serde_json::to_writer(&mut file, &stored)?;
        file.flush()?;
        drop(file);
        std::fs::rename(&temp, &path).inspect_err(|_| {
            let _ = std::fs::remove_file(&temp);
        })
    }

    /// The last scan of these library folders, if there is one. Its
    /// playlists come with it when the playlist folders are the same too;
    /// otherwise the playlist folders wait for the scan. Does not touch the
    /// library or playlist folders.
    pub fn load_index(cache_folder: &Path, config: &LibraryConfig) -> Option<Library> {
        let folders = folder_list(config);
        let file = std::fs::File::open(index_path(cache_folder, &folders)).ok()?;
        let stored: Stored = serde_json::from_reader(std::io::BufReader::new(file)).ok()?;
        let same_folders = stored.version == VERSION
            && stored.folders.len() == folders.len()
            && stored
                .folders
                .iter()
                .zip(&folders)
                .all(|(s, (kind, path))| s.kind == *kind && &s.path == path);
        if !same_folders {
            return None;
        }
        let same_playlist_folders = stored.playlist_folders.len() == config.playlists.len()
            && stored
                .playlist_folders
                .iter()
                .zip(&config.playlists)
                .all(|(s, path)| &s.path == path);
        let library = Library::new(stored.folders);
        Some(if same_playlist_folders {
            library.with_playlists(stored.playlist_folders, stored.playlists)
        } else {
            library.with_playlists(super::not_scanned_playlist_folders(config), Vec::new())
        })
    }
}
