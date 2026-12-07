//! Small valid test audio, generated at run time with the `ffmpeg` program into a temp folder.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Tags<'a> {
    pub title: &'a str,
    pub album: &'a str,
    pub genre: Option<&'a str>,
    pub track: Option<u32>,
}

#[derive(Clone, Copy)]
pub enum Kind {
    /// MP3 with an ID3v2.3 tag.
    Mp3,
    /// AAC in an MP4 container with the .m4b extension.
    M4b,
}

/// Generate a tone of `seconds` length. `kbps` sets the size: about seconds * kbps / 8 KB.
pub fn generate(
    dir: &Path,
    file: &str,
    kind: Kind,
    seconds: u64,
    kbps: u32,
    tags: &Tags,
) -> Result<PathBuf> {
    let out = dir.join(file);
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-y",
        "-f",
        "lavfi",
        "-i",
    ])
    .arg(format!(
        "sine=frequency=440:sample_rate=44100:duration={seconds}"
    ));
    match kind {
        Kind::Mp3 => {
            cmd.args([
                "-c:a",
                "libmp3lame",
                "-id3v2_version",
                "3",
                "-write_id3v1",
                "1",
            ]);
        }
        Kind::M4b => {
            cmd.args(["-c:a", "aac", "-f", "ipod"]);
        }
    }
    cmd.arg("-b:a").arg(format!("{kbps}k"));
    cmd.args(["-metadata", &format!("title={}", tags.title)]);
    cmd.args(["-metadata", "artist=gmm-probe"]);
    cmd.args(["-metadata", "album_artist=gmm-probe"]);
    cmd.args(["-metadata", &format!("album={}", tags.album)]);
    if let Some(g) = tags.genre {
        cmd.args(["-metadata", &format!("genre={g}")]);
    }
    if let Some(t) = tags.track {
        cmd.args(["-metadata", &format!("track={t}")]);
    }
    cmd.arg(&out);
    let status = cmd
        .status()
        .context("could not run `ffmpeg`; install it (it is needed for the test audio)")?;
    if !status.success() {
        bail!("ffmpeg failed ({status}) generating {file}");
    }
    let len = std::fs::metadata(&out)?.len();
    if len == 0 {
        bail!("ffmpeg produced an empty {file}");
    }
    Ok(out)
}

/// Seconds of audio at `kbps` for roughly `mb` MiB.
pub fn seconds_for_mib(mb: u64, kbps: u32) -> u64 {
    (mb * 1024 * 1024 * 8 / (u64::from(kbps) * 1000)).max(1)
}
