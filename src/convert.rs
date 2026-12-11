//! Converting what the watch cannot play to MP3 with the ffmpeg program
//! (spec C3, P2), and the temp files the copy sends from.
//!
//! ffmpeg is run as a separate program, never linked. Without it the copy
//! still copies everything that needs no converting.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::config::ConvertConfig;

/// Folders looked in after the PATH: a non-login shell on macOS lacks them,
/// and Homebrew puts ffmpeg there.
const MORE_FOLDERS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// What ffmpeg reports as metadata of an MP4 source that are not tags, so
/// they stay out of the converted file.
const NOT_TAGS: [&str; 6] = [
    "major_brand",
    "minor_version",
    "compatible_brands",
    "handler_name",
    "vendor_id",
    "language",
];

/// The ffmpeg program, if there is one.
#[derive(Clone, Debug)]
pub struct Converter {
    ffmpeg: Option<PathBuf>,
    note: Option<String>,
}

impl Converter {
    /// Finds ffmpeg: the program named in the dotfile under `[convert]
    /// ffmpeg`, else `ffmpeg` on the PATH, in `/opt/homebrew/bin` or in
    /// `/usr/local/bin`. A program named in the dotfile that is not there
    /// means no converting: the others are not tried.
    pub fn find(config: &ConvertConfig) -> Converter {
        match &config.ffmpeg {
            Some(named) => match locate(named) {
                Some(ffmpeg) => Converter::with(ffmpeg),
                None => Converter {
                    ffmpeg: None,
                    note: Some(format!(
                        "The ffmpeg program named in the dotfile ([convert] ffmpeg = \"{}\") \
                         was not found, so files the watch cannot play are not copied.",
                        named.display()
                    )),
                },
            },
            None => match locate(Path::new("ffmpeg")) {
                Some(ffmpeg) => Converter::with(ffmpeg),
                None => Converter {
                    ffmpeg: None,
                    note: Some(
                        "ffmpeg was not found (on the PATH, in /opt/homebrew/bin or in \
                         /usr/local/bin), so files the watch cannot play are not copied. \
                         Install ffmpeg, or name it in the dotfile under [convert] ffmpeg."
                            .to_string(),
                    ),
                },
            },
        }
    }

    fn with(ffmpeg: PathBuf) -> Converter {
        Converter {
            ffmpeg: Some(ffmpeg),
            note: None,
        }
    }

    /// The ffmpeg program found, if any.
    pub fn ffmpeg(&self) -> Option<&Path> {
        self.ffmpeg.as_deref()
    }

    /// Why there is no converting, when there is none.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Converts `source` to MP3 into `out` (libmp3lame, VBR quality 2),
    /// keeping its tags and cover art, with the genre set to `genre` when
    /// given. `source` is only read. Fails with ffmpeg's own words.
    pub(crate) fn to_mp3(
        &self,
        source: &Path,
        genre: Option<&str>,
        out: &TempFile,
    ) -> Result<(), String> {
        // The first audio stream, and the cover art (a picture stream, to
        // ffmpeg) when there is one, copied as it is.
        let mut args = ["-map", "0:a:0", "-map", "0:v:0?", "-c:v", "copy"]
            .map(String::from)
            .to_vec();
        // The file's tags, then those of its audio stream where the file has
        // none of that name (Ogg and Opus keep their tags on the stream).
        args.extend(["-map_metadata", "0", "-map_metadata", "0:s:a:0"].map(String::from));
        // Bookkeeping of the source container, not tags.
        for key in NOT_TAGS {
            args.extend(["-metadata".to_string(), format!("{key}=")]);
        }
        args.extend(["-c:a", "libmp3lame", "-q:a", "2"].map(String::from));
        args.extend(["-id3v2_version", "3", "-write_id3v1", "0"].map(String::from));
        if let Some(genre) = genre {
            args.extend(["-metadata".to_string(), format!("genre={genre}")]);
        }
        args.extend(["-f", "mp3"].map(String::from));
        self.run(source, &args, out)
    }

    /// Copies `source` into `out` with the genre set to `genre`, keeping
    /// everything else: an ffmpeg stream copy (no re-encoding) for MP4
    /// (`m4a`, `m4b`) and WAV. Fails when there is no ffmpeg.
    fn remux_with_genre(
        &self,
        source: &Path,
        format: &str,
        genre: &str,
        out: &TempFile,
    ) -> Result<(), String> {
        let muxer = if format == "wav" { "wav" } else { "ipod" };
        let mut args = [
            "-map",
            "0:a",
            "-map",
            "0:v?",
            "-map_metadata",
            "0",
            "-c",
            "copy",
        ]
        .map(String::from)
        .to_vec();
        args.extend(["-metadata".to_string(), format!("genre={genre}")]);
        args.extend(["-f".to_string(), muxer.to_string()]);
        self.run(source, &args, out)
    }

    /// Rewrites `source`, a file of `format` (one the watch plays as it is)
    /// that ffmpeg reads but whose container or tag is damaged, into `out`:
    /// its first audio stream copied as it is (no re-encoding), its tags as
    /// far as ffmpeg can read them, with the genre set to `genre` when given.
    /// Cover art is not kept. Fails with ffmpeg's own words.
    pub(crate) fn repair(
        &self,
        source: &Path,
        format: &str,
        genre: Option<&str>,
        out: &TempFile,
    ) -> Result<(), String> {
        let mut args = ["-map", "0:a:0", "-map_metadata", "0", "-c:a", "copy"]
            .map(String::from)
            .to_vec();
        if let Some(genre) = genre {
            args.extend(["-metadata".to_string(), format!("genre={genre}")]);
        }
        let muxer: &[&str] = match format {
            "mp3" => &["-id3v2_version", "3", "-write_id3v1", "0", "-f", "mp3"],
            "m4a" | "m4b" => &["-f", "ipod"],
            "aac" => &["-f", "adts"],
            "wav" => &["-f", "wav"],
            _ => return Err(format!("cannot repair a file of format {format}")),
        };
        args.extend(muxer.iter().map(|a| a.to_string()));
        self.run(source, &args, out)
    }

    /// Runs ffmpeg on `source` with the output options `args`, into `out`.
    fn run(&self, source: &Path, args: &[String], out: &TempFile) -> Result<(), String> {
        let Some(ffmpeg) = &self.ffmpeg else {
            return Err("ffmpeg was not found".to_string());
        };
        // `file:` keeps ffmpeg from reading a protocol or an option into a
        // file name.
        let output = Command::new(ffmpeg)
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(file_url(source))
            .args(args)
            .arg(file_url(out.path()))
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run {}: {e}", ffmpeg.display()))?;
        if output.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&output.stderr);
        // Every conversion maps the first audio stream; ffmpeg says this
        // when there is none, as in a video file named like audio.
        if said.contains("matches no streams") {
            return Err("the file has no audio in it".to_string());
        }
        let last = said
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .unwrap_or("no reason given");
        Err(format!("ffmpeg failed: {}", cut(last, 200)))
    }
}

/// A copy of the library file `source` (of format `format`) in a temp file
/// in `folder`, with its genre set to `genre`; `source` is only read. MP3
/// and AAC get it in their ID3v2 tag with lofty: the file is streamed into
/// the temp file and the tag rewritten in place, so a large file is never
/// held in memory. MP4 and WAV get it with an ffmpeg stream copy (lofty
/// would read those whole into memory), when there is ffmpeg. `None` when
/// the format cannot be tagged here: then the library file is sent as it
/// is.
pub(crate) fn with_genre(
    converter: &Converter,
    source: &Path,
    format: &str,
    genre: &str,
    folder: &Path,
) -> Result<Option<TempFile>, String> {
    let extension = source
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match format {
        "mp3" | "aac" => {
            let temp = TempFile::new(folder, &extension)
                .map_err(|e| format!("cannot make a temp file: {e}"))?;
            std::fs::copy(source, temp.path())
                .map_err(|e| format!("cannot read the library file: {e}"))?;
            set_id3v2_genre(temp.path(), format, genre)
                .map_err(|e| format!("cannot write the genre tag: {e}"))?;
            Ok(Some(temp))
        }
        "m4a" | "m4b" | "wav" if converter.ffmpeg().is_some() => {
            let temp = TempFile::new(folder, &extension)
                .map_err(|e| format!("cannot make a temp file: {e}"))?;
            converter.remux_with_genre(source, format, genre, &temp)?;
            Ok(Some(temp))
        }
        _ => Ok(None),
    }
}

/// Sets the genre in the ID3v2 tag of the MP3 or AAC file at `path`, made
/// from its ID3v1 tag when it has no ID3v2 tag. Written as ID3v2.3, which
/// players read most widely.
fn set_id3v2_genre(path: &Path, format: &str, genre: &str) -> Result<(), String> {
    use lofty::config::{ParseOptions, WriteOptions};
    use lofty::file::AudioFile as _;
    use lofty::id3::v2::Id3v2Tag;
    use lofty::tag::{Accessor, Tag, TagExt};

    let text = |e: &dyn std::fmt::Display| e.to_string();
    let mut file = std::fs::File::options()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| text(&e))?;
    let options = ParseOptions::new().read_properties(false);
    let (v2, v1) = if format == "aac" {
        let aac = lofty::aac::AacFile::read_from(&mut file, options).map_err(|e| text(&e))?;
        (aac.id3v2().cloned(), aac.id3v1().cloned())
    } else {
        let mpeg = lofty::mpeg::MpegFile::read_from(&mut file, options).map_err(|e| text(&e))?;
        (mpeg.id3v2().cloned(), mpeg.id3v1().cloned())
    };
    let mut tag = v2
        .or_else(|| v1.map(|v1| Id3v2Tag::from(Tag::from(v1))))
        .unwrap_or_default();
    tag.set_genre(genre.to_string());
    let mut write = WriteOptions::new();
    let write = write.use_id3v23(true);
    std::io::Seek::rewind(&mut file).map_err(|e| text(&e))?;
    tag.save_to(&mut file, write).map_err(|e| text(&e))
}

/// `path` as an ffmpeg file URL.
fn file_url(path: &Path) -> std::ffi::OsString {
    let mut url = std::ffi::OsString::from("file:");
    url.push(path);
    url
}

/// At most `limit` characters of `text`.
fn cut(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// `program` if it names a path, else the first program of that name in
/// the PATH's folders and then in [`MORE_FOLDERS`].
fn locate(program: &Path) -> Option<PathBuf> {
    if program.is_absolute() || program.components().count() > 1 {
        return is_program(program).then(|| program.to_path_buf());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|folder| !folder.as_os_str().is_empty())
        .chain(MORE_FOLDERS.iter().map(PathBuf::from))
        .map(|folder| folder.join(program))
        .find(|candidate| is_program(candidate))
}

/// Whether `path` is a file that can be run.
fn is_program(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

/// The start of the name of every temp file the copy makes.
const PREFIX: &str = "gmm-";

/// A file in the copy's temp folder, removed when it is dropped: after its
/// send, after a failed send, after a cancel, when the run breaks, and on a
/// panic.
#[derive(Debug)]
pub(crate) struct TempFile {
    path: PathBuf,
}

impl TempFile {
    /// A new empty file in `folder` (made if missing), ending in
    /// `.extension`, under a name no other temp file has.
    pub(crate) fn new(folder: &Path, extension: &str) -> std::io::Result<TempFile> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(folder)?;
        loop {
            let n = NEXT.fetch_add(1, Ordering::SeqCst);
            let path = folder.join(format!("{PREFIX}{}-{n}.{extension}", std::process::id()));
            match std::fs::File::options()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(TempFile { path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

/// Removes the temp files in `folder` that another process made: left by a
/// run that was killed before it could remove them. Only one program can
/// hold the watch, so no other copy is using them. Files of this process,
/// and files not named like the copy's, are left alone.
pub(crate) fn remove_left_over(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let ours = format!("{PREFIX}{}-", std::process::id());
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(PREFIX)
            && !name.starts_with(&ours)
            && entry.file_type().is_ok_and(|t| t.is_file())
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
