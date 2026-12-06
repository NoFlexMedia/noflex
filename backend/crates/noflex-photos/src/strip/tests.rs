// SPDX-License-Identifier: AGPL-3.0-only

use std::io::{Cursor, Read, Seek, SeekFrom};

use ::exif::{Context, Field, In, Rational, Tag, Value, experimental::Writer};

use super::*;
use crate::{
    avif::{Av1Image, Nclx},
    heif::{Embedded, full_box, new_box},
    xmp::{Xmp, find_packet},
};

const EXIF_NS: &str = "http://ns.adobe.com/exif/1.0/";
const PHOTOSHOP_NS: &str = "http://ns.adobe.com/photoshop/1.0/";
const XMP_NS: &str = "http://ns.adobe.com/xap/1.0/";
const HDRGM_NS: &str = "http://ns.adobe.com/hdr-gain-map/1.0/";
const ITEM_NS: &str = "http://ns.google.com/photos/1.0/container/item/";

fn ascii(tag: Tag, text: &str) -> Field {
    Field {
        tag,
        ifd_num: In::PRIMARY,
        value: Value::Ascii(vec![text.as_bytes().to_vec()]),
    }
}

fn degrees(tag: Tag, d: u32) -> Field {
    Field {
        tag,
        ifd_num: In::PRIMARY,
        value: Value::Rational(vec![
            Rational { num: d, denom: 1 },
            Rational { num: 30, denom: 1 },
            Rational { num: 0, denom: 1 },
        ]),
    }
}

/// EXIF a phone writes: camera, orientation, when, and where.
fn exif_fields() -> Vec<Field> {
    vec![
        ascii(Tag::Make, "TestMake"),
        ascii(Tag::Model, "TestModel"),
        Field {
            tag: Tag::Orientation,
            ifd_num: In::PRIMARY,
            value: Value::Short(vec![6]),
        },
        ascii(Tag::DateTimeOriginal, "2024:07:04 21:15:30"),
        ascii(Tag::GPSLatitudeRef, "N"),
        degrees(Tag::GPSLatitude, 48),
        ascii(Tag::GPSLongitudeRef, "E"),
        degrees(Tag::GPSLongitude, 2),
    ]
}

fn tiff(fields: &[Field], little_endian: bool) -> Vec<u8> {
    let mut writer = Writer::new();
    for field in fields {
        writer.push_field(field);
    }
    let mut out = Cursor::new(Vec::new());
    writer.write(&mut out, little_endian).expect("tiff");
    out.into_inner()
}

fn exif_of(tiff: &[u8]) -> Option<::exif::Exif> {
    ::exif::Reader::new().read_raw(tiff.to_vec()).ok()
}

fn has(exif: &::exif::Exif, tag: Tag) -> bool {
    exif.fields().any(|f| f.tag == tag)
}

/// An XMP packet with a place, a date, a gain map and a container
/// directory, padded as cameras pad it.
fn xmp_packet() -> String {
    format!(
        r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Test Toolkit"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:exif="{EXIF_NS}" xmlns:photoshop="{PHOTOSHOP_NS}" xmlns:xmp="{XMP_NS}" xmlns:hdrgm="{HDRGM_NS}" xmlns:Container="http://ns.google.com/photos/1.0/container/" xmlns:Item="{ITEM_NS}" xmlns:Iptc4xmpExt="http://iptc.org/std/Iptc4xmpExt/2008-02-29/" exif:GPSLatitude="48,30N" exif:GPSLongitude="2,30E" photoshop:City="Paris" hdrgm:Version="1.0" xmp:CreatorTool="Camera 1.0">
<xmp:CreateDate>2024-07-04T21:15:30</xmp:CreateDate>
<photoshop:Country>France</photoshop:Country>
<Iptc4xmpExt:LocationShown><rdf:Bag><rdf:li rdf:parseType="Resource"><Iptc4xmpExt:City>Paris</Iptc4xmpExt:City></rdf:li></rdf:Bag></Iptc4xmpExt:LocationShown>
<Container:Directory><rdf:Seq><rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="image/jpeg" Item:Semantic="Primary"/></rdf:li></rdf:Seq></Container:Directory>
</rdf:Description></rdf:RDF></x:xmpmeta>{}<?xpacket end="w"?>"#,
        " ".repeat(300)
    )
}

/// IPTC-IIM naming a city and a keyword, in Photoshop's resources.
fn iptc_resources() -> Vec<u8> {
    let mut iim = Vec::new();
    for (dataset, value) in [
        (0u8, &b"\x00\x04"[..]),
        (90, b"Paris"),
        (25, b"holiday"),
        (101, b"France"),
    ] {
        iim.extend_from_slice(&[0x1C, 2, dataset]);
        iim.extend_from_slice(&(value.len() as u16).to_be_bytes());
        iim.extend_from_slice(value);
    }
    let mut out = b"8BIM\x04\x04\0\0".to_vec();
    out.extend_from_slice(&(iim.len() as u32).to_be_bytes());
    out.extend_from_slice(&iim);
    if iim.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn segment(out: &mut Vec<u8>, marker: u8, body: &[u8]) {
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&u16::try_from(body.len() + 2).unwrap().to_be_bytes());
    out.extend_from_slice(body);
}

/// A JPEG with EXIF, XMP, a colour profile, IPTC and a comment, a
/// baseline frame header, and `tail` after its end.
fn jpeg(tail: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    segment(
        &mut out,
        0xE1,
        &[b"Exif\0\0".as_slice(), &tiff(&exif_fields(), false)].concat(),
    );
    segment(
        &mut out,
        0xE1,
        &[
            b"http://ns.adobe.com/xap/1.0/\0".as_slice(),
            xmp_packet().as_bytes(),
        ]
        .concat(),
    );
    segment(&mut out, 0xE2, b"ICC_PROFILE\0\x01\x01not really a profile");
    segment(
        &mut out,
        0xED,
        &[b"Photoshop 3.0\0".as_slice(), &iptc_resources()].concat(),
    );
    segment(&mut out, 0xFE, b"a comment about the trip");
    segment(
        &mut out,
        0xC0,
        &[8, 0, 16, 0, 16, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1],
    );
    out.extend_from_slice(&[0xFF, 0xDA, 0, 2, 1, 2, 3, 0xFF, 0xD9]);
    out.extend_from_slice(tail);
    out
}

fn cleaned(file: &[u8], level: StripLevel) -> Vec<u8> {
    let plan = plan(&mut { file }, level).expect("plan");
    let mut out = file.to_vec();
    plan.apply(0, &mut out);
    assert_eq!(out.len(), file.len());
    out
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    crate::xmp::find(haystack, needle).is_some()
}

#[test]
fn a_plan_applies_wherever_a_read_lands() {
    let plan = Plan::new(vec![
        (10, b"abcd".to_vec()),
        (12, b"XY".to_vec()),
        (30, b"z".to_vec()),
    ]);
    assert_eq!(
        plan.patches,
        vec![(10, b"abXY".to_vec()), (30, b"z".to_vec())]
    );
    let original: Vec<u8> = (0..40u8).collect();
    let mut whole = original.clone();
    plan.apply(0, &mut whole);
    assert_eq!(&whole[10..14], b"abXY");
    assert_eq!(whole[30], b'z');
    assert_eq!(whole[14..30], original[14..30]);

    let mut reader = plan.clone().reader(Cursor::new(original.clone()));
    let mut read = Vec::new();
    let mut buffer = [0u8; 3];
    loop {
        let n = reader.read(&mut buffer).unwrap();
        if n == 0 {
            break;
        }
        read.extend_from_slice(&buffer[..n]);
    }
    assert_eq!(read, whole);
    reader.seek(SeekFrom::Start(11)).unwrap();
    let mut two = [0u8; 2];
    reader.read_exact(&mut two).unwrap();
    assert_eq!(&two, b"bX");
    assert!(Plan::default().is_empty());
}

#[test]
fn a_jpeg_loses_its_place_and_keeps_the_rest() {
    let file = jpeg(&[]);
    let out = cleaned(&file, StripLevel::Location);
    let meta = crate::read_still(&out);
    assert_eq!(meta.location, None);
    assert_eq!(meta.camera_make.as_deref(), Some("TestMake"));
    assert!(meta.taken_at.is_some());
    assert_eq!(meta.orientation.value(), 6);
    let xmp = Xmp::parse(find_packet(&out).unwrap());
    assert_eq!(xmp.get(EXIF_NS, "GPSLatitude"), None);
    assert_eq!(xmp.get(PHOTOSHOP_NS, "City"), None);
    assert_eq!(xmp.get(PHOTOSHOP_NS, "Country"), None);
    assert!(xmp.get(XMP_NS, "CreateDate").is_some());
    assert!(xmp.get(HDRGM_NS, "Version").is_some());
    assert_eq!(xmp.directory.len(), 1);
    assert!(!contains(&out, b"Paris") && !contains(&out, b"France"));
    assert!(contains(&out, b"holiday") && contains(&out, b"a comment"));
    assert!(contains(&out, b"not really a profile"));
}

#[test]
fn a_jpeg_keeps_only_what_shows_it() {
    let file = jpeg(&[]);
    let out = cleaned(&file, StripLevel::All);
    let meta = crate::read_still(&out);
    assert_eq!(meta.location, None);
    assert_eq!(meta.camera_make, None);
    assert_eq!(meta.taken_at, None);
    assert_eq!(meta.orientation.value(), 6, "it still shows upright");
    assert!(meta.has_gain_map);
    let xmp = Xmp::parse(find_packet(&out).unwrap());
    assert_eq!(xmp.directory.len(), 1);
    for gone in [
        &b"holiday"[..],
        b"a comment",
        b"CreatorTool",
        b"Test Toolkit",
        b"2024",
    ] {
        assert!(!contains(&out, gone), "{}", String::from_utf8_lossy(gone));
    }
    assert!(contains(&out, b"not really a profile"));
}

/// A copy's XMP keeps what describes the photo and nothing of where the
/// original's parts lay.
#[test]
fn a_copy_s_xmp_leaves_out_the_original_s_layout() {
    let packet = xmp_packet();
    let out = without_layout(packet.as_bytes()).expect("xml");
    let xmp = Xmp::parse(&out);
    assert!(xmp.directory.is_empty());
    assert_eq!(xmp.get(HDRGM_NS, "Version"), None);
    assert_eq!(xmp.get(PHOTOSHOP_NS, "City"), Some("Paris"));
    assert!(contains(&out, b"2024-07-04T21:15:30"));
    assert_eq!(without_layout(b"not xml <"), None);
}

/// An MP4 whose header says where it was recorded, as Android and
/// QuickTime do, and keeps a timed track of places in its media data.
fn clip() -> Vec<u8> {
    let hdlr = |kind: &[u8; 4]| {
        full_box(
            b"hdlr",
            0,
            0,
            &[&[0u8; 4][..], kind, &[0; 12], b"\0"].concat(),
        )
    };
    let times = |kind: &[u8; 4], len: usize| {
        let mut body = 0xAAAA_AAAAu32.to_be_bytes().repeat(2);
        body.resize(len, 0);
        full_box(kind, 0, 0, &body)
    };
    let ftyp = new_box(b"ftyp", b"isom\0\0\0\0isom");
    // The places a phone recorded as it went, in the media data.
    let samples = b"+48.85+002.29/+48.86+002.30/";
    let mdat_at = ftyp.len() + 8;
    let mdat = new_box(b"mdat", samples);
    let stbl = |entry: &[u8]| {
        new_box(
            b"stbl",
            &[
                full_box(
                    b"stsd",
                    0,
                    0,
                    &[&1u32.to_be_bytes()[..], &new_box(b"mebx", entry)].concat(),
                ),
                full_box(
                    b"stsc",
                    0,
                    0,
                    &[1u32, 1, 2, 1]
                        .iter()
                        .flat_map(|v| v.to_be_bytes())
                        .collect::<Vec<_>>(),
                ),
                full_box(
                    b"stsz",
                    0,
                    0,
                    &[0u32, 2, 14, 14]
                        .iter()
                        .flat_map(|v| v.to_be_bytes())
                        .collect::<Vec<_>>(),
                ),
                full_box(
                    b"stco",
                    0,
                    0,
                    &[1u32, mdat_at as u32]
                        .iter()
                        .flat_map(|v| v.to_be_bytes())
                        .collect::<Vec<_>>(),
                ),
            ]
            .concat(),
        )
    };
    let track = |handler: &[u8; 4], entry: &[u8]| {
        new_box(
            b"trak",
            &[
                times(b"tkhd", 80),
                new_box(
                    b"mdia",
                    &[
                        times(b"mdhd", 20),
                        hdlr(handler),
                        new_box(b"minf", &stbl(entry)),
                    ]
                    .concat(),
                ),
            ]
            .concat(),
        )
    };
    let key = |name: &str| {
        [
            &((name.len() + 8) as u32).to_be_bytes()[..],
            b"mdta",
            name.as_bytes(),
        ]
        .concat()
    };
    let item = |index: u32, value: &[u8]| {
        new_box(
            &index.to_be_bytes(),
            &new_box(b"data", &[&[0, 0, 0, 1, 0, 0, 0, 0][..], value].concat()),
        )
    };
    let keys = full_box(
        b"keys",
        0,
        0,
        &[
            &2u32.to_be_bytes()[..],
            &key("com.apple.quicktime.location.ISO6709"),
            &key("com.apple.quicktime.make"),
        ]
        .concat(),
    );
    let mdta = new_box(
        b"meta",
        &[
            hdlr(b"mdta"),
            keys,
            new_box(
                b"ilst",
                &[item(1, b"+48.8584+002.2945/"), item(2, b"Apple")].concat(),
            ),
        ]
        .concat(),
    );
    let udta = new_box(
        b"udta",
        &new_box(b"\xA9xyz", b"\0\x12\x15\xC7+48.8584+002.2945/"),
    );
    let moov = new_box(
        b"moov",
        &[
            times(b"mvhd", 100),
            track(b"vide", b"avc1"),
            track(b"meta", b"com.apple.quicktime.location.ISO6709"),
            udta,
            mdta,
        ]
        .concat(),
    );
    [ftyp, mdat, moov].concat()
}

#[test]
fn a_video_loses_its_place_and_its_track_of_places() {
    let file = clip();
    let out = cleaned(&file, StripLevel::Location);
    for gone in [&b"+48.85"[..], b"\xA9xyz"] {
        assert!(!contains(&out, gone), "{}", String::from_utf8_lossy(gone));
    }
    // The track of places goes; its key, valueless, stays.
    let named = |file: &[u8]| file.windows(8).filter(|w| w == b"location").count();
    assert_eq!((named(&file), named(&out)), (2, 1));
    assert!(contains(&out, b"Apple") && contains(&out, b"vide"));
    assert!(contains(&out, &0xAAAA_AAAAu32.to_be_bytes()), "dates stay");
    assert_eq!(crate::read_clip(&mut Cursor::new(&out)).location, None);

    let out = cleaned(&file, StripLevel::All);
    assert!(!contains(&out, b"Apple"));
    assert!(!contains(&out, &0xAAAA_AAAAu32.to_be_bytes()), "dates go");
    assert!(contains(&out, b"vide") && contains(&out, b"avc1"));
}

#[test]
fn a_motion_photo_s_clip_is_cleaned_too() {
    let clip = clip();
    let xmp = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
        <rdf:Description xmlns:Camera="http://ns.google.com/photos/1.0/camera/" xmlns:Container="http://ns.google.com/photos/1.0/container/" xmlns:Item="{ITEM_NS}" Camera:MotionPhoto="1">
        <Container:Directory><rdf:Seq>
        <rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="image/jpeg" Item:Semantic="Primary"/></rdf:li>
        <rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="video/mp4" Item:Semantic="MotionPhoto" Item:Length="{}"/></rdf:li>
        </rdf:Seq></Container:Directory></rdf:Description></rdf:RDF></x:xmpmeta>"#,
        clip.len()
    );
    let file = crate::container::tests::jpeg_with_xmp(&xmp, &clip);
    for level in [StripLevel::Location, StripLevel::All] {
        let out = cleaned(&file, level);
        assert!(!contains(&out, b"+48.85"));
        let meta = crate::read_still(&out);
        assert!(
            meta.motion_clip().is_some(),
            "the clip is still found: {level:?}"
        );
    }
}

#[test]
fn an_ultra_hdr_gain_map_keeps_its_metadata() {
    // The gain map: its own EXIF with a place, and its hdrgm XMP.
    let mut map = vec![0xFF, 0xD8];
    segment(
        &mut map,
        0xE1,
        &[b"Exif\0\0".as_slice(), &tiff(&exif_fields(), true)].concat(),
    );
    let map_xmp = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:hdrgm="{HDRGM_NS}" hdrgm:Version="1.0" hdrgm:GainMapMax="2.5"/></rdf:RDF></x:xmpmeta>"#
    );
    segment(
        &mut map,
        0xE1,
        &[
            b"http://ns.adobe.com/xap/1.0/\0".as_slice(),
            map_xmp.as_bytes(),
        ]
        .concat(),
    );
    map.extend_from_slice(&[0xFF, 0xDA, 0, 2, 0xFF, 0xD9]);

    // The primary: an MPF index pointing at the map, after its own end.
    let mut primary = vec![0xFF, 0xD8];
    let mpf_at = primary.len() + 4 + 4;
    let mut mpf = b"MPF\0MM\0\x2A\0\0\0\x08".to_vec();
    mpf.extend_from_slice(&1u16.to_be_bytes());
    mpf.extend_from_slice(&0xB002u16.to_be_bytes());
    mpf.extend_from_slice(&7u16.to_be_bytes());
    mpf.extend_from_slice(&32u32.to_be_bytes());
    mpf.extend_from_slice(&26u32.to_be_bytes());
    mpf.extend_from_slice(&0u32.to_be_bytes());
    let entries_len = 32;
    let body_len = mpf.len() + entries_len;
    let primary_len = 2 + 4 + body_len + 6;
    let map_offset = (primary_len - mpf_at) as u32;
    let entry = |size: u32, offset: u32| {
        [
            0u32.to_be_bytes(),
            size.to_be_bytes(),
            offset.to_be_bytes(),
            [0; 4],
        ]
        .concat()
    };
    mpf.extend(entry(primary_len as u32, 0));
    mpf.extend(entry(map.len() as u32, map_offset));
    segment(&mut primary, 0xE2, &mpf);
    primary.extend_from_slice(&[0xFF, 0xDA, 0, 2, 0xFF, 0xD9]);
    assert_eq!(primary.len(), primary_len);
    let file = [primary, map.clone()].concat();

    let out = cleaned(&file, StripLevel::All);
    let map_out = &out[primary_len..];
    let meta = crate::read_still(map_out);
    assert_eq!((meta.location, meta.camera_make), (None, None));
    let xmp = Xmp::parse(find_packet(map_out).unwrap());
    assert_eq!(xmp.get(HDRGM_NS, "GainMapMax"), Some("2.5"));
    let out = cleaned(&file, StripLevel::Location);
    let meta = crate::read_still(&out[primary_len..]);
    assert_eq!(meta.location, None);
    assert!(meta.camera_make.is_some());
}

#[test]
fn a_heif_s_items_are_cleaned_where_they_lie() {
    let image =
        Av1Image::from_obus(&crate::avif::tests::obus(16, 8, b"the coded picture")).unwrap();
    let embedded = Embedded {
        exif: Some(tiff(&exif_fields(), false)),
        xmp: Some(xmp_packet().into_bytes()),
        icc: Some(b"an icc profile".to_vec()),
    };
    let file = crate::avif::write(&image, Nclx::SRGB, &embedded, None).unwrap();
    let out = cleaned(&file, StripLevel::Location);
    let read = Embedded::read(&out);
    let exif = exif_of(read.exif.as_deref().unwrap()).unwrap();
    assert!(!has(&exif, Tag::GPSLatitude) && has(&exif, Tag::Make));
    assert!(!contains(read.xmp.as_deref().unwrap(), b"Paris"));
    assert_eq!(read.icc, embedded.icc);

    let out = cleaned(&file, StripLevel::All);
    let read = Embedded::read(&out);
    let exif = exif_of(read.exif.as_deref().unwrap()).unwrap();
    assert!(!has(&exif, Tag::Make) && !has(&exif, Tag::DateTimeOriginal));
    assert!(has(&exif, Tag::Orientation));
    assert_eq!(read.icc, embedded.icc);
}

#[test]
fn a_heif_item_in_idat_is_cleaned_in_place() {
    let exif = [&[0u8, 0, 0, 0][..], &tiff(&exif_fields(), false)].concat();
    let infe = full_box(
        b"infe",
        2,
        0,
        &[&1u16.to_be_bytes()[..], &[0, 0], b"Exif", b"\0"].concat(),
    );
    let iinf = full_box(b"iinf", 0, 0, &[&1u16.to_be_bytes()[..], &infe].concat());
    // Version 1, construction method 1: the item's bytes are in `idat`.
    let mut iloc_body = vec![0x44, 0x00];
    iloc_body.extend_from_slice(&1u16.to_be_bytes());
    iloc_body.extend_from_slice(&1u16.to_be_bytes());
    iloc_body.extend_from_slice(&1u16.to_be_bytes());
    iloc_body.extend_from_slice(&0u16.to_be_bytes());
    iloc_body.extend_from_slice(&1u16.to_be_bytes());
    iloc_body.extend_from_slice(&0u32.to_be_bytes());
    iloc_body.extend_from_slice(&(exif.len() as u32).to_be_bytes());
    let meta = full_box(
        b"meta",
        0,
        0,
        &[
            full_box(b"hdlr", 0, 0, &[&[0u8; 4][..], b"pict", &[0; 13]].concat()),
            full_box(b"pitm", 0, 0, &1u16.to_be_bytes()),
            iinf,
            full_box(b"iloc", 1, 0, &iloc_body),
            new_box(b"idat", &exif),
        ]
        .concat(),
    );
    let file = [new_box(b"ftyp", b"heic\0\0\0\0mif1heic"), meta].concat();
    let out = cleaned(&file, StripLevel::Location);
    let tiff_at = out.len() - exif.len() + 4;
    let exif = exif_of(&out[tiff_at..]).unwrap();
    assert!(!has(&exif, Tag::GPSLatitude) && has(&exif, Tag::Make));
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut crc = crc32fast::Hasher::new();
    crc.update(kind);
    crc.update(data);
    [
        &(data.len() as u32).to_be_bytes()[..],
        kind,
        data,
        &crc.finalize().to_be_bytes(),
    ]
    .concat()
}

fn png() -> Vec<u8> {
    [
        b"\x89PNG\r\n\x1A\n".to_vec(),
        png_chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0]),
        png_chunk(b"iCCP", b"icc\0\0not really a profile"),
        png_chunk(b"eXIf", &tiff(&exif_fields(), false)),
        png_chunk(
            b"iTXt",
            &[
                b"XML:com.adobe.xmp\0\0\0\0\0".as_slice(),
                xmp_packet().as_bytes(),
            ]
            .concat(),
        ),
        png_chunk(b"tEXt", b"Comment\0a comment about the trip"),
        png_chunk(b"tIME", &[7, 232, 7, 4, 21, 15, 30]),
        png_chunk(b"IDAT", &[0x78, 0x9C, 0x63, 0, 0, 0, 1, 0, 1]),
        png_chunk(b"IEND", &[]),
    ]
    .concat()
}

/// Every chunk of `png`, checking each one's CRC.
fn png_chunks(png: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let mut out = Vec::new();
    let mut at = 8;
    while at < png.len() {
        let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = png[at + 4..at + 8].try_into().unwrap();
        let data = png[at + 8..at + 8 + len].to_vec();
        let mut crc = crc32fast::Hasher::new();
        crc.update(&kind);
        crc.update(&data);
        assert_eq!(
            crc.finalize().to_be_bytes(),
            png[at + 8 + len..at + 12 + len],
            "{kind:?}"
        );
        out.push((kind, data));
        at += 12 + len;
    }
    out
}

#[test]
fn a_png_s_chunks_are_cleaned_with_their_crcs() {
    let file = png();
    let out = cleaned(&file, StripLevel::Location);
    let chunks = png_chunks(&out);
    let exif = chunks.iter().find(|(k, _)| k == b"eXIf").unwrap();
    let exif = exif_of(&exif.1).unwrap();
    assert!(!has(&exif, Tag::GPSLatitude) && has(&exif, Tag::Make));
    assert!(!contains(&out, b"Paris") && contains(&out, b"a comment"));

    let out = cleaned(&file, StripLevel::All);
    let kinds: Vec<[u8; 4]> = png_chunks(&out).into_iter().map(|(k, _)| k).collect();
    assert_eq!(
        kinds.iter().filter(|k| *k == b"skIp").count(),
        2,
        "tEXt and tIME"
    );
    assert!(kinds.contains(b"iCCP"));
    assert!(!contains(&out, b"a comment") && !contains(&out, b"TestMake"));
}

fn webp() -> Vec<u8> {
    let chunk = |kind: &[u8; 4], data: &[u8]| {
        let mut out = kind.to_vec();
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
        out
    };
    let body = [
        b"WEBP".to_vec(),
        chunk(b"VP8X", &[0x0C, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        chunk(b"VP8L", &[0x2F, 0, 0, 0, 0]),
        chunk(b"EXIF", &tiff(&exif_fields(), true)),
        chunk(b"XMP ", xmp_packet().as_bytes()),
    ]
    .concat();
    [
        b"RIFF".as_slice(),
        &(body.len() as u32).to_le_bytes(),
        &body,
    ]
    .concat()
}

#[test]
fn a_webp_s_chunks_are_cleaned_in_place() {
    let out = cleaned(&webp(), StripLevel::All);
    assert!(!contains(&out, b"TestMake") && !contains(&out, b"Paris"));
    assert!(contains(&out, b"hdrgm"));
}

fn gif() -> Vec<u8> {
    let mut file = b"GIF89a\x01\x00\x01\x00\x00\x00\x00".to_vec();
    file.extend_from_slice(b"\x21\xFF\x0BXMP DataXMP");
    file.extend_from_slice(xmp_packet().as_bytes());
    file.push(0x01);
    file.extend((0..=255u8).rev());
    file.push(0);
    file.extend_from_slice(b"\x21\xFE\x18a comment about the trip\x00");
    file.extend_from_slice(b"\x2C\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0\x3B");
    file
}

#[test]
fn a_gif_s_xmp_and_comments_are_cleaned() {
    let file = gif();
    let out = cleaned(&file, StripLevel::Location);
    assert!(!contains(&out, b"Paris") && contains(&out, b"a comment"));
    let out = cleaned(&file, StripLevel::All);
    assert!(!contains(&out, b"a comment") && !contains(&out, b"2024"));
    // It still walks to its trailer.
    assert_eq!(
        plan(&mut out.as_slice(), StripLevel::All)
            .map(|p| p.is_empty())
            .ok(),
        Some(true)
    );
}

#[test]
fn a_tiff_loses_its_details_and_a_raw_is_refused() {
    let mut fields = exif_fields();
    fields.push(ascii(Tag::Artist, "Someone"));
    let file = tiff(&fields, true);
    let out = cleaned(&file, StripLevel::Location);
    let exif = exif_of(&out).unwrap();
    assert!(!has(&exif, Tag::GPSLatitude) && has(&exif, Tag::Make));
    let out = cleaned(&file, StripLevel::All);
    let exif = exif_of(&out).unwrap();
    for tag in [
        Tag::Make,
        Tag::Model,
        Tag::Artist,
        Tag::DateTimeOriginal,
        Tag::GPSLatitude,
    ] {
        assert!(!has(&exif, tag), "{tag}");
    }
    assert!(has(&exif, Tag::Orientation));

    let mut dng = fields.clone();
    dng.push(Field {
        tag: Tag(Context::Tiff, tiff::DNG_VERSION),
        ifd_num: In::PRIMARY,
        value: Value::Byte(vec![1, 4, 0, 0]),
    });
    let file = tiff(&dng, true);
    assert!(!has(
        &exif_of(&cleaned(&file, StripLevel::Location)).unwrap(),
        Tag::GPSLatitude
    ));
    assert!(matches!(
        plan(&mut file.as_slice(), StripLevel::All),
        Err(StripError::Unsupported)
    ));

    let mut sensor = fields;
    sensor.push(Field {
        tag: Tag::PhotometricInterpretation,
        ifd_num: In::PRIMARY,
        value: Value::Short(vec![32803]),
    });
    let file = tiff(&sensor, false);
    assert!(matches!(
        plan(&mut file.as_slice(), StripLevel::Location),
        Err(StripError::Unsupported)
    ));
}

#[test]
fn every_detail_but_apple_s_hdr_headroom_goes() {
    // An Apple maker note: a burst id, and tags 33 and 48 as SRATIONALs.
    let mut note = b"Apple iOS\0\0\x01MM".to_vec();
    note.extend_from_slice(&3u16.to_be_bytes());
    let values_at = 16 + 3 * 12 + 4;
    for (i, (tag, kind)) in [(0x000Bu16, 2u16), (0x0021, 10), (0x0030, 10)]
        .iter()
        .enumerate()
    {
        note.extend_from_slice(&tag.to_be_bytes());
        note.extend_from_slice(&kind.to_be_bytes());
        note.extend_from_slice(&if *kind == 2 { 8u32 } else { 1 }.to_be_bytes());
        note.extend_from_slice(&((values_at + i * 8) as u32).to_be_bytes());
    }
    note.extend_from_slice(&[0; 4]);
    note.extend_from_slice(b"BURST-ID");
    for (n, d) in [(12i32, 10u32), (5, 1000)] {
        note.extend_from_slice(&n.to_be_bytes());
        note.extend_from_slice(&d.to_be_bytes());
    }
    let mut fields = exif_fields();
    fields.push(Field {
        tag: Tag::MakerNote,
        ifd_num: In::PRIMARY,
        value: Value::Undefined(note, 0),
    });
    let original = tiff(&fields, true);
    let minimal = tiff::minimal(&original);
    assert_eq!(minimal.len(), original.len());
    let (orientation, headroom) = crate::exif::orientation_and_headroom(&minimal);
    assert_eq!(orientation.value(), 6);
    assert!(headroom.is_some());
    assert_eq!(headroom, crate::exif::orientation_and_headroom(&original).1);
    assert!(!contains(&minimal, b"BURST-ID") && !contains(&minimal, b"TestMake"));
}

#[test]
fn iim_loses_its_places_and_reads_on() {
    let resources = iptc_resources();
    let cleaned = tiff::irb_location(&resources).unwrap();
    assert_eq!(cleaned.len(), resources.len());
    assert!(!contains(&cleaned, b"Paris") && !contains(&cleaned, b"France"));
    assert!(contains(&cleaned, b"holiday"));
}

#[test]
fn broken_and_unknown_files_are_refused() {
    let mut broken = jpeg(&[]);
    broken.truncate(30);
    assert!(matches!(
        plan(&mut broken.as_slice(), StripLevel::Location),
        Err(StripError::Malformed(_))
    ));
    assert!(matches!(
        plan(&mut &b"FUJIFILMCCD-RAW 0201"[..], StripLevel::Location),
        Err(StripError::Unsupported)
    ));
    assert!(matches!(
        plan(&mut &b"plain text"[..], StripLevel::All),
        Err(StripError::Malformed(_))
    ));
    assert!(supports("image/heic", StripLevel::All));
    assert!(supports("image/x-adobe-dng", StripLevel::Location));
    assert!(!supports("image/x-adobe-dng", StripLevel::All));
    assert!(!supports("image/x-raw", StripLevel::Location));
    assert!(!supports("video/x-matroska", StripLevel::Location));
}

/// What `exiftool` reads of each fixture once cleaned, when it's on the
/// path: nothing of a place, and without everything, no camera or date.
#[test]
fn exiftool_finds_nothing_left() {
    if std::process::Command::new("exiftool")
        .arg("-ver")
        .output()
        .is_err()
    {
        eprintln!("exiftool isn't on the path; skipping");
        return;
    }
    let dir = std::env::temp_dir().join(format!("noflex-strip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fixtures: Vec<(&str, Vec<u8>)> = vec![
        ("photo.jpg", jpeg(&[])),
        ("photo.png", png()),
        ("photo.tif", tiff(&exif_fields(), true)),
        ("clip.mp4", clip()),
        ("photo.webp", webp()),
        ("photo.gif", gif()),
        (
            "photo.avif",
            crate::avif::write(
                &Av1Image::from_obus(&crate::avif::tests::obus(16, 8, b"picture")).unwrap(),
                Nclx::SRGB,
                &Embedded {
                    exif: Some(tiff(&exif_fields(), false)),
                    xmp: Some(xmp_packet().into_bytes()),
                    icc: None,
                },
                None,
            )
            .unwrap(),
        ),
    ];
    let read = |path: &std::path::Path| -> serde_json::Value {
        let output = std::process::Command::new("exiftool")
            .args(["-j", "-a", "-G1", "-n"])
            .arg(path)
            .output()
            .unwrap();
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()[0].clone()
    };
    // Each fixture says where it was taken to begin with.
    for (name, file) in &fixtures {
        let path = dir.join(name);
        std::fs::write(&path, file).unwrap();
        let tags = read(&path);
        let placed = tags
            .as_object()
            .unwrap()
            .keys()
            .any(|key| key.contains("GPS") || key.ends_with("City"));
        assert!(placed, "{name} has no place to take out: {tags}");
    }
    for level in [StripLevel::Location, StripLevel::All] {
        for (name, file) in &fixtures {
            let path = dir.join(format!("{level:?}-{name}"));
            std::fs::write(&path, cleaned(file, level)).unwrap();
            let json = read(&path);
            let tags = json.as_object().unwrap();
            for key in tags.keys() {
                let tag = key.rsplit(':').next().unwrap_or(key);
                let place = ["GPS", "City", "Country", "Location", "State"]
                    .iter()
                    .any(|word| tag.contains(word));
                assert!(!place, "{level:?} {name}: {key} = {}", tags[key]);
                if level == StripLevel::All {
                    let detail = [
                        "Make",
                        "Model",
                        "DateTimeOriginal",
                        "CreateDate",
                        "Comment",
                        "Keywords",
                    ]
                    .contains(&tag)
                        && tags[key] != serde_json::json!(0)
                        && !tags[key].as_str().is_some_and(|v| v.starts_with("0000"));
                    assert!(!detail, "{level:?} {name}: {key} = {}", tags[key]);
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
