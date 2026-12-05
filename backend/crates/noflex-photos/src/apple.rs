// SPDX-License-Identifier: AGPL-3.0-only

//! The two things Apple's EXIF maker note says that matter here: the
//! ContentIdentifier a Live Photo's still shares with its clip, and the
//! BurstUUID a burst's frames share.
//!
//! The maker note is `Apple iOS\0`, a version, a byte order, then an IFD
//! whose offsets count from the start of the note.

const HEADER: &[u8] = b"Apple iOS\0";
const BURST_UUID: u16 = 0x000B;
const CONTENT_IDENTIFIER: u16 = 0x0011;
const ASCII: u16 = 2;

/// What an Apple maker note groups a photo by.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AppleNote {
    pub content_id: Option<String>,
    pub burst_id: Option<String>,
}

/// Read `note`, the maker note's bytes; anything not Apple's reads as
/// nothing.
pub(crate) fn read(note: &[u8]) -> AppleNote {
    let mut out = AppleNote::default();
    if !note.starts_with(HEADER) || note.len() < 16 {
        return out;
    }
    let big = match &note[12..14] {
        b"MM" => true,
        b"II" => false,
        _ => return out,
    };
    let u16_at = |at: usize| -> Option<u16> {
        let b: [u8; 2] = note.get(at..at + 2)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let b: [u8; 4] = note.get(at..at + 4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    };
    let Some(count) = u16_at(14) else {
        return out;
    };
    for entry in 0..usize::from(count) {
        let at = 16 + entry * 12;
        let (Some(tag), Some(kind), Some(len)) = (u16_at(at), u16_at(at + 2), u32_at(at + 4))
        else {
            break;
        };
        if kind != ASCII || !matches!(tag, BURST_UUID | CONTENT_IDENTIFIER) {
            continue;
        }
        let len = len as usize;
        let value = if len <= 4 {
            note.get(at + 8..at + 8 + len)
        } else {
            u32_at(at + 8).and_then(|offset| note.get(offset as usize..offset as usize + len))
        };
        let text = value
            .map(|v| {
                String::from_utf8_lossy(v)
                    .trim_end_matches('\0')
                    .trim()
                    .to_string()
            })
            .filter(|t| !t.is_empty());
        match tag {
            BURST_UUID => out.burst_id = text,
            _ => out.content_id = text,
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An Apple maker note carrying `entries` as ASCII tags, big-endian.
    pub(crate) fn note(entries: &[(u16, &str)]) -> Vec<u8> {
        let mut out = HEADER.to_vec();
        out.extend_from_slice(&[0, 1]);
        out.extend_from_slice(b"MM");
        out.extend_from_slice(&u16::try_from(entries.len()).unwrap().to_be_bytes());
        let mut data_at = 16 + entries.len() * 12 + 4;
        let mut data = Vec::new();
        for (tag, text) in entries {
            let mut value = text.as_bytes().to_vec();
            value.push(0);
            out.extend_from_slice(&tag.to_be_bytes());
            out.extend_from_slice(&ASCII.to_be_bytes());
            out.extend_from_slice(&u32::try_from(value.len()).unwrap().to_be_bytes());
            out.extend_from_slice(&u32::try_from(data_at).unwrap().to_be_bytes());
            data_at += value.len();
            data.extend_from_slice(&value);
        }
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn reads_the_live_photo_and_burst_ids() {
        let read = read(&note(&[
            (0x0008, "ignored"),
            (BURST_UUID, "6A3E4AA7-1F05-4A0B-9D2B-6E1D39C4B1AF"),
            (CONTENT_IDENTIFIER, "B1B2C3D4-0000-4000-8000-123456789ABC"),
        ]));
        assert_eq!(
            read.content_id.as_deref(),
            Some("B1B2C3D4-0000-4000-8000-123456789ABC")
        );
        assert_eq!(
            read.burst_id.as_deref(),
            Some("6A3E4AA7-1F05-4A0B-9D2B-6E1D39C4B1AF")
        );
    }

    #[test]
    fn anything_else_reads_as_nothing() {
        assert_eq!(read(b"Nikon\0\x02\x10\0\0MM"), AppleNote::default());
        let mut cut = note(&[(CONTENT_IDENTIFIER, "B1B2C3D4")]);
        cut.truncate(30);
        assert_eq!(read(&cut).content_id, None);
    }
}
