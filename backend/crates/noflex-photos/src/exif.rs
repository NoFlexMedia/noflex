// SPDX-License-Identifier: AGPL-3.0-only

use exif::{Exif, In, Tag, Value};
use time::{Date, Month, PrimitiveDateTime, Time, UtcOffset};

use crate::{CaptureTime, GeoPoint, Orientation, StillMetadata};

/// Fill in what the EXIF in `bytes` says, if it has any.
pub(crate) fn read_into(bytes: &[u8], meta: &mut StillMetadata) {
    let Ok(exif) = exif::Reader::new().read_from_container(&mut std::io::Cursor::new(bytes)) else {
        return;
    };
    meta.taken_at = capture_time(&exif);
    meta.location = location(&exif);
    meta.orientation = uint(&exif, Tag::Orientation)
        .and_then(|v| u8::try_from(v).ok())
        .and_then(Orientation::new)
        .unwrap_or_default();
    meta.camera_make = text(&exif, Tag::Make);
    meta.camera_model = text(&exif, Tag::Model);
    meta.lens = text(&exif, Tag::LensModel);
    if let Some(Value::Undefined(note, _)) = field(&exif, Tag::MakerNote) {
        let apple = crate::apple::read(note);
        meta.content_id = apple.content_id;
        meta.burst_id = apple.burst_id;
    }
}

/// What raw EXIF (from its TIFF header on) says of how the picture is
/// turned, and Apple's HDR headroom if it's an iPhone's.
pub(crate) fn orientation_and_headroom(tiff: &[u8]) -> (Orientation, Option<f64>) {
    let Ok(exif) = exif::Reader::new().read_raw(tiff.to_vec()) else {
        return (Orientation::default(), None);
    };
    let orientation = uint(&exif, Tag::Orientation)
        .and_then(|v| u8::try_from(v).ok())
        .and_then(Orientation::new)
        .unwrap_or_default();
    let headroom = match field(&exif, Tag::MakerNote) {
        Some(Value::Undefined(note, _)) => crate::apple::read(note).hdr_headroom,
        _ => None,
    };
    (orientation, headroom)
}

fn field(exif: &Exif, tag: Tag) -> Option<&Value> {
    exif.get_field(tag, In::PRIMARY).map(|f| &f.value)
}

fn uint(exif: &Exif, tag: Tag) -> Option<u32> {
    field(exif, tag)?.get_uint(0)
}

/// An ASCII field's first string, trimmed of the padding cameras leave.
fn text(exif: &Exif, tag: Tag) -> Option<String> {
    let Value::Ascii(strings) = field(exif, tag)? else {
        return None;
    };
    let text = String::from_utf8_lossy(strings.first()?);
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!text.is_empty()).then(|| text.to_string())
}

/// `DateTimeOriginal` with its sub-seconds and offset, falling back to when
/// it was digitized and then to when the file last changed.
fn capture_time(exif: &Exif) -> Option<CaptureTime> {
    [
        (
            Tag::DateTimeOriginal,
            Tag::SubSecTimeOriginal,
            Tag::OffsetTimeOriginal,
        ),
        (
            Tag::DateTimeDigitized,
            Tag::SubSecTimeDigitized,
            Tag::OffsetTimeDigitized,
        ),
        (Tag::DateTime, Tag::SubSecTime, Tag::OffsetTime),
    ]
    .into_iter()
    .find_map(|(when, subsec, offset)| {
        let local = parse_datetime(&text(exif, when)?)?;
        let local = text(exif, subsec)
            .and_then(|s| with_subsec(local, &s))
            .unwrap_or(local);
        Some(CaptureTime {
            local,
            offset: text(exif, offset).and_then(|s| parse_offset(&s)),
        })
    })
}

/// EXIF's `YYYY:MM:DD HH:MM:SS`. Blank and all-zero dates, which cameras
/// with no clock write, are `None`.
pub(crate) fn parse_datetime(text: &str) -> Option<PrimitiveDateTime> {
    let digits = |range: std::ops::Range<usize>| text.get(range)?.parse::<u32>().ok();
    if text.len() < 19 {
        return None;
    }
    let date = Date::from_calendar_date(
        i32::try_from(digits(0..4)?).ok()?,
        Month::try_from(u8::try_from(digits(5..7)?).ok()?).ok()?,
        u8::try_from(digits(8..10)?).ok()?,
    )
    .ok()?;
    let time = Time::from_hms(
        u8::try_from(digits(11..13)?).ok()?,
        u8::try_from(digits(14..16)?).ok()?,
        u8::try_from(digits(17..19)?).ok()?,
    )
    .ok()?;
    Some(PrimitiveDateTime::new(date, time))
}

/// Sub-second digits are a decimal fraction: "5" is half a second.
fn with_subsec(at: PrimitiveDateTime, digits: &str) -> Option<PrimitiveDateTime> {
    let digits: String = digits
        .chars()
        .take_while(char::is_ascii_digit)
        .take(9)
        .collect();
    if digits.is_empty() {
        return None;
    }
    let nanos = digits.parse::<u32>().ok()? * 10u32.pow(9 - digits.len() as u32);
    at.replace_nanosecond(nanos).ok()
}

/// `+HH:MM` or `-HH:MM`.
pub(crate) fn parse_offset(text: &str) -> Option<UtcOffset> {
    let text = text.trim();
    let (sign, rest) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => return None,
    };
    let (hours, minutes) = rest.split_once(':')?;
    let hours: i8 = hours.parse().ok()?;
    let minutes: i8 = minutes.parse().ok()?;
    UtcOffset::from_hms(sign * hours, sign * minutes, 0).ok()
}

fn degrees(exif: &Exif, tag: Tag, reference: Tag, negative: u8) -> Option<f64> {
    let Value::Rational(parts) = field(exif, tag)? else {
        return None;
    };
    let part = |i: usize| parts.get(i).filter(|r| r.denom != 0).map(|r| r.to_f64());
    let value = part(0)? + part(1).unwrap_or(0.0) / 60.0 + part(2).unwrap_or(0.0) / 3600.0;
    let sign = match field(exif, reference) {
        Some(Value::Ascii(refs)) if refs.first().and_then(|r| r.first()) == Some(&negative) => -1.0,
        _ => 1.0,
    };
    Some(sign * value)
}

fn location(exif: &Exif) -> Option<GeoPoint> {
    let latitude = degrees(exif, Tag::GPSLatitude, Tag::GPSLatitudeRef, b'S')?;
    let longitude = degrees(exif, Tag::GPSLongitude, Tag::GPSLongitudeRef, b'W')?;
    let altitude = match field(exif, Tag::GPSAltitude) {
        Some(Value::Rational(r)) => r.first().filter(|r| r.denom != 0).map(|r| {
            let below = matches!(
                field(exif, Tag::GPSAltitudeRef),
                Some(Value::Byte(b)) if b.first() == Some(&1)
            );
            if below { -r.to_f64() } else { r.to_f64() }
        }),
        _ => None,
    };
    GeoPoint::new(latitude, longitude, altitude)
}

#[cfg(test)]
pub(crate) mod tests {
    use exif::{Field, Rational, experimental::Writer};
    use time::macros::{datetime, offset};

    use super::*;

    /// A minimal JPEG whose APP1 carries `fields` as EXIF.
    pub(crate) fn jpeg_with_exif(fields: &[Field]) -> Vec<u8> {
        let mut writer = Writer::new();
        for field in fields {
            writer.push_field(field);
        }
        let mut tiff = std::io::Cursor::new(Vec::new());
        writer.write(&mut tiff, false).expect("exif");
        let tiff = tiff.into_inner();
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        let len = u16::try_from(tiff.len() + 8).unwrap();
        jpeg.extend_from_slice(&len.to_be_bytes());
        jpeg.extend_from_slice(b"Exif\0\0");
        jpeg.extend_from_slice(&tiff);
        jpeg.extend_from_slice(&[0xFF, 0xD9]);
        jpeg
    }

    fn ascii(tag: Tag, text: &str) -> Field {
        Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![text.as_bytes().to_vec()]),
        }
    }

    fn rationals(tag: Tag, values: &[(u32, u32)]) -> Field {
        Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Rational(
                values
                    .iter()
                    .map(|&(num, denom)| Rational { num, denom })
                    .collect(),
            ),
        }
    }

    #[test]
    fn reads_time_place_camera_and_orientation() {
        let jpeg = jpeg_with_exif(&[
            ascii(Tag::Make, "Google"),
            ascii(Tag::Model, "Pixel 9 Pro "),
            Field {
                tag: Tag::Orientation,
                ifd_num: In::PRIMARY,
                value: Value::Short(vec![6]),
            },
            ascii(Tag::DateTimeOriginal, "2026:07:04 21:15:30"),
            ascii(Tag::SubSecTimeOriginal, "25"),
            ascii(Tag::OffsetTimeOriginal, "-07:00"),
            ascii(Tag::LensModel, "Pixel 9 Pro back camera"),
            ascii(Tag::GPSLatitudeRef, "N"),
            rationals(Tag::GPSLatitude, &[(37, 1), (48, 1), (3000, 100)]),
            ascii(Tag::GPSLongitudeRef, "W"),
            rationals(Tag::GPSLongitude, &[(122, 1), (25, 1), (0, 1)]),
        ]);
        let mut meta = StillMetadata::default();
        read_into(&jpeg, &mut meta);
        assert_eq!(
            meta.taken_at,
            Some(CaptureTime {
                local: datetime!(2026-07-04 21:15:30.25),
                offset: Some(offset!(-7)),
            })
        );
        let place = meta.location.expect("location");
        assert!((place.latitude - 37.808_333).abs() < 1e-5);
        assert!((place.longitude + 122.416_667).abs() < 1e-5);
        assert_eq!(meta.camera_make.as_deref(), Some("Google"));
        assert_eq!(meta.camera_model.as_deref(), Some("Pixel 9 Pro"));
        assert_eq!(meta.lens.as_deref(), Some("Pixel 9 Pro back camera"));
        assert!(meta.orientation.swaps_axes());
    }

    #[test]
    fn falls_back_and_ignores_blank_clocks_and_null_island() {
        let jpeg = jpeg_with_exif(&[
            ascii(Tag::DateTimeOriginal, "0000:00:00 00:00:00"),
            ascii(Tag::DateTime, "2019:01:02 03:04:05"),
            ascii(Tag::GPSLatitudeRef, "N"),
            rationals(Tag::GPSLatitude, &[(0, 1), (0, 1), (0, 1)]),
            ascii(Tag::GPSLongitudeRef, "E"),
            rationals(Tag::GPSLongitude, &[(0, 1), (0, 1), (0, 1)]),
        ]);
        let mut meta = StillMetadata::default();
        read_into(&jpeg, &mut meta);
        assert_eq!(
            meta.taken_at,
            Some(CaptureTime {
                local: datetime!(2019-01-02 03:04:05),
                offset: None,
            })
        );
        assert_eq!(meta.location, None);
    }

    #[test]
    fn reads_what_an_iphone_groups_a_photo_by() {
        let jpeg = jpeg_with_exif(&[
            ascii(Tag::Make, "Apple"),
            Field {
                tag: Tag::MakerNote,
                ifd_num: In::PRIMARY,
                value: Value::Undefined(
                    crate::apple::tests::note(&[(0x0011, "B1B2C3D4-0000"), (0x000B, "BURST-1")]),
                    0,
                ),
            },
        ]);
        let mut meta = StillMetadata::default();
        read_into(&jpeg, &mut meta);
        assert_eq!(meta.content_id.as_deref(), Some("B1B2C3D4-0000"));
        assert_eq!(meta.burst_id.as_deref(), Some("BURST-1"));
    }

    #[test]
    fn parses_offsets() {
        assert_eq!(parse_offset("+05:30"), Some(offset!(+5:30)));
        assert_eq!(parse_offset("-03:30"), Some(offset!(-3:30)));
        assert_eq!(parse_offset("   :  "), None);
        assert_eq!(parse_offset(""), None);
    }
}
