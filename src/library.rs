//! The library: the audio files in the folders the dotfile names.
//!
//! Bead garmin-music-manager-0n9.6 grows this into the scan (albums, tracks,
//! shows, episodes, books) and search. For now it only answers whether a
//! library folder can be reached.

use std::path::{Component, Path, PathBuf};

/// Whether a library folder can be reached (for example, the share is
/// mounted). For a folder with `*` in a name, the folder above the first `*`
/// must exist; whether anything matches the `*` is for the scan to find out.
pub fn folder_reachable(folder: &Path) -> bool {
    let mut above_star = PathBuf::new();
    for component in folder.components() {
        if let Component::Normal(name) = component
            && name.to_string_lossy().contains('*')
        {
            break;
        }
        above_star.push(component);
    }
    above_star.is_dir()
}
