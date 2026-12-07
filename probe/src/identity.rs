//! `GARMIN/GarminDevice.xml` holds the watch's serial number and unlock codes. This module is
//! the only place that reads it, and only for `media-folders`: the bytes stay in memory, the
//! parser keeps the media `DataType` entries (name, path, extension, direction) and nothing
//! else, and the bytes are dropped. The file is never written to disk and never printed.

use quick_xml::events::Event;
use quick_xml::Reader;

/// The exact name of the identity file (compared case-insensitively).
pub const IDENTITY_FILE: &str = "GarminDevice.xml";

pub fn is_identity_file(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case(IDENTITY_FILE)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeclaredFile {
    pub path: Option<String>,
    pub extension: Option<String>,
    pub direction: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaDataType {
    pub name: String,
    pub files: Vec<DeclaredFile>,
}

#[derive(Debug, Default)]
pub struct MediaFolders {
    pub media: Vec<MediaDataType>,
    /// How many non-media `DataType` entries were dropped. A count, never their content.
    pub other_data_types: usize,
}

/// Whether a `DataType` name is one of the declared media kinds we keep.
fn is_media_kind(name: &str) -> bool {
    name.to_ascii_uppercase().starts_with("MEDIA_")
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Name,
    Path,
    Extension,
    Direction,
}

/// Extract the media folders. Takes ownership of the bytes so they are dropped here.
pub fn extract_media_folders(xml: Vec<u8>) -> anyhow::Result<MediaFolders> {
    let result = parse(&xml);
    drop(xml);
    result
}

fn parse(xml: &[u8]) -> anyhow::Result<MediaFolders> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);

    let mut out = MediaFolders::default();
    let mut stack: Vec<Vec<u8>> = Vec::new();
    let mut current: Option<MediaDataType> = None;
    let mut field: Option<Field> = None;
    let mut text = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Err(e) => anyhow::bail!(
                "could not parse the identity file at byte {}: {e}",
                reader.error_position()
            ),
            Ok(Event::Eof) => break,
            Ok(Event::Start(e)) => {
                let local = e.local_name().as_ref().to_vec();
                let parent = stack.last().map(|p| p.as_slice());
                match local.as_slice() {
                    b"DataType" => current = Some(MediaDataType::default()),
                    b"File" if current.is_some() => {
                        if let Some(c) = current.as_mut() {
                            c.files.push(DeclaredFile::default());
                        }
                    }
                    b"Name" if current.is_some() && parent == Some(b"DataType") => {
                        field = Some(Field::Name)
                    }
                    b"Path" if in_file(&stack) => field = Some(Field::Path),
                    b"FileExtension" if in_file(&stack) => field = Some(Field::Extension),
                    b"TransferDirection" if in_file(&stack) => field = Some(Field::Direction),
                    _ => {}
                }
                text.clear();
                stack.push(local);
            }
            Ok(Event::Text(t)) => {
                if field.is_some() {
                    text.push_str(&t.decode()?);
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if field.is_some() {
                    let s = match r.decode()?.as_ref() {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    };
                    text.push_str(s);
                }
            }
            Ok(Event::End(_)) => {
                let local = stack.pop().unwrap_or_default();
                if let (Some(f), Some(c)) = (field, current.as_mut()) {
                    let value = std::mem::take(&mut text);
                    match f {
                        Field::Name => c.name = value,
                        Field::Path => set_last(c, |d| d.path = Some(value)),
                        Field::Extension => set_last(c, |d| d.extension = Some(value)),
                        Field::Direction => set_last(c, |d| d.direction = Some(value)),
                    }
                    field = None;
                }
                if local.as_slice() == b"DataType" {
                    if let Some(c) = current.take() {
                        if is_media_kind(&c.name) {
                            out.media.push(c);
                        } else {
                            out.other_data_types += 1;
                        }
                    }
                }
            }
            Ok(_) => {}
        }
        buf.clear();
    }
    text.clear();
    Ok(out)
}

fn in_file(stack: &[Vec<u8>]) -> bool {
    stack.iter().any(|s| s.as_slice() == b"File")
        && stack.iter().any(|s| s.as_slice() == b"DataType")
}

fn set_last(c: &mut MediaDataType, f: impl FnOnce(&mut DeclaredFile)) {
    if c.files.is_empty() {
        c.files.push(DeclaredFile::default());
    }
    if let Some(last) = c.files.last_mut() {
        f(last);
    }
}

/// A synthetic identity file for the virtual watch. Everything in it is made up; the
/// `SENTINEL` strings exist so a test can prove they never reach stdout or disk.
pub const FAKE_IDENTITY_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Device xmlns="http://www.garmin.com/xmlschemas/GarminDevice/v2">
  <Model>
    <PartNumber>000-00000-00</PartNumber>
    <SoftwareVersion>100</SoftwareVersion>
    <Description>Virtual watch for gmm-probe</Description>
  </Model>
  <Id>SENTINEL-FAKE-UNIT-ID-0000000000</Id>
  <MassStorageMode>
    <DataType>
      <Name>GPSData</Name>
      <File>
        <Location><Path>GARMIN/SENTINEL-NON-MEDIA-PATH</Path><FileExtension>FIT</FileExtension></Location>
        <TransferDirection>OutputFromUnit</TransferDirection>
      </File>
    </DataType>
    <DataType>
      <Name>MEDIA_TRACK</Name>
      <File>
        <Location><Path>Music</Path><FileExtension>MP3</FileExtension></Location>
        <TransferDirection>InputToUnit</TransferDirection>
      </File>
      <File>
        <Location><Path>Music</Path><FileExtension>M4A</FileExtension></Location>
        <TransferDirection>InputToUnit</TransferDirection>
      </File>
    </DataType>
    <DataType>
      <Name>MEDIA_PODCAST</Name>
      <File>
        <Location><Path>Podcasts</Path><FileExtension>MP3</FileExtension></Location>
        <TransferDirection>InputToUnit</TransferDirection>
      </File>
    </DataType>
    <DataType>
      <Name>MEDIA_AUDIOBOOK</Name>
      <File>
        <Location><Path>Audiobooks</Path><FileExtension>M4B</FileExtension></Location>
        <TransferDirection>InputToUnit</TransferDirection>
      </File>
    </DataType>
    <DataType>
      <Name>MEDIA_PLAYLIST</Name>
      <File>
        <Location><Path>Music</Path><FileExtension>M3U8</FileExtension></Location>
        <TransferDirection>InputOutput</TransferDirection>
      </File>
    </DataType>
  </MassStorageMode>
  <Extensions>
    <UnlockCode>SENTINEL-FAKE-UNLOCK-CODE</UnlockCode>
    <SerialNumber>SENTINEL-FAKE-SERIAL</SerialNumber>
  </Extensions>
</Device>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_media_entries() {
        let m = extract_media_folders(FAKE_IDENTITY_XML.as_bytes().to_vec()).unwrap();
        let names: Vec<_> = m.media.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "MEDIA_TRACK",
                "MEDIA_PODCAST",
                "MEDIA_AUDIOBOOK",
                "MEDIA_PLAYLIST"
            ]
        );
        assert_eq!(m.other_data_types, 1);
        assert_eq!(m.media[0].files.len(), 2);
        assert_eq!(m.media[0].files[1].extension.as_deref(), Some("M4A"));
        assert_eq!(
            m.media[3].files[0].direction.as_deref(),
            Some("InputOutput")
        );
    }

    #[test]
    fn nothing_sensitive_survives_extraction() {
        let m = extract_media_folders(FAKE_IDENTITY_XML.as_bytes().to_vec()).unwrap();
        let everything = format!("{m:?}");
        assert!(!everything.contains("SENTINEL"), "leaked: {everything}");
    }

    #[test]
    fn identity_file_name_match_ignores_case() {
        assert!(is_identity_file("garmindevice.XML"));
        assert!(!is_identity_file("GarminDevice.xml.bak"));
    }
}
