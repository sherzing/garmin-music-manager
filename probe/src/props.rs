//! MTP object properties: names from the MTP 1.1 specification, and decoding of raw values.

use serde_json::{json, Value};

/// Name of an object property code, from the MTP specification.
pub fn prop_name(code: u16) -> &'static str {
    match code {
        0xDC01 => "StorageID",
        0xDC02 => "ObjectFormat",
        0xDC03 => "ProtectionStatus",
        0xDC04 => "ObjectSize",
        0xDC05 => "AssociationType",
        0xDC06 => "AssociationDesc",
        0xDC07 => "ObjectFileName",
        0xDC08 => "DateCreated",
        0xDC09 => "DateModified",
        0xDC0A => "Keywords",
        0xDC0B => "ParentObject",
        0xDC0C => "AllowedFolderContents",
        0xDC0D => "Hidden",
        0xDC0E => "SystemObject",
        0xDC41 => "PersistentUniqueObjectIdentifier",
        0xDC42 => "SyncID",
        0xDC43 => "PropertyBag",
        0xDC44 => "Name",
        0xDC45 => "CreatedBy",
        0xDC46 => "Artist",
        0xDC47 => "DateAuthored",
        0xDC48 => "Description",
        0xDC49 => "URLReference",
        0xDC4A => "LanguageLocale",
        0xDC4B => "CopyrightInformation",
        0xDC4C => "Source",
        0xDC4D => "OriginLocation",
        0xDC4E => "DateAdded",
        0xDC4F => "NonConsumable",
        0xDC50 => "CorruptUnplayable",
        0xDC51 => "ProducerSerialNumber",
        0xDC81 => "RepresentativeSampleFormat",
        0xDC82 => "RepresentativeSampleSize",
        0xDC83 => "RepresentativeSampleHeight",
        0xDC84 => "RepresentativeSampleWidth",
        0xDC85 => "RepresentativeSampleDuration",
        0xDC86 => "RepresentativeSampleData",
        0xDC87 => "Width",
        0xDC88 => "Height",
        0xDC89 => "Duration",
        0xDC8A => "Rating",
        0xDC8B => "Track",
        0xDC8C => "Genre",
        0xDC8D => "Credits",
        0xDC8E => "Lyrics",
        0xDC8F => "SubscriptionContentID",
        0xDC90 => "ProducedBy",
        0xDC91 => "UseCount",
        0xDC92 => "SkipCount",
        0xDC93 => "LastAccessed",
        0xDC94 => "ParentalRating",
        0xDC95 => "MetaGenre",
        0xDC96 => "Composer",
        0xDC97 => "EffectiveRating",
        0xDC98 => "Subtitle",
        0xDC99 => "OriginalReleaseDate",
        0xDC9A => "AlbumName",
        0xDC9B => "AlbumArtist",
        0xDC9C => "Mood",
        0xDC9D => "DRMStatus",
        0xDC9E => "SubDescription",
        0xDCD1 => "IsCropped",
        0xDCD2 => "IsColourCorrected",
        0xDCD3 => "ImageBitDepth",
        0xDCD4 => "Fnumber",
        0xDCD5 => "ExposureTime",
        0xDCD6 => "ExposureIndex",
        0xDE91 => "TotalBitRate",
        0xDE92 => "BitrateType",
        0xDE93 => "SampleRate",
        0xDE94 => "NumberOfChannels",
        0xDE95 => "AudioBitDepth",
        0xDE97 => "ScanType",
        0xDE99 => "AudioWAVECodec",
        0xDE9A => "AudioBitRate",
        0xDE9B => "VideoFourCCCodec",
        0xDE9C => "VideoBitRate",
        0xDE9D => "FramesPerThousandSeconds",
        0xDE9E => "KeyFrameDistance",
        0xDE9F => "BufferSize",
        0xDEA0 => "EncodingQuality",
        0xDEA1 => "EncodingProfile",
        _ => "?",
    }
}

/// The properties that could carry a "listened" signal.
pub fn is_play_state(code: u16) -> bool {
    matches!(code, 0xDC91..=0xDC93)
}

/// Data types from the MTP specification for the properties tried when the watch cannot
/// list its supported properties (GetObjectPropsSupported missing). 0xFFFF = string.
pub const FALLBACK_PROPS: &[(u16, u16)] = &[
    (0xDC01, 0x0006),
    (0xDC02, 0x0004),
    (0xDC03, 0x0004),
    (0xDC04, 0x0008),
    (0xDC07, 0xFFFF),
    (0xDC08, 0xFFFF),
    (0xDC09, 0xFFFF),
    (0xDC0B, 0x0006),
    (0xDC41, 0x000A),
    (0xDC44, 0xFFFF),
    (0xDC46, 0xFFFF),
    (0xDC4E, 0xFFFF),
    (0xDC89, 0x0006),
    (0xDC8A, 0x0004),
    (0xDC8B, 0x0004),
    (0xDC8C, 0xFFFF),
    (0xDC91, 0x0006),
    (0xDC92, 0x0006),
    (0xDC93, 0xFFFF),
    (0xDC96, 0xFFFF),
    (0xDC99, 0xFFFF),
    (0xDC9A, 0xFFFF),
    (0xDC9B, 0xFFFF),
];

pub fn type_name(t: u16) -> String {
    let base = match t & 0x0FFF {
        0x0001 => "INT8",
        0x0002 => "UINT8",
        0x0003 => "INT16",
        0x0004 => "UINT16",
        0x0005 => "INT32",
        0x0006 => "UINT32",
        0x0007 => "INT64",
        0x0008 => "UINT64",
        0x0009 => "INT128",
        0x000A => "UINT128",
        0x0FFF if t == 0xFFFF => "STR",
        _ => "?",
    };
    if t == 0xFFFF {
        "STR".into()
    } else if t & 0x4000 != 0 {
        format!("A{base}")
    } else {
        base.into()
    }
}

/// The start of an ObjectPropDesc dataset: (property code, data type, get/set).
pub fn parse_prop_desc_head(d: &[u8]) -> Option<(u16, u16, u8)> {
    if d.len() < 5 {
        return None;
    }
    Some((
        u16::from_le_bytes([d[0], d[1]]),
        u16::from_le_bytes([d[2], d[3]]),
        d[4],
    ))
}

/// A PTP `AUINT16` array: u32 count then u16 values.
pub fn parse_u16_array(d: &[u8]) -> Option<Vec<u16>> {
    if d.len() < 4 {
        return None;
    }
    let n = u32::from_le_bytes([d[0], d[1], d[2], d[3]]) as usize;
    let body = d.get(4..4 + n * 2)?;
    Some(
        body.as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect(),
    )
}

fn int_size(t: u16) -> Option<usize> {
    match t & 0x0FFF {
        1 | 2 => Some(1),
        3 | 4 => Some(2),
        5 | 6 => Some(4),
        7 | 8 => Some(8),
        9 | 10 => Some(16),
        _ => None,
    }
}

fn int_value(t: u16, b: &[u8]) -> Value {
    let signed = (t & 0x0FFF) % 2 == 1;
    match b.len() {
        1 => {
            if signed {
                json!(b[0] as i8)
            } else {
                json!(b[0])
            }
        }
        2 => {
            let v = u16::from_le_bytes([b[0], b[1]]);
            if signed {
                json!(v as i16)
            } else {
                json!(v)
            }
        }
        4 => {
            let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            if signed {
                json!(v as i32)
            } else {
                json!(v)
            }
        }
        8 => {
            let v = u64::from_le_bytes(b.try_into().unwrap());
            if signed {
                json!(v as i64)
            } else {
                json!(v)
            }
        }
        _ => json!(hex(b)),
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Decode a raw property value of PTP data type `t` into JSON.
pub fn decode(t: u16, d: &[u8]) -> Value {
    if t == 0xFFFF {
        // u8 count of UTF-16 code units including the terminating null, then UTF-16LE.
        if d.is_empty() {
            return json!("");
        }
        let n = d[0] as usize;
        let units: Vec<u16> = d[1..]
            .as_chunks::<2>()
            .0
            .iter()
            .take(n)
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|&u| u != 0)
            .collect();
        return json!(String::from_utf16_lossy(&units));
    }
    if let Some(sz) = int_size(t) {
        if t & 0x4000 != 0 {
            if d.len() < 4 {
                return json!({ "raw": hex(d) });
            }
            let n = u32::from_le_bytes([d[0], d[1], d[2], d[3]]) as usize;
            let items: Vec<Value> = d[4..]
                .chunks_exact(sz)
                .take(n)
                .map(|c| int_value(t, c))
                .collect();
            return Value::Array(items);
        }
        if d.len() >= sz {
            return int_value(t, &d[..sz]);
        }
    }
    json!({ "raw": hex(d) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_strings_and_ints() {
        // "Ab" + null: count 3
        let s = [3u8, b'A', 0, b'b', 0, 0, 0];
        assert_eq!(decode(0xFFFF, &s), json!("Ab"));
        assert_eq!(decode(0x0006, &7u32.to_le_bytes()), json!(7));
        assert_eq!(decode(0x0004, &[2, 1]), json!(258));
        assert_eq!(decode(0x4004, &[2, 0, 0, 0, 1, 0, 2, 0]), json!([1, 2]));
    }

    #[test]
    fn names_the_play_state_props() {
        assert_eq!(prop_name(0xDC91), "UseCount");
        assert!(is_play_state(0xDC93));
        assert_eq!(type_name(0x4006), "AUINT32");
        assert_eq!(type_name(0xFFFF), "STR");
    }
}
