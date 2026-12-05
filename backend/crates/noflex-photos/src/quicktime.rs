// SPDX-License-Identifier: AGPL-3.0-only

//! What a clip's QuickTime or MP4 header says about it: the Live Photo
//! ContentIdentifier, when and where it was recorded.
//!
//! Only the `moov` box is read, found by walking the top-level boxes, so a
//! clip of any length costs a few seeks and its header.

use std::io::{Read, Seek, SeekFrom};

use time::{OffsetDateTime, UtcOffset};

use crate::{CaptureTime, GeoPoint};

/// The largest `moov` read; past it the header isn't a phone's.
const MAX_MOOV: u64 = 32 << 20;
/// Seconds from QuickTime's epoch, 1904, to Unix's.
const EPOCH_1904: i64 = 2_082_844_800;

const CONTENT_IDENTIFIER: &str = "com.apple.quicktime.content.identifier";
const CREATION_DATE: &str = "com.apple.quicktime.creationdate";
const LOCATION: &str = "com.apple.quicktime.location.ISO6709";

/// What a clip's header says. Every field is what it recorded, if
/// anything.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClipMetadata {
    /// The Apple ContentIdentifier a Live Photo's clip shares with its still.
    pub content_id: Option<String>,
    pub taken_at: Option<CaptureTime>,
    pub location: Option<GeoPoint>,
}

/// Read what the clip in `reader` says about itself. A file that isn't a
/// QuickTime or MP4 file, or whose header is broken, reads as nothing.
pub fn read_clip<R: Read + Seek>(reader: &mut R) -> ClipMetadata {
    find_moov(reader)
        .map(|moov| from_moov(&moov))
        .unwrap_or_default()
}

fn find_moov<R: Read + Seek>(reader: &mut R) -> Option<Vec<u8>> {
    let len = reader.seek(SeekFrom::End(0)).ok()?;
    let mut at = 0u64;
    while at + 8 <= len {
        reader.seek(SeekFrom::Start(at)).ok()?;
        let mut header = [0u8; 16];
        reader.read_exact(&mut header[..8]).ok()?;
        let mut size = u64::from(u32::from_be_bytes(header[..4].try_into().ok()?));
        let mut head = 8;
        if size == 1 {
            reader.read_exact(&mut header[8..16]).ok()?;
            size = u64::from_be_bytes(header[8..16].try_into().ok()?);
            head = 16;
        } else if size == 0 {
            size = len - at;
        }
        if size < head {
            return None;
        }
        if &header[4..8] == b"moov" {
            let body = size - head;
            if body > MAX_MOOV {
                return None;
            }
            let mut moov = vec![0u8; usize::try_from(body).ok()?];
            reader.read_exact(&mut moov).ok()?;
            return Some(moov);
        }
        at = at.checked_add(size)?;
    }
    None
}

/// The boxes directly inside `body`, as (type, contents).
fn children(body: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        let header = body.get(at..at + 8)?;
        let size = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
        let (size, head) = match size {
            0 => (body.len() - at, 8),
            1 => {
                let wide = body.get(at + 8..at + 16)?;
                (
                    usize::try_from(u64::from_be_bytes(wide.try_into().ok()?)).ok()?,
                    16,
                )
            }
            size => (size, 8),
        };
        if size < head || at + size > body.len() {
            return None;
        }
        let found = (&header[4..8], &body[at + head..at + size]);
        at += size;
        Some(found)
    })
}

fn child<'a>(body: &'a [u8], kind: &[u8]) -> Option<&'a [u8]> {
    children(body).find(|(k, _)| *k == kind).map(|(_, b)| b)
}

fn from_moov(moov: &[u8]) -> ClipMetadata {
    let mut out = ClipMetadata::default();
    // iPhones keep the keys in moov's meta, ffmpeg in udta's.
    let keyed = [
        child(moov, b"meta"),
        child(moov, b"udta").and_then(|udta| child(udta, b"meta")),
    ]
    .into_iter()
    .flatten()
    .flat_map(keyed_metadata)
    .collect::<Vec<_>>();
    for (key, value) in &keyed {
        match key.as_str() {
            CONTENT_IDENTIFIER => out.content_id = Some(value.clone()),
            CREATION_DATE => out.taken_at = parse_apple_date(value),
            LOCATION => out.location = parse_iso6709(value),
            _ => {}
        }
    }
    if out.taken_at.is_none() {
        out.taken_at = child(moov, b"mvhd").and_then(movie_created);
    }
    if out.location.is_none() {
        out.location = child(moov, b"udta")
            .and_then(|udta| child(udta, b"\xA9xyz"))
            .and_then(|xyz| xyz.get(4..))
            .and_then(|text| parse_iso6709(&String::from_utf8_lossy(text)));
    }
    out
}

/// QuickTime's `meta`: `keys` names each entry of `ilst` by its 1-based
/// index. ISO's `meta` is a full box, QuickTime's isn't; both are read.
fn keyed_metadata(meta: &[u8]) -> Vec<(String, String)> {
    let meta = if meta.get(4..8) == Some(b"hdlr") {
        meta
    } else {
        meta.get(4..).unwrap_or_default()
    };
    let Some(keys) = child(meta, b"keys") else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut at = 8usize;
    while let Some(header) = keys.get(at..at + 8) {
        let size = u32::from_be_bytes(header[..4].try_into().unwrap_or_default()) as usize;
        if size < 8 || at + size > keys.len() {
            break;
        }
        names.push(String::from_utf8_lossy(&keys[at + 8..at + size]).into_owned());
        at += size;
    }
    let Some(list) = child(meta, b"ilst") else {
        return Vec::new();
    };
    children(list)
        .filter_map(|(index, entry)| {
            let index = u32::from_be_bytes(index.try_into().ok()?) as usize;
            let name = names.get(index.checked_sub(1)?)?;
            let data = child(entry, b"data")?;
            // A type indicator and a locale come before the value.
            let value = String::from_utf8(data.get(8..)?.to_vec()).ok()?;
            Some((name.clone(), value.trim_end_matches('\0').to_string()))
        })
        .collect()
}

/// `2026-07-04T21:15:30-0700`, as Apple writes it.
fn parse_apple_date(text: &str) -> Option<CaptureTime> {
    let text = text.trim();
    let (datetime, offset) = match text.len().checked_sub(5).map(|i| text.split_at(i)) {
        Some((head, tail))
            if (tail.starts_with('+') || tail.starts_with('-'))
                && tail[1..].bytes().all(|b| b.is_ascii_digit()) =>
        {
            (head, Some(format!("{}:{}", &tail[..3], &tail[3..])))
        }
        _ => (text, None),
    };
    let iso = match offset {
        Some(offset) => format!("{datetime}{offset}"),
        None => datetime.to_string(),
    };
    crate::xmp::parse_iso(&iso)
}

/// `mvhd`'s creation time: seconds since 1904, in UTC. Phones that write
/// nothing else write this, but zero is "unset".
fn movie_created(mvhd: &[u8]) -> Option<CaptureTime> {
    let seconds = match mvhd.first()? {
        1 => u64::from_be_bytes(mvhd.get(4..12)?.try_into().ok()?),
        _ => u64::from(u32::from_be_bytes(mvhd.get(4..8)?.try_into().ok()?)),
    };
    if seconds == 0 {
        return None;
    }
    let at = OffsetDateTime::from_unix_timestamp(i64::try_from(seconds).ok()? - EPOCH_1904).ok()?;
    Some(CaptureTime {
        local: time::PrimitiveDateTime::new(at.date(), at.time()),
        offset: Some(UtcOffset::UTC),
    })
}

/// ISO 6709 as phones write it: `+37.7858-122.4064+010.000/`.
fn parse_iso6709(text: &str) -> Option<GeoPoint> {
    let text = text.trim().trim_end_matches('/');
    let mut numbers = Vec::new();
    let mut start = 0;
    for (i, c) in text.char_indices().skip(1) {
        if c == '+' || c == '-' {
            numbers.push(&text[start..i]);
            start = i;
        }
    }
    numbers.push(&text[start..]);
    let mut values = numbers.iter().map(|n| n.parse::<f64>().ok());
    let latitude = values.next()??;
    let longitude = values.next()??;
    GeoPoint::new(latitude, longitude, values.next().flatten())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Cursor;

    use time::macros::{datetime, offset};

    use super::*;

    fn atom(kind: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(body.len() + 8)
            .unwrap()
            .to_be_bytes()
            .to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    /// A QuickTime file as an iPhone writes a Live Photo's clip: `ftyp`,
    /// `mdat`, then `moov` with keyed metadata, inside `udta` as ffmpeg
    /// writes it if `in_udta`.
    pub(crate) fn live_clip(content_id: &str, created: &str, in_udta: bool) -> Vec<u8> {
        let mut keys = vec![0u8; 4];
        keys.extend_from_slice(&2u32.to_be_bytes());
        for key in [CONTENT_IDENTIFIER, CREATION_DATE] {
            keys.extend_from_slice(&u32::try_from(key.len() + 8).unwrap().to_be_bytes());
            keys.extend_from_slice(b"mdta");
            keys.extend_from_slice(key.as_bytes());
        }
        let mut ilst = Vec::new();
        for (index, value) in [(1u32, content_id), (2, created)] {
            let mut data = 1u32.to_be_bytes().to_vec();
            data.extend_from_slice(&[0; 4]);
            data.extend_from_slice(value.as_bytes());
            ilst.extend(atom(&index.to_be_bytes(), &atom(b"data", &data)));
        }
        let mut meta = atom(b"hdlr", &[0; 25]);
        meta.extend(atom(b"keys", &keys));
        meta.extend(atom(b"ilst", &ilst));
        let mut mvhd = vec![0u8; 100];
        mvhd[4..8].copy_from_slice(&3_900_000_000u32.to_be_bytes());
        let mut moov = atom(b"mvhd", &mvhd);
        let meta = atom(b"meta", &meta);
        moov.extend(if in_udta { atom(b"udta", &meta) } else { meta });
        let mut file = atom(b"ftyp", b"qt  \0\0\0\0qt  ");
        file.extend(atom(b"mdat", &[9; 1000]));
        file.extend(atom(b"moov", &moov));
        file
    }

    #[test]
    fn reads_a_live_photo_clip() {
        let file = live_clip("B1B2C3D4-0000", "2026-07-04T21:15:30-0700", false);
        let clip = read_clip(&mut Cursor::new(file));
        assert_eq!(clip.content_id.as_deref(), Some("B1B2C3D4-0000"));
        let file = live_clip("B1B2C3D4-0000", "2026-07-04T21:15:30-0700", true);
        assert_eq!(
            read_clip(&mut Cursor::new(file)).content_id.as_deref(),
            Some("B1B2C3D4-0000")
        );
        assert_eq!(
            clip.taken_at,
            Some(CaptureTime {
                local: datetime!(2026-07-04 21:15:30),
                offset: Some(offset!(-7)),
            })
        );
    }

    #[test]
    fn falls_back_to_the_movie_header_and_reads_places() {
        let mut mvhd = vec![0u8; 100];
        mvhd[4..8].copy_from_slice(&3_900_000_000u32.to_be_bytes());
        let mut moov = atom(b"mvhd", &mvhd);
        moov.extend(atom(
            b"udta",
            &atom(b"\xA9xyz", b"\0\x12\x15\xC7+37.7858-122.4064/"),
        ));
        let mut file = atom(b"ftyp", b"mp42\0\0\0\0");
        file.extend(atom(b"moov", &moov));
        let clip = read_clip(&mut Cursor::new(file));
        assert_eq!(clip.content_id, None);
        assert_eq!(
            clip.taken_at.map(|t| t.at_offset(UtcOffset::UTC)),
            Some(datetime!(2027-08-01 21:20:00 UTC))
        );
        let place = clip.location.expect("place");
        assert!((place.latitude - 37.7858).abs() < 1e-9);
        assert!((place.longitude + 122.4064).abs() < 1e-9);
        assert_eq!(
            read_clip(&mut Cursor::new(b"not a movie".to_vec())),
            ClipMetadata::default()
        );
    }
}
