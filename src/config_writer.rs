//! Writes the library folders into the config file (the desktop app, spec
//! WS2, WS4, WS6, WS7). Only the four keys under `[library]` change; every
//! other setting, comment and the layout stay as they are.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml_edit::{Array, DocumentMut, Item, Table, Value};

/// The library folders as the user wrote them (`~/Music` stays `~/Music`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Folders {
    pub music: Vec<String>,
    pub podcasts: Vec<String>,
    pub audiobooks: Vec<String>,
    pub playlists: Vec<String>,
}

/// What a write did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// The file held these folders already: no byte was written.
    Unchanged,
    Written,
}

/// Why the config file was not written.
#[derive(Debug)]
pub struct WriteError {
    pub path: PathBuf,
    pub reason: String,
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Cannot write the config file {}: {}",
            self.path.display(),
            self.reason
        )
    }
}

/// Writes `folders` under `[library]` in the config file at `path`.
pub fn write_folders(path: &Path, folders: &Folders) -> Result<Written, WriteError> {
    let failed = |reason: String| WriteError {
        path: path.to_path_buf(),
        reason,
    };
    let old = match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(failed(e.to_string())),
    };
    let mut document: DocumentMut = match &old {
        Some(text) => text
            .parse()
            .map_err(|e| failed(format!("it is not valid TOML: {e}")))?,
        None => {
            let mut document = DocumentMut::new();
            let mut library = Table::new();
            library.decor_mut().set_prefix(NEW_FILE);
            document.insert("library", Item::Table(library));
            document
        }
    };
    set_folders(&mut document, folders).map_err(failed)?;
    let new = document.to_string();
    if old.as_deref() == Some(new.as_str()) {
        return Ok(Written::Unchanged);
    }
    // The app reads the file again after this. A file it could not read
    // then (a setting edited by hand into something it does not take) is
    // left as it is.
    if let Err(e) = toml::from_str::<crate::config::Config>(&new) {
        let line = e
            .span()
            .map(|span| new[..span.start.min(new.len())].matches('\n').count() + 1);
        return Err(failed(match line {
            Some(line) => format!(
                "line {line} of it is not valid ({}). Correct the file first",
                e.message()
            ),
            None => format!("it is not valid ({}). Correct the file first", e.message()),
        }));
    }
    replace(path, new.as_bytes()).map_err(|e| failed(e.to_string()))?;
    Ok(Written::Written)
}

/// Puts `bytes` in the file at `path` through a temp file in the same
/// folder and a rename, so a crash leaves the old file. A symlink is
/// followed: its target gets the bytes and the link stays. Missing folders
/// above a new file are made.
fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let target = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => std::fs::canonicalize(path)?,
        _ => path.to_path_buf(),
    };
    let folder = match target.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder.to_path_buf(),
        _ => PathBuf::from("."),
    };
    std::fs::create_dir_all(&folder)?;
    let mut name = std::ffi::OsString::from(".");
    name.push(target.file_name().unwrap_or_default());
    name.push(format!(".{}.tmp", std::process::id()));
    let temp = folder.join(name);
    let written = (|| {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        if let Ok(old) = std::fs::metadata(&target) {
            file.set_permissions(old.permissions())?;
        }
        file.sync_all()?;
        std::fs::rename(&temp, &target)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// The top of a config file this program makes.
const NEW_FILE: &str =
    "# The config file of garmin-music-manager (the Wristband app and `gmm serve`).\n";

/// The four keys under `[library]`, in the order a new file gets them.
fn keys(folders: &Folders) -> [(&'static str, &[String]); 4] {
    [
        ("music", &folders.music),
        ("podcasts", &folders.podcasts),
        ("audiobooks", &folders.audiobooks),
        ("playlists", &folders.playlists),
    ]
}

/// Puts `folders` under `[library]`, touching nothing else.
fn set_folders(document: &mut DocumentMut, folders: &Folders) -> Result<(), String> {
    if !document.contains_key("library") {
        document.insert("library", Item::Table(Table::new()));
    }
    let library = document["library"]
        .as_table_like_mut()
        .ok_or("its library is not a [library] table")?;
    for (key, list) in keys(folders) {
        match library.get_mut(key) {
            Some(item) => {
                if strings(item).as_deref() == Some(list) {
                    continue;
                }
                let mut array: Array = list.iter().map(String::as_str).collect();
                if let Some(old) = item.as_value() {
                    *array.decor_mut() = old.decor().clone();
                    if let Some(indent) = old.as_array().and_then(one_per_line) {
                        for value in array.iter_mut() {
                            value.decor_mut().set_prefix(format!("\n{indent}"));
                        }
                        array.set_trailing_comma(true);
                        array.set_trailing("\n");
                    }
                }
                *item = Item::Value(Value::Array(array));
            }
            None if list.is_empty() => {}
            None => {
                let array: Array = list.iter().map(String::as_str).collect();
                library.insert(key, Item::Value(Value::Array(array)));
            }
        }
    }
    Ok(())
}

/// The indent of the values of an array written one value per line;
/// `None` for an array on one line.
fn one_per_line(array: &Array) -> Option<String> {
    if !array.to_string().contains('\n') {
        return None;
    }
    let indent = array
        .get(0)
        .and_then(|first| first.decor().prefix())
        .and_then(|prefix| prefix.as_str())
        .and_then(|prefix| prefix.rsplit_once('\n'))
        .map(|(_, indent)| indent.to_string())
        .filter(|indent| indent.chars().all(|c| c == ' ' || c == '\t'));
    Some(indent.unwrap_or_else(|| "    ".to_string()))
}

/// The strings of an array of strings; `None` for anything else.
fn strings(item: &Item) -> Option<Vec<String>> {
    item.as_array()?
        .iter()
        .map(|value| value.as_str().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders(music: &[&str]) -> Folders {
        Folders {
            music: music.iter().map(|s| s.to_string()).collect(),
            ..Folders::default()
        }
    }

    #[test]
    fn a_new_file_and_its_folders_are_made_with_a_line_saying_what_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/config.toml");

        let written = write_folders(&path, &folders(&["~/Music"])).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(written, Written::Written);
        assert!(text.starts_with("# "), "{text}");
        let config: crate::config::Config = toml::from_str(&text).unwrap();
        assert_eq!(config.library.music, [PathBuf::from("~/Music")]);
        assert!(config.library.podcasts.is_empty());
    }

    /// Writes `text` as a config file, writes `folders` into it, and gives
    /// what it holds then.
    fn rewritten(text: &str, folders: &Folders) -> String {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, text).unwrap();
        write_folders(&path, folders).unwrap();
        std::fs::read_to_string(&path).unwrap()
    }

    #[test]
    fn in_a_file_with_comments_and_other_settings_only_the_changed_key_changes() {
        let text = "# my settings\n\
                    [server]\n\
                    port = 9000 # not the default\n\
                    \n\
                    [library]\n\
                    # where the music is\n\
                    music = [\"/old\"]   # the share\n\
                    podcasts = [\"/pods\"]\n\
                    \n\
                    [convert]\n\
                    ffmpeg = \"/opt/ffmpeg\"\n";
        let wanted = Folders {
            music: vec!["/new".to_string(), "~/More".to_string()],
            podcasts: vec!["/pods".to_string()],
            ..Folders::default()
        };

        let after = rewritten(text, &wanted);

        assert_eq!(
            after,
            "# my settings\n\
             [server]\n\
             port = 9000 # not the default\n\
             \n\
             [library]\n\
             # where the music is\n\
             music = [\"/new\", \"~/More\"]   # the share\n\
             podcasts = [\"/pods\"]\n\
             \n\
             [convert]\n\
             ffmpeg = \"/opt/ffmpeg\"\n"
        );
    }

    #[test]
    fn the_same_folders_again_write_no_byte_and_keep_the_modification_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let text = "[library]\nmusic = [ \"~/Music\" ,\"/b\"]\nplaylists=[\"/lists\"]\n";
        std::fs::write(&path, text).unwrap();
        let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        let same = Folders {
            music: vec!["~/Music".to_string(), "/b".to_string()],
            playlists: vec!["/lists".to_string()],
            ..Folders::default()
        };

        let written = write_folders(&path, &same).unwrap();

        assert_eq!(written, Written::Unchanged);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(modified, long_ago);
    }

    #[test]
    fn a_multi_line_list_stays_one_folder_per_line() {
        let text = "[library]\n\
                    music = [\n    \"/a\", # first\n    \"/b\",\n]\n\
                    podcasts = [\"/p\"]\n";
        let wanted = Folders {
            music: vec!["/a".to_string(), "/c".to_string()],
            podcasts: vec!["/p".to_string()],
            ..Folders::default()
        };

        let after = rewritten(text, &wanted);

        assert_eq!(
            after,
            "[library]\n\
             music = [\n    \"/a\",\n    \"/c\",\n]\n\
             podcasts = [\"/p\"]\n"
        );
    }

    #[test]
    fn a_file_with_no_library_table_gets_one_at_its_end() {
        let text = "# mine\n[server]\nport = 9000\n";

        let after = rewritten(text, &folders(&["/m"]));

        assert_eq!(
            after,
            "# mine\n[server]\nport = 9000\n\n[library]\nmusic = [\"/m\"]\n"
        );
    }

    #[test]
    fn keys_in_another_order_keep_their_order_and_a_new_key_goes_last() {
        let text = "[library]\naudiobooks = [\"/books\"]\nmusic = [\"/m\"]\n\n[server]\nport = 1\n";
        let wanted = Folders {
            music: vec!["/m".to_string()],
            audiobooks: vec!["/books2".to_string()],
            podcasts: vec!["/p".to_string()],
            ..Folders::default()
        };

        let after = rewritten(text, &wanted);

        assert_eq!(
            after,
            "[library]\naudiobooks = [\"/books2\"]\nmusic = [\"/m\"]\npodcasts = [\"/p\"]\n\n[server]\nport = 1\n"
        );
    }

    #[test]
    fn a_kind_with_no_folder_left_keeps_its_key_with_an_empty_list() {
        let text = "[library]\nmusic = [\"/m\"]\npodcasts = [\"/p\"] # shows\n";

        let after = rewritten(text, &folders(&["/m"]));

        assert_eq!(
            after,
            "[library]\nmusic = [\"/m\"]\npodcasts = [] # shows\n"
        );
    }

    #[test]
    fn dotted_keys_stay_dotted() {
        let text = "library.music = [\"/a\"] # mine\n\n[server]\nport = 1\n";
        let wanted = Folders {
            music: vec!["/b".to_string()],
            podcasts: vec!["/p".to_string()],
            ..Folders::default()
        };

        let after = rewritten(text, &wanted);

        let config: crate::config::Config = toml::from_str(&after).unwrap();
        assert_eq!(config.library.music, [PathBuf::from("/b")]);
        assert_eq!(config.library.podcasts, [PathBuf::from("/p")]);
        assert_eq!(config.server.port, 1);
        assert!(
            after.starts_with("library.music = [\"/b\"] # mine\n"),
            "{after}"
        );
        assert!(after.ends_with("\n[server]\nport = 1\n"), "{after}");
    }

    #[test]
    fn a_library_key_that_is_no_table_is_refused_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "library = 3\n").unwrap();

        let error = write_folders(&path, &folders(&["/m"])).unwrap_err();

        assert_eq!(error.path, path);
        assert!(error.reason.contains("[library]"), "{}", error.reason);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "library = 3\n");
    }

    /// The app reads the file again after a write. A file it could not
    /// read then (edited by hand while the app ran) is left alone, so
    /// "nothing changed" stays true.
    #[test]
    fn a_file_with_a_setting_the_program_cannot_read_is_refused_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let text = "[server]\nport = \"many\"\n";
        std::fs::write(&path, text).unwrap();

        let error = write_folders(&path, &folders(&["/m"])).unwrap_err();

        assert!(
            error.reason.starts_with("line 2 of it is not valid"),
            "{}",
            error.reason
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn a_symlinked_file_is_written_at_its_target_and_the_link_stays() {
        let dir = tempfile::tempdir().unwrap();
        let dotfiles = dir.path().join("dotfiles");
        std::fs::create_dir(&dotfiles).unwrap();
        let target = dotfiles.join("gmm.toml");
        std::fs::write(&target, "[server]\nport = 1\n").unwrap();
        let link = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        write_folders(&link, &folders(&["/m"])).unwrap();

        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(std::fs::read_link(&link).unwrap(), target);
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "[server]\nport = 1\n\n[library]\nmusic = [\"/m\"]\n"
        );
        let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(names.len(), 2, "{names:?}");
    }

    /// Whether this process may write where it has no write permission.
    fn is_root() -> bool {
        std::process::Command::new("id")
            .arg("-u")
            .output()
            .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "0")
    }

    #[test]
    fn in_a_folder_that_cannot_be_written_the_error_names_the_file_and_the_file_stays() {
        use std::os::unix::fs::PermissionsExt;
        if is_root() {
            println!("NOT RUN: root may write into a read-only folder");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("config");
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("config.toml");
        std::fs::write(&path, "[server]\nport = 1\n").unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();

        let result = write_folders(&path, &folders(&["/m"]));

        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = result.unwrap_err();
        assert_eq!(error.path, path);
        assert!(
            error.to_string().starts_with(&format!(
                "Cannot write the config file {}: ",
                path.display()
            )),
            "{error}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[server]\nport = 1\n"
        );
    }
}
