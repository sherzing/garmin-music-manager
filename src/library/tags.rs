//! Reading tags and telling the audio format, with lofty.

use std::path::Path;

use lofty::config::ParseOptions;
use lofty::file::{AudioFile as _, TaggedFile, TaggedFileExt};
use lofty::mp4::{Mp4Codec, Mp4File};
use lofty::probe::Probe;
use lofty::tag::{ItemKey, Tag};

use super::Tags;

/// The audio file extensions the library knows, in lower case, and whether
/// the watch plays them as they are.
pub(crate) fn audio_extension(path: &Path) -> Option<(String, bool)> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let playable = match extension.as_str() {
        "mp3" | "m4a" | "aac" | "m4b" | "wav" => true,
        "flac" | "ogg" | "oga" | "opus" | "wma" => false,
        _ => return None,
    };
    Some((extension, playable))
}

/// What reading one file gives: its tags, its format and whether the watch
/// can play it as it is.
pub(crate) struct Read {
    pub tags: Tags,
    pub format: String,
    pub needs_converting: bool,
}

/// Reads the tags of an audio file. A file whose tags cannot be read is still
/// an audio file: it gets empty tags.
pub(crate) fn read(path: &Path, extension: &str, playable: bool) -> Read {
    let mut format = extension.to_string();
    let mut needs_converting = !playable;
    let tagged: Option<TaggedFile> = if matches!(extension, "m4a" | "m4b") {
        // Apple Lossless sits in the same container as AAC: ask the codec.
        std::fs::File::open(path)
            .ok()
            .and_then(|mut file| {
                // Properties stay on here: they hold the codec.
                let options = ParseOptions::new().read_cover_art(false);
                Mp4File::read_from(&mut std::io::BufReader::new(&mut file), options).ok()
            })
            .map(|mp4| {
                if mp4.properties().codec() == Some(Mp4Codec::ALAC) {
                    format = "alac".to_string();
                    needs_converting = true;
                }
                mp4.into()
            })
    } else {
        // Tags only: audio properties can mean reading far into the file,
        // which is slow on a network share, and cover art is not needed.
        let options = ParseOptions::new()
            .read_properties(false)
            .read_cover_art(false);
        Probe::open(path)
            .ok()
            .map(|probe| probe.options(options))
            .and_then(|probe| probe.read().ok())
    };
    let tags = tagged
        .as_ref()
        .and_then(|file| file.primary_tag().or_else(|| file.first_tag()))
        .map(tags_of)
        .unwrap_or_default();
    Read {
        tags,
        format,
        needs_converting,
    }
}

fn tags_of(tag: &Tag) -> Tags {
    let text = |key: ItemKey| {
        tag.get_string(key)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let number = |key: ItemKey| {
        tag.get_string(key)
            .and_then(|s| s.split('/').next())
            .and_then(|s| s.trim().parse().ok())
    };
    Tags {
        title: text(ItemKey::TrackTitle),
        artist: text(ItemKey::TrackArtist),
        album: text(ItemKey::AlbumTitle),
        album_artist: text(ItemKey::AlbumArtist),
        number: number(ItemKey::TrackNumber),
        disc: number(ItemKey::DiscNumber),
    }
}
