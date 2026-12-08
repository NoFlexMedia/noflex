// SPDX-License-Identifier: AGPL-3.0-only
//
// What a MOBI or AZW3 file says about itself: the MOBI header's full name
// and the EXTH records Kindle tools write (authors, publisher, ISBN, ASIN
// and the rest).
//
// A Mobipocket file is a PalmDB: a 78-byte header, a table of record
// offsets, then the records. Record 0 holds the PalmDOC and MOBI headers
// and, after them, EXTH. A combined MOBI/KF8 file carries a second record 0
// for its KF8 half past a `BOUNDARY` record, named by EXTH 121; an AZW3 is
// that half alone. Only the header, the offset table and those records are
// read, each capped, and every offset and length in them is checked against
// what was actually read: these files come from anywhere.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

use super::{BookInfo, Role, normalize_asin, normalize_date, plain_text, split_names};

/// PalmDB's own header, before the record table.
const PALMDB_HEADER: usize = 78;
/// The most of a record 0 read. Headers and EXTH run to a few kilobytes;
/// a long description to tens.
const MAX_RECORD0: u64 = 256 * 1024;
/// The most EXTH records looked at, whatever the count says.
const MAX_EXTH_RECORDS: usize = 1024;
/// Records that may hold the KF8 half's header, by EXTH 121.
const EXTH_KF8_BOUNDARY: u32 = 121;
/// No index, as Kindle tools write it.
const NULL_INDEX: u32 = 0xffff_ffff;

/// What the MOBI or AZW3 file at `path` says: its KF8 half's headers first
/// where it has one, as Kindle tools update that half, then the MOBI 6
/// half's for what the KF8 half leaves out.
///
/// # Errors
///
/// Fails when the file can't be read or isn't a Mobipocket book.
pub(crate) fn read_mobi(path: &Path) -> io::Result<BookInfo> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut header = [0u8; PALMDB_HEADER];
    file.read_exact(&mut header)?;
    if &header[60..68] != b"BOOKMOBI" {
        return Err(invalid("not a Mobipocket book"));
    }
    let count = usize::from(u16::from_be_bytes([header[76], header[77]]));
    // At most 64 Ki entries of 8 bytes: half a megabyte at worst.
    let mut table = vec![0u8; count * 8];
    file.read_exact(&mut table)?;
    let offsets: Vec<u64> = table
        .as_chunks::<8>()
        .0
        .iter()
        .map(|entry| u64::from(u32::from_be_bytes([entry[0], entry[1], entry[2], entry[3]])))
        .collect();
    let mut record = |index: usize| -> io::Result<Vec<u8>> {
        let start = *offsets
            .get(index)
            .ok_or_else(|| invalid("no such record"))?;
        let end = offsets.get(index + 1).copied().unwrap_or(len).min(len);
        if start >= end {
            return Err(invalid("empty record"));
        }
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        (&mut file)
            .take((end - start).min(MAX_RECORD0))
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let first = Headers::parse(&record(0)?).ok_or_else(|| invalid("no MOBI header"))?;
    let kf8 = first
        .kf8_boundary
        .filter(|index| *index != NULL_INDEX && *index != 0)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| record(index).ok())
        .and_then(|bytes| Headers::parse(&bytes));
    Ok(match kf8 {
        Some(kf8) => kf8.info.or(first.info),
        None => first.info,
    })
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// One record 0, read.
struct Headers {
    info: BookInfo,
    kf8_boundary: Option<u32>,
}

impl Headers {
    /// The PalmDOC and MOBI headers and EXTH in `record`; `None` unless it
    /// carries a MOBI header.
    fn parse(record: &[u8]) -> Option<Self> {
        // The PalmDOC header is 16 bytes; the MOBI header follows it.
        let mobi = record.get(16..)?;
        if mobi.get(..4)? != b"MOBI" {
            return None;
        }
        let header_len = be32(mobi, 4)? as usize;
        let utf8 = be32(mobi, 12)? == 65001;
        let text = |bytes: &[u8]| decode(bytes, utf8);
        let mut info = BookInfo::default();
        // The full name sits by an offset from the start of the record.
        let name_offset = be32(record, 84).map(|n| n as usize);
        let name_len = be32(record, 88).map(|n| n as usize);
        if let (Some(offset), Some(len)) = (name_offset, name_len)
            && let Some(bytes) = offset
                .checked_add(len)
                .and_then(|end| record.get(offset..end))
        {
            info.title = clean(&text(bytes));
        }
        if let Some(locale) = be32(record, 92) {
            info.language = windows_language(locale);
        }
        let mut kf8_boundary = None;
        let has_exth = be32(record, 128).is_some_and(|flags| flags & 0x40 != 0);
        if has_exth
            && let Some(exth) = 16usize
                .checked_add(header_len)
                .and_then(|at| record.get(at..))
        {
            let mut updated_title = None;
            for (kind, data) in exth_records(exth) {
                match kind {
                    100 => {
                        for name in split_names(&text(data)) {
                            info.credit(Role::Author, &name);
                        }
                    }
                    101 => {
                        if info.publisher.is_none() {
                            info.publisher = clean(&text(data));
                        }
                    }
                    103 => {
                        if info.description.is_none() {
                            info.description = plain_text(&text(data));
                        }
                    }
                    104 => info.identify(Some("isbn"), &text(data)),
                    105 => {
                        for subject in text(data).split(';') {
                            if let Some(subject) = clean(subject)
                                && !info.subjects.contains(&subject)
                            {
                                info.subjects.push(subject);
                            }
                        }
                    }
                    106 => {
                        if info.date.is_none() {
                            info.date = normalize_date(&text(data));
                        }
                    }
                    // 113 is the ASIN on books from the store; personal
                    // documents carry a UUID there, which isn't one.
                    113 | 504 => {
                        if info.asin.is_none() {
                            info.asin = normalize_asin(&text(data));
                        }
                    }
                    EXTH_KF8_BOUNDARY => kf8_boundary = be32(data, 0),
                    503 => updated_title = clean(&text(data)),
                    524 => {
                        if let Some(language) = noflex_core::text::iso639_1(&text(data)) {
                            info.language = Some(language);
                        }
                    }
                    _ => {}
                }
            }
            // A title set after the book was built (503) replaces the
            // name it was built with.
            if updated_title.is_some() {
                info.title = updated_title;
            }
        }
        Some(Self { info, kf8_boundary })
    }
}

/// EXTH's records as (type, data), as many as are whole within `exth`.
fn exth_records(exth: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let count = if exth.get(..4) == Some(b"EXTH") {
        be32(exth, 8).map_or(0, |n| n as usize)
    } else {
        0
    };
    let mut at = 12usize;
    (0..count.min(MAX_EXTH_RECORDS)).map_while(move |_| {
        let kind = be32(exth, at)?;
        let len = be32(exth, at.checked_add(4)?)? as usize;
        // A record's length counts its own eight bytes; less can't be.
        let data = exth.get(at.checked_add(8)?..at.checked_add(len.max(8))?)?;
        at = at.checked_add(len.max(8))?;
        Some((kind, data))
    })
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// `bytes` as text: UTF-8, or Windows-1252, the only other encoding MOBI
/// headers declare.
fn decode(bytes: &[u8], utf8: bool) -> String {
    let bytes = match bytes.iter().position(|b| *b == 0) {
        Some(end) => &bytes[..end],
        None => bytes,
    };
    if utf8 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    bytes.iter().map(|b| cp1252(*b)).collect()
}

/// A Windows-1252 byte's character: Latin-1 but for 0x80–0x9F.
fn cp1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match byte {
        0x80..=0x9f => HIGH[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

fn clean(text: &str) -> Option<String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

/// The language of a MOBI header's Windows locale, by its primary language
/// id in the low byte: the ones books are commonly in.
fn windows_language(locale: u32) -> Option<String> {
    let code = match locale & 0xff {
        0x04 => "zh",
        0x07 => "de",
        0x09 => "en",
        0x0a => "es",
        0x0c => "fr",
        0x10 => "it",
        0x11 => "ja",
        0x12 => "ko",
        0x13 => "nl",
        0x15 => "pl",
        0x16 => "pt",
        0x19 => "ru",
        0x1d => "sv",
        _ => return None,
    };
    Some(code.to_string())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn exth(records: &[(u32, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (kind, data) in records {
            body.extend(kind.to_be_bytes());
            body.extend((data.len() as u32 + 8).to_be_bytes());
            body.extend(*data);
        }
        let mut out = b"EXTH".to_vec();
        out.extend((body.len() as u32 + 12).to_be_bytes());
        out.extend((records.len() as u32).to_be_bytes());
        out.extend(body);
        out
    }

    /// A record 0: PalmDOC header, a 232-byte MOBI header, EXTH, the name.
    fn record0(name: &[u8], utf8: bool, exth_records: &[(u32, &[u8])]) -> Vec<u8> {
        const MOBI_LEN: usize = 232;
        let exth = exth(exth_records);
        let mut record = vec![0u8; 16 + MOBI_LEN];
        record[16..20].copy_from_slice(b"MOBI");
        record[20..24].copy_from_slice(&(MOBI_LEN as u32).to_be_bytes());
        let encoding: u32 = if utf8 { 65001 } else { 1252 };
        record[28..32].copy_from_slice(&encoding.to_be_bytes());
        let name_at = 16 + MOBI_LEN + exth.len();
        record[84..88].copy_from_slice(&(name_at as u32).to_be_bytes());
        record[88..92].copy_from_slice(&(name.len() as u32).to_be_bytes());
        record[92..96].copy_from_slice(&0x0409u32.to_be_bytes());
        record[128..132].copy_from_slice(&0x50u32.to_be_bytes());
        record.extend(exth);
        record.extend(name);
        record.extend([0, 0]);
        record
    }

    fn palmdb(records: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0u8; PALMDB_HEADER];
        out[..12].copy_from_slice(b"The_Well_of_");
        out[60..68].copy_from_slice(b"BOOKMOBI");
        out[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
        let mut offset = PALMDB_HEADER + records.len() * 8 + 2;
        for (index, record) in records.iter().enumerate() {
            out.extend((offset as u32).to_be_bytes());
            out.extend([0, 0, 0, index as u8]);
            offset += record.len();
        }
        out.extend([0, 0]);
        for record in records {
            out.extend(record);
        }
        out
    }

    fn write(bytes: &[u8]) -> tempfile::NamedTempFile {
        let mut file = tempfile::Builder::new().suffix(".mobi").tempfile().unwrap();
        file.write_all(bytes).unwrap();
        file
    }

    fn sample() -> Vec<u8> {
        palmdb(&[
            record0(
                b"The Well of Ascension",
                false,
                &[
                    (100, b"Sanderson, Brandon"),
                    (100, b"Someone Else"),
                    (101, b"Tor Books"),
                    (103, b"<p>Vin &amp; Elend</p><p>rule Luthadel.</p>"),
                    (104, b"0-7653-1688-9"),
                    (105, b"Fantasy; Epic"),
                    (106, b"2007-08-21T04:00:00+00:00"),
                    (113, b"b000sem3qe"),
                    (524, b"en"),
                ],
            ),
            b"text".to_vec(),
        ])
    }

    #[test]
    fn a_mobi_says_who_what_and_which_edition() {
        let file = write(&sample());
        let info = read_mobi(file.path()).unwrap();
        assert_eq!(info.title.as_deref(), Some("The Well of Ascension"));
        assert_eq!(
            info.names(Role::Author).collect::<Vec<_>>(),
            ["Sanderson, Brandon", "Someone Else"]
        );
        assert_eq!(info.publisher.as_deref(), Some("Tor Books"));
        assert_eq!(
            info.description.as_deref(),
            Some("Vin & Elend\n\nrule Luthadel.")
        );
        assert_eq!(info.isbn.as_deref(), Some("9780765316882"));
        assert_eq!(info.subjects, ["Fantasy", "Epic"]);
        assert_eq!(info.date.as_deref(), Some("2007-08-21"));
        assert_eq!(info.asin.as_deref(), Some("B000SEM3QE"));
        assert_eq!(info.language.as_deref(), Some("en"));
    }

    #[test]
    fn a_combined_file_prefers_its_kf8_half() {
        let boundary = 3u32.to_be_bytes();
        let mobi6 = record0(
            b"Old Name",
            false,
            &[
                (EXTH_KF8_BOUNDARY, &boundary),
                (100, b"Ann Author"),
                (101, b"Old House"),
            ],
        );
        let kf8 = record0(
            "Ñew Name".as_bytes(),
            true,
            &[(503, "Updated Ñame".as_bytes()), (504, b"B00ABCDEFG")],
        );
        let file = write(&palmdb(&[
            mobi6,
            b"text".to_vec(),
            b"BOUNDARY".to_vec(),
            kf8,
        ]));
        let info = read_mobi(file.path()).unwrap();
        assert_eq!(info.title.as_deref(), Some("Updated Ñame"), "503 wins");
        assert_eq!(info.asin.as_deref(), Some("B00ABCDEFG"));
        assert_eq!(
            info.names(Role::Author).collect::<Vec<_>>(),
            ["Ann Author"],
            "what the KF8 half leaves out comes from the MOBI 6 half"
        );
        assert_eq!(info.publisher.as_deref(), Some("Old House"));
    }

    #[test]
    fn windows_1252_names_decode() {
        let file = write(&palmdb(&[record0(b"Caf\xe9 \x93Noir\x94", false, &[])]));
        let info = read_mobi(file.path()).unwrap();
        assert_eq!(info.title.as_deref(), Some("Café “Noir”"));
        assert_eq!(info.language.as_deref(), Some("en"), "from the locale");
    }

    #[test]
    fn hostile_files_fail_without_panicking() {
        let whole = sample();
        for len in 0..whole.len() {
            let file = write(&whole[..len]);
            let _ = read_mobi(file.path());
        }
        // Lengths and offsets pointing anywhere.
        let mut bent = whole.clone();
        for at in (PALMDB_HEADER..bent.len()).step_by(7) {
            bent[at] = 0xff;
            let file = write(&bent);
            let _ = read_mobi(file.path());
        }
        let mut state = 0x2545_f491_u32;
        for _ in 0..200 {
            let mut noise: Vec<u8> = (0..600)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    state as u8
                })
                .collect();
            noise[60..68].copy_from_slice(b"BOOKMOBI");
            let file = write(&noise);
            let _ = read_mobi(file.path());
        }
    }

    #[test]
    fn exth_records_stop_at_what_is_whole() {
        let mut bytes = exth(&[(100, b"A Name"), (101, b"P")]);
        bytes.truncate(bytes.len() - 1);
        let records: Vec<_> = exth_records(&bytes).collect();
        assert_eq!(records, [(100, &b"A Name"[..])]);
        // A zero length can't loop forever.
        let mut zero = b"EXTH".to_vec();
        zero.extend(20u32.to_be_bytes());
        zero.extend(1_000_000u32.to_be_bytes());
        zero.extend(100u32.to_be_bytes());
        zero.extend(0u32.to_be_bytes());
        assert!(exth_records(&zero).count() <= 1);
    }
}
