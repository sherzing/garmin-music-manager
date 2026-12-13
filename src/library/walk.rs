//! Finding the audio files: library folders with `*`, the walk below them,
//! and the folders and files it skips.

use std::path::{Component, Path, PathBuf};

use super::tags;

/// A folder the walk starts from: a library folder, or one folder a `*`
/// pattern matched.
pub(crate) struct Root {
    pub path: PathBuf,
    /// The path from the part of the library folder above its first `*` down
    /// to this root, `/` between names. Empty for a library folder without `*`.
    pub prefix: String,
}

/// The folders a library folder stands for. `None` when the library folder,
/// or for a pattern the folder above its first `*`, cannot be reached.
pub(crate) fn resolve(folder: &Path) -> Option<Vec<Root>> {
    let mut fixed = PathBuf::new();
    let mut components = folder.components();
    let mut rest: Vec<String> = Vec::new();
    for component in components.by_ref() {
        if let Component::Normal(name) = component {
            let name = name.to_string_lossy();
            if name.contains('*') {
                rest.push(name.into_owned());
                break;
            }
        }
        fixed.push(component);
    }
    rest.extend(components.map(|c| c.as_os_str().to_string_lossy().into_owned()));
    if !fixed.is_dir() {
        return None;
    }
    let mut roots = vec![Root {
        path: fixed,
        prefix: String::new(),
    }];
    for name in rest {
        let mut next = Vec::new();
        for root in roots {
            if !name.contains('*') {
                let path = root.path.join(&name);
                if path.is_dir() {
                    next.push(Root {
                        path,
                        prefix: join(&root.prefix, &name),
                    });
                }
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&root.path) else {
                continue;
            };
            for entry in entries.flatten() {
                let found = entry.file_name().to_string_lossy().into_owned();
                if skipped(&found) || !glob_name(&name, &found) {
                    continue;
                }
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    next.push(Root {
                        path: entry.path(),
                        prefix: join(&root.prefix, &found),
                    });
                }
            }
        }
        roots = next;
    }
    roots.sort_by(|a, b| a.path.cmp(&b.path));
    Some(roots)
}

/// `a/b`, or just the one that is not empty.
pub(crate) fn join(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a}/{b}"),
    }
}

/// An audio file the walk found, before its tags are read.
pub(crate) struct Listed {
    /// The path below the root, `/` between names.
    pub rel: String,
    pub path: PathBuf,
    pub size: u64,
    pub modified: i64,
    pub extension: String,
    pub playable: bool,
}

/// Lists the audio files below `dir`. Folders that are library folders
/// themselves (`library_folders`) are left to their own walk, so the deepest
/// library folder decides the kind.
pub(crate) fn walk(dir: &Path, library_folders: &[&Path], found: &mut dyn FnMut(Listed)) {
    walk_below(dir, "", library_folders, tags::audio_extension, found);
}

/// Lists the playlist files (`.m3u`, `.m3u8`) below `dir`, leaving out the
/// folders in `other_folders`: library folders and other playlist folders,
/// which their own walk lists or which hold no playlists (spec PL1).
pub(crate) fn walk_playlists(dir: &Path, other_folders: &[&Path], found: &mut dyn FnMut(Listed)) {
    walk_below(dir, "", other_folders, playlist_extension, found);
}

/// The extension of a playlist file, in lower case.
fn playlist_extension(path: &Path) -> Option<(String, bool)> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    matches!(extension.as_str(), "m3u" | "m3u8").then_some((extension, false))
}

/// Which files a walk lists: their lower-case extension and whether the
/// watch plays them as they are, or `None` for files it leaves out.
type Wanted = fn(&Path) -> Option<(String, bool)>;

fn walk_below(
    dir: &Path,
    rel: &str,
    library_folders: &[&Path],
    wanted: Wanted,
    found: &mut dyn FnMut(Listed),
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if skipped(&name) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let child_rel = join(rel, &name);
        if file_type.is_dir() {
            if !library_folders.iter().any(|f| matches_folder(f, &path)) {
                walk_below(&path, &child_rel, library_folders, wanted, found);
            }
            continue;
        }
        let Some((extension, playable)) = wanted(&path) else {
            continue;
        };
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        found(Listed {
            rel: child_rel,
            path,
            size: metadata.len(),
            modified: modified_secs(&metadata),
            extension,
            playable,
        });
    }
}

/// Whether `path` is the library folder `pattern`, where a `*` in a folder
/// name of the pattern stands for any run of characters.
fn matches_folder(pattern: &Path, path: &Path) -> bool {
    let mut pattern = pattern.components();
    let mut path = path.components();
    loop {
        match (pattern.next(), path.next()) {
            (None, None) => return true,
            (Some(Component::Normal(p)), Some(Component::Normal(n))) => {
                if !glob_name(&p.to_string_lossy(), &n.to_string_lossy()) {
                    return false;
                }
            }
            (Some(p), Some(n)) if p == n => {}
            _ => return false,
        }
    }
}

/// Matches a name against a pattern where `*` stands for any run of
/// characters.
fn glob_name(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// Hidden files and folders, and the trash and housekeeping folders of
/// network shares and operating systems.
fn skipped(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "#recycle" | "#snapshot" | "@eaDir" | "Network Trash Folder" | "Temporary Items"
        )
        || name.eq_ignore_ascii_case("$RECYCLE.BIN")
}

pub(crate) fn modified_secs(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}
