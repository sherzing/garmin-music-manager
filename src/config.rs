//! The dotfile: which library folders hold which kind, and where the server
//! listens.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// `~/.config/garmin-music-manager/config.toml`, on Linux and on macOS.
/// `None` when the home folder is unknown.
pub fn default_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(
        PathBuf::from(home)
            .join(".config")
            .join("garmin-music-manager")
            .join("config.toml"),
    )
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub library: LibraryConfig,
    pub server: ServerConfig,
    pub convert: ConvertConfig,
}

/// Converting what the watch cannot play (spec C3, P2).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConvertConfig {
    /// The ffmpeg program: a path, or a name looked up like `ffmpeg` is.
    /// Unset: `ffmpeg` on the PATH, else in `/opt/homebrew/bin` or
    /// `/usr/local/bin`.
    pub ffmpeg: Option<PathBuf>,
}

/// Library folders per kind, and the playlist folders. A folder may hold
/// `*` in a folder name.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LibraryConfig {
    pub music: Vec<PathBuf>,
    pub podcasts: Vec<PathBuf>,
    pub audiobooks: Vec<PathBuf>,
    /// Folders whose `.m3u` and `.m3u8` files are playlists (spec PL1).
    pub playlists: Vec<PathBuf>,
}

impl LibraryConfig {
    /// Replaces a leading `~` in each folder with `home`.
    fn expand_home(&mut self, home: &Path) {
        for folder in self
            .music
            .iter_mut()
            .chain(&mut self.podcasts)
            .chain(&mut self.audiobooks)
            .chain(&mut self.playlists)
        {
            if let Ok(rest) = folder.strip_prefix("~") {
                *folder = home.join(rest);
            }
        }
    }
}

/// Where the server listens. Only this computer by default (spec P3).
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    pub address: String,
    pub port: u16,
    /// Host names the app answers to besides its address, `localhost` and
    /// this computer's name, such as a name on a private network.
    pub names: Vec<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            address: "127.0.0.1".to_string(),
            port: 8377,
            names: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Unreadable { path: PathBuf, reason: String },
    Invalid { path: PathBuf, reason: String },
}

/// The config as loaded, with where it came from.
#[derive(Debug)]
pub struct LoadedConfig {
    pub config: Config,
    pub path: PathBuf,
    /// False when there was no file at `path`; `config` then holds the defaults.
    pub found: bool,
    /// The library folders as written in the file, before a leading `~`
    /// is replaced.
    pub written: LibraryConfig,
}

impl LoadedConfig {
    /// A line for the user when there is no dotfile yet.
    pub fn note(&self) -> Option<String> {
        (!self.found).then(|| {
            format!(
                "No config file at {}. Starting with an empty library. \
                 Create that file and name your library folders under [library] \
                 (music, podcasts, audiobooks).",
                self.path.display()
            )
        })
    }
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Unreadable { path, reason } => {
                write!(
                    f,
                    "Cannot read the config file {}: {reason}",
                    path.display()
                )
            }
            ConfigError::Invalid { path, reason } => {
                write!(
                    f,
                    "The config file {} is not valid: {reason}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    /// Reads the dotfile. A missing file is not an error: the app starts with
    /// an empty library. A library folder that starts with `~` is taken from
    /// `home`.
    pub fn load(path: &Path, home: Option<&Path>) -> Result<LoadedConfig, ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(LoadedConfig {
                    config: Config::default(),
                    path: path.to_path_buf(),
                    found: false,
                    written: LibraryConfig::default(),
                });
            }
            Err(e) => {
                return Err(ConfigError::Unreadable {
                    path: path.to_path_buf(),
                    reason: e.to_string(),
                });
            }
        };
        let mut config: Config = toml::from_str(&text).map_err(|e| ConfigError::Invalid {
            path: path.to_path_buf(),
            reason: e.to_string(),
        })?;
        let written = config.library.clone();
        if let Some(home) = home {
            config.library.expand_home(home);
            if let Some(ffmpeg) = &mut config.convert.ffmpeg
                && let Ok(rest) = ffmpeg.strip_prefix("~")
            {
                *ffmpeg = home.join(rest);
            }
        }
        Ok(LoadedConfig {
            config,
            path: path.to_path_buf(),
            found: true,
            written,
        })
    }
}
