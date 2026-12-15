//! The self-check (spec 04 WA8): the app opens its window against a simulated
//! watch and a small library made for the check, asks the page what it
//! shows, prints that and exits. A machine checks the window with it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use garmin_music_manager::Places;
use garmin_music_manager::watch::simulated::SimulatedWatch;

/// How often the page is asked.
pub(crate) const EVERY: Duration = Duration::from_millis(400);

/// Asked of the page, again and again: what it shows, as a JSON text. Once
/// the panes show the watch and rows, it notes them and presses "Folders",
/// so the next answers also say what the folders screen shows in this web
/// view. An error in the page comes back as text too, since the web view
/// drops exceptions.
pub(crate) const QUESTION: &str = r#"(function () {
  try {
    var text = function (selector) {
      var element = document.querySelector(selector);
      return element ? (element.innerText || element.textContent || '') : '';
    };
    var panes = window.__selfCheckPanes;
    if (!panes) {
      var now = {
        watch: text('#watch'),
        shown: text('#shown'),
        rows: document.querySelectorAll('#list [role="listitem"]').length
      };
      var open = document.querySelector('#folders-open');
      if (now.rows > 0 && now.watch && open && !open.hidden) {
        // The folders screen hides the panes: keep what they showed.
        window.__selfCheckPanes = now;
        open.click();
      }
      panes = now;
    }
    var screen = document.querySelector('#setup');
    var folders = screen && !screen.hidden ? {
      heading: text('#setup-head'),
      music: document.querySelectorAll('#setup input[data-kind="music"]').length
    } : null;
    return JSON.stringify({
      title: document.title,
      watch: panes.watch,
      shown: panes.shown,
      rows: panes.rows,
      folders: folders,
      web_view: navigator.userAgent
    });
  } catch (error) {
    return JSON.stringify({ error: String(error) });
  }
})()"#;

/// The folders of one self-check: a config file, a library with two short
/// sounds, a simulated watch, a cache. All below one temp folder.
pub(crate) struct Scratch {
    folder: PathBuf,
}

impl Scratch {
    pub(crate) fn make() -> std::io::Result<Scratch> {
        let folder =
            std::env::temp_dir().join(format!("wristband-self-check-{}", std::process::id()));
        if folder.exists() {
            std::fs::remove_dir_all(&folder)?;
        }
        let album = folder.join("music").join("Self-check");
        std::fs::create_dir_all(&album)?;
        std::fs::create_dir_all(folder.join("watch"))?;
        for name in ["One.wav", "Two.wav"] {
            std::fs::File::create(album.join(name))?.write_all(&short_sound())?;
        }
        // Port 0: any free port, so a check never meets a running app.
        let config = format!(
            "[library]\nmusic = [{}]\n\n[server]\naddress = \"127.0.0.1\"\nport = 0\n",
            toml_text(&folder.join("music"))
        );
        std::fs::write(folder.join("config.toml"), config)?;
        Ok(Scratch { folder })
    }

    pub(crate) fn config(&self) -> PathBuf {
        self.folder.join("config.toml")
    }

    pub(crate) fn watch(&self) -> std::io::Result<SimulatedWatch> {
        SimulatedWatch::new(&self.folder.join("watch"))
    }

    /// Nothing of the check touches the user's own cache or config.
    pub(crate) fn places(&self) -> Places {
        Places {
            home: None,
            cache_home: Some(self.folder.join("cache")),
            temp_folder: self.folder.join("temp"),
        }
    }
}

/// A path as a TOML basic string.
fn toml_text(path: &Path) -> String {
    let mut text = String::from("\"");
    for c in path.to_string_lossy().chars() {
        match c {
            '\\' => text.push_str("\\\\"),
            '"' => text.push_str("\\\""),
            c => text.push(c),
        }
    }
    text.push('"');
    text
}

/// A tenth of a second of silence as a WAV file (8 kHz, mono, 8 bit).
fn short_sound() -> Vec<u8> {
    const RATE: u32 = 8000;
    let samples = vec![0x80u8; (RATE / 10) as usize];
    let mut wav = Vec::with_capacity(44 + samples.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // one channel
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes()); // bytes a second
    wav.extend_from_slice(&1u16.to_le_bytes()); // bytes a sample
    wav.extend_from_slice(&8u16.to_le_bytes()); // bits a sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(samples.len() as u32).to_le_bytes());
    wav.extend_from_slice(&samples);
    wav
}

/// A self-check under way.
pub(crate) struct Check {
    scratch: Scratch,
    until: Instant,
    /// What the page last said, or why it could not be asked.
    last: String,
}

impl Check {
    pub(crate) fn new(scratch: Scratch) -> Check {
        Check {
            scratch,
            until: Instant::now() + crate::PATIENCE,
            last: "the page never answered".to_string(),
        }
    }

    pub(crate) fn time_is_over(&self) -> bool {
        Instant::now() >= self.until
    }

    pub(crate) fn note(&mut self, what: String) {
        self.last = what;
    }

    pub(crate) fn why_it_failed(&self) -> String {
        format!(
            "the page did not come up within {} s. Last seen: {}",
            crate::PATIENCE.as_secs(),
            self.last
        )
    }

    /// Takes the page's answer. When the page is up (it shows the watch and
    /// the library's rows, and "Folders" opened the folders screen with a
    /// field for the music folder), gives what it shows, and the window's
    /// title, as one line of JSON.
    pub(crate) fn answer(&mut self, answer: &str, window_title: &str) -> Option<String> {
        let seen = page_answer(answer);
        let lines = |text: &serde_json::Value| -> Vec<String> {
            text.as_str()
                .map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty()))
                .into_iter()
                .flatten()
                .map(str::to_string)
                .collect()
        };
        let heading = lines(&seen["folders"]["heading"]);
        let music_folders = seen["folders"]["music"].as_u64().unwrap_or(0);
        let up = seen["rows"].as_u64().is_some_and(|rows| rows > 0)
            && seen["watch"]
                .as_str()
                .is_some_and(|watch| watch.contains(SimulatedWatch::NAME))
            && !heading.is_empty()
            && music_folders > 0;
        if !up {
            self.last = seen.to_string();
            return None;
        }
        let first_line = |text: &serde_json::Value| {
            text.as_str()
                .and_then(|t| t.lines().map(str::trim).find(|l| !l.is_empty()))
                .unwrap_or("")
                .to_string()
        };
        Some(
            serde_json::json!({
                "title": seen["title"],
                "watch": first_line(&seen["watch"]),
                "shown": first_line(&seen["shown"]),
                "rows": seen["rows"],
                "folders_screen": heading.join(" / "),
                "music_folders": music_folders,
                "web_view": seen["web_view"],
                "window": window_title,
            })
            .to_string(),
        )
    }

    /// Removes the check's folders.
    pub(crate) fn tidy(&mut self) {
        let _ = std::fs::remove_dir_all(&self.scratch.folder);
    }
}

/// The page's answer as JSON. The web view hands the script's result over as
/// JSON, and the script's result is itself a JSON text: so it is read twice.
fn page_answer(answer: &str) -> serde_json::Value {
    match serde_json::from_str::<serde_json::Value>(answer) {
        Ok(serde_json::Value::String(inner)) => {
            serde_json::from_str(&inner).unwrap_or_else(|_| serde_json::json!({ "error": inner }))
        }
        Ok(other) => other,
        Err(_) => serde_json::json!({ "error": answer }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check() -> Check {
        Check::new(Scratch {
            folder: PathBuf::from("/nonexistent/wristband-self-check-test"),
        })
    }

    #[test]
    fn the_page_is_up_when_it_shows_the_watch_and_rows() {
        let page = serde_json::json!({
            "title": "Wristband",
            "watch": "\n Simulated watch \n1.2 GB free",
            "shown": "Library · 2",
            "rows": 2,
            "folders": { "heading": "Wristband\nFOLDERS", "music": 1 },
            "web_view": "AppleWebKit"
        })
        .to_string();
        // As the web view hands it over: the text as a JSON string.
        let answer = serde_json::Value::String(page).to_string();
        let seen = check()
            .answer(&answer, "Wristband")
            .expect("the page is up");
        let seen: serde_json::Value = serde_json::from_str(&seen).unwrap();
        assert_eq!(seen["window"], "Wristband");
        assert_eq!(seen["folders_screen"], "Wristband / FOLDERS");
        assert_eq!(seen["music_folders"], 1);
        assert_eq!(seen["watch"], "Simulated watch");
        assert_eq!(seen["rows"], 2);
        assert_eq!(seen["web_view"], "AppleWebKit");
    }

    #[test]
    fn the_page_is_not_up_without_rows_or_without_the_watch() {
        let mut check = check();
        for page in [
            serde_json::json!({ "watch": "Simulated watch", "rows": 0 }),
            serde_json::json!({ "watch": "", "rows": 3 }),
            serde_json::json!({ "error": "ReferenceError" }),
        ] {
            assert_eq!(check.answer(&page.to_string(), "Wristband"), None);
        }
        assert!(check.why_it_failed().contains("ReferenceError"));
    }

    /// The check is over only once "Folders" has opened in this web view
    /// too: the panes alone are not enough.
    #[test]
    fn the_page_is_not_up_until_the_folders_screen_shows_its_fields() {
        let mut check = check();
        let panes = serde_json::json!({ "watch": "Simulated watch", "rows": 2 });
        for folders in [
            serde_json::Value::Null,
            serde_json::json!({ "heading": "Wristband\nFOLDERS", "music": 0 }),
            serde_json::json!({ "heading": "", "music": 1 }),
        ] {
            let mut page = panes.clone();
            page["folders"] = folders;
            assert_eq!(check.answer(&page.to_string(), "Wristband"), None, "{page}");
        }
        assert!(check.why_it_failed().contains("\"music\":1"));
    }

    #[test]
    fn an_answer_that_is_no_json_is_kept_as_the_reason() {
        let mut check = check();
        assert_eq!(check.answer("not json", "Wristband"), None);
        assert!(check.why_it_failed().contains("not json"));
    }

    #[test]
    fn the_short_sound_is_a_wav_file_of_the_size_it_says() {
        let wav = short_sound();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        let riff = u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize;
        assert_eq!(riff + 8, wav.len());
    }

    #[test]
    fn a_path_with_a_quote_or_a_backslash_is_valid_toml_text() {
        assert_eq!(toml_text(Path::new("/a/b")), "\"/a/b\"");
        assert_eq!(toml_text(Path::new("/a\"b\\c")), "\"/a\\\"b\\\\c\"");
    }
}
