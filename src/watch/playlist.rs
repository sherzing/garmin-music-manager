//! Playlists on the watch: reading a list file in either form it can have
//! there, and matching its entries to the audio files on the watch.
//!
//! A program sends a list as `.m3u` or `.m3u8`: a line per entry, a path from
//! the top of the watch (`Music/Band/Album/01.mp3`) or relative to the list's
//! folder, with `/` or `\`, LF or CRLF, maybe a byte-order mark and `#` lines.
//! About two seconds later the watch rewrites it in its own form: one line
//! per track, `0:/MUSIC/BAND/ALBUM/01.MP3` (the path from the top with `0:/`
//! in front, ASCII letters in capitals), CRLF after every line, and no line
//! whose file is not on the watch (research.md, slice 02).

use std::collections::HashMap;

/// Whether a file named `name` is a list file: `.m3u` or `.m3u8`, in any
/// case.
pub fn is_list_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.ends_with(".m3u") || lower.ends_with(".m3u8")
}

/// The name of a list: its file name without the ending.
pub(crate) fn list_name(file_name: &str) -> String {
    match file_name.rfind('.') {
        Some(dot) => file_name[..dot].to_string(),
        None => file_name.to_string(),
    }
}

/// The entries of a list file in either form, in order, as written: without
/// a byte-order mark, line ends, `#` lines and empty lines. Read as UTF-8,
/// else as Latin-1.
pub fn entries(bytes: &[u8]) -> Vec<String> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    };
    text.split(['\n', '\r'])
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Matches entries to files on the watch, without regard to upper and lower
/// case.
pub(crate) struct Matcher<'a> {
    /// Each file's path in lower case, to the path as listed. The first
    /// file listed under a path wins.
    by_path: HashMap<String, &'a str>,
}

impl<'a> Matcher<'a> {
    /// A matcher for the files at `paths` (from the top, `/` between
    /// folders).
    pub fn new(paths: impl IntoIterator<Item = &'a str>) -> Matcher<'a> {
        let mut by_path = HashMap::new();
        for path in paths {
            by_path.entry(path.to_lowercase()).or_insert(path);
        }
        Matcher { by_path }
    }

    /// The file `entry` of the list at `list_path` names, by its path as
    /// listed: first taken as a path from the top, then as one relative to
    /// the list's folder.
    pub fn track(&self, list_path: &str, entry: &str) -> Option<&'a str> {
        let entry = entry.replace('\\', "/");
        let from_top = strip_prefix_ignoring_case(&entry, "0:/")
            .unwrap_or(&entry)
            .trim_start_matches('/');
        let folder = list_path.rsplit_once('/').map_or("", |(folder, _)| folder);
        [normal(from_top), normal(&format!("{folder}/{from_top}"))]
            .into_iter()
            .flatten()
            .find_map(|path| self.by_path.get(&path.to_lowercase()).copied())
    }

    /// The tracks the list at `list_path` names and the entries that name no
    /// file, each in order.
    pub fn content(&self, list_path: &str, bytes: &[u8]) -> (Vec<String>, Vec<String>) {
        let mut tracks = Vec::new();
        let mut not_found = Vec::new();
        for entry in entries(bytes) {
            match self.track(list_path, &entry) {
                Some(path) => tracks.push(path.to_string()),
                None => not_found.push(entry),
            }
        }
        (tracks, not_found)
    }
}

fn strip_prefix_ignoring_case<'s>(text: &'s str, prefix: &str) -> Option<&'s str> {
    text.get(..prefix.len())
        .filter(|start| start.eq_ignore_ascii_case(prefix))
        .map(|_| &text[prefix.len()..])
}

/// `path` with `.` and empty parts dropped and `..` taken back; `None` when
/// it climbs above the top.
fn normal(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// A list in the watch's own form, naming `tracks` (paths from the top):
/// `0:/` and the path with ASCII letters in capitals, CRLF after each line.
pub(crate) fn watch_form<'a>(tracks: impl IntoIterator<Item = &'a str>) -> Vec<u8> {
    tracks
        .into_iter()
        .map(|path| format!("0:/{}\r\n", path.to_ascii_uppercase()))
        .collect::<String>()
        .into_bytes()
}
