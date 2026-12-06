// SPDX-License-Identifier: AGPL-3.0-only

//! Just enough XMP: the properties cameras use to say a photo is more than
//! one picture.

use quick_xml::{
    NsReader, XmlVersion,
    events::{BytesStart, Event},
    name::ResolveResult,
};

use crate::CaptureTime;

pub(crate) const CAMERA: &str = "http://ns.google.com/photos/1.0/camera/";
pub(crate) const CONTAINER: &str = "http://ns.google.com/photos/1.0/container/";
pub(crate) const ITEM: &str = "http://ns.google.com/photos/1.0/container/item/";
pub(crate) const GAIN_MAP: &str = "http://ns.adobe.com/hdr-gain-map/1.0/";
pub(crate) const PANORAMA: &str = "http://ns.google.com/photos/1.0/panorama/";
pub(crate) const DEPTH: &str = "http://ns.google.com/photos/1.0/depthmap/";
const XMP_BASIC: &str = "http://ns.adobe.com/xap/1.0/";
const PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// A `Container:Item` of a Google container directory: one part of the
/// file, in the order they're laid out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DirectoryItem {
    pub mime: Option<String>,
    pub semantic: Option<String>,
    pub length: Option<u64>,
    pub padding: Option<u64>,
}

/// The properties of one XMP packet, by namespace and local name.
#[derive(Debug, Clone, Default)]
pub(crate) struct Xmp {
    properties: Vec<(String, String, String)>,
    pub directory: Vec<DirectoryItem>,
}

/// The first XMP packet in `bytes`, wherever the format keeps it: a JPEG
/// APP1 segment, a HEIF item, a PNG or WebP chunk all hold it as plain XML.
pub(crate) fn find_packet(bytes: &[u8]) -> Option<&[u8]> {
    let start = find(bytes, b"<x:xmpmeta")?;
    let end = find(&bytes[start..], b"</x:xmpmeta>")? + start + b"</x:xmpmeta>".len();
    Some(&bytes[start..end])
}

pub(crate) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

impl Xmp {
    /// Read what it can of `packet`, keeping whatever came before an error.
    pub(crate) fn parse(packet: &[u8]) -> Self {
        let mut xmp = Self::default();
        let mut reader = NsReader::from_reader(packet);
        // The element whose text is a property's value, while inside it.
        let mut open: Option<(String, String)> = None;
        // The property an `rdf:Seq`'s items are values of.
        let mut property: Option<(String, String)> = None;
        while let Ok((ns, event)) = reader.read_resolved_event() {
            match (namespace(&ns), event) {
                (_, Event::Eof) => break,
                (ns, Event::Start(element)) => {
                    xmp.attributes(&reader, &element);
                    open = ns.map(|ns| (ns, local(&element)));
                    match &open {
                        Some((ns, name)) if ns == RDF && name == "li" => {
                            open = property.clone();
                        }
                        Some((ns, _)) if ns != RDF => property = open.clone(),
                        _ => {}
                    }
                }
                (ns, Event::Empty(element)) => {
                    xmp.attributes(&reader, &element);
                    if ns.as_deref() == Some(CONTAINER) && local(&element) == "Item" {
                        xmp.directory.push(item(&reader, &element));
                    }
                    open = None;
                }
                (_, Event::Text(text)) => {
                    if let Some((ns, name)) = open.take() {
                        let value = text.xml_content(XmlVersion::Implicit1_0);
                        let value = value.trim();
                        if !value.is_empty() && ns != RDF {
                            xmp.properties.push((ns, name, value.to_string()));
                        }
                    }
                }
                (_, Event::End(_)) => open = None,
                _ => {}
            }
        }
        xmp
    }

    fn attributes<R>(&mut self, reader: &NsReader<R>, element: &BytesStart<'_>) {
        for attr in element.attributes().flatten() {
            let (ns, name) = reader.resolver().resolve_attribute(attr.key);
            let Some(ns) = namespace(&ns) else { continue };
            if ns == RDF || ns == ITEM {
                continue;
            }
            if let Ok(value) = attr.normalized_value(XmlVersion::Implicit1_0) {
                let name = name.as_ref().to_string();
                self.properties.push((ns, name, value.trim().to_string()));
            }
        }
    }

    /// Every value of `namespace:name`, in order: an `rdf:Seq`'s items.
    pub(crate) fn get_all(&self, namespace: &str, name: &str) -> Vec<&str> {
        self.properties
            .iter()
            .filter(|(ns, n, _)| ns == namespace && n == name)
            .map(|(_, _, value)| value.as_str())
            .collect()
    }

    /// The first value of `namespace:name`.
    pub(crate) fn get(&self, namespace: &str, name: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|(ns, n, _)| ns == namespace && n == name)
            .map(|(_, _, value)| value.as_str())
    }

    fn uses(&self, namespace: &str) -> bool {
        self.properties.iter().any(|(ns, _, _)| ns == namespace)
    }

    pub(crate) fn has_gain_map(&self) -> bool {
        self.uses(GAIN_MAP)
    }

    pub(crate) fn has_depth_map(&self) -> bool {
        self.uses(DEPTH)
    }

    pub(crate) fn is_panorama(&self) -> bool {
        self.get(PANORAMA, "ProjectionType")
            .is_some_and(|p| p.eq_ignore_ascii_case("equirectangular"))
            || self
                .get(PANORAMA, "UsePanoramaViewer")
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
    }

    /// `xmp:CreateDate` or `photoshop:DateCreated`: ISO 8601, with or without
    /// an offset.
    pub(crate) fn date_created(&self) -> Option<CaptureTime> {
        let text = self
            .get(XMP_BASIC, "CreateDate")
            .or_else(|| self.get(PHOTOSHOP, "DateCreated"))?;
        parse_iso(text)
    }
}

fn namespace(ns: &ResolveResult<'_>) -> Option<String> {
    match ns {
        ResolveResult::Bound(ns) => Some(ns.as_ref().to_string()),
        _ => None,
    }
}

fn local(element: &BytesStart<'_>) -> String {
    element.local_name().as_ref().to_string()
}

fn item<R>(reader: &NsReader<R>, element: &BytesStart<'_>) -> DirectoryItem {
    let mut item = DirectoryItem::default();
    for attr in element.attributes().flatten() {
        let (ns, name) = reader.resolver().resolve_attribute(attr.key);
        if namespace(&ns).as_deref() != Some(ITEM) {
            continue;
        }
        let Ok(value) = attr.normalized_value(XmlVersion::Implicit1_0) else {
            continue;
        };
        let value = value.trim().to_string();
        match name.as_ref() {
            "Mime" => item.mime = Some(value),
            "Semantic" => item.semantic = Some(value),
            "Length" => item.length = value.parse().ok(),
            "Padding" => item.padding = value.parse().ok(),
            _ => {}
        }
    }
    item
}

/// `YYYY-MM-DDTHH:MM[:SS[.fff]][Z|±HH:MM]`.
pub(crate) fn parse_iso(text: &str) -> Option<CaptureTime> {
    let text = text.trim();
    let (datetime, offset) = match text
        .find(['Z', '+'])
        .or_else(|| text.rfind('-').filter(|&i| i > 10))
    {
        Some(i) if &text[i..] == "Z" => (&text[..i], time::UtcOffset::from_hms(0, 0, 0).ok()),
        Some(i) => (&text[..i], crate::exif::parse_offset(&text[i..])),
        None => (text, None),
    };
    let (date, clock) = datetime.split_once('T')?;
    let (clock, fraction) = clock.split_once('.').unwrap_or((clock, ""));
    let clock = if clock.len() == 5 {
        format!("{clock}:00")
    } else {
        clock.to_string()
    };
    let local = crate::exif::parse_datetime(&format!("{} {clock}", date.replace('-', ":")))?;
    let local = if fraction.is_empty() {
        local
    } else {
        let digits: String = fraction.chars().take(9).collect();
        let nanos = digits.parse::<u32>().ok()? * 10u32.pow(9 - digits.len() as u32);
        local.replace_nanosecond(nanos).ok()?
    };
    Some(CaptureTime { local, offset })
}

impl CaptureTime {
    /// The moment, taking an unrecorded offset as `fallback`.
    pub fn at_offset(self, fallback: time::UtcOffset) -> time::OffsetDateTime {
        self.local.assume_offset(self.offset.unwrap_or(fallback))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use time::macros::{datetime, offset};

    use super::*;

    pub(crate) const MOTION_PHOTO_XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description rdf:about=""
        xmlns:Camera="http://ns.google.com/photos/1.0/camera/"
        xmlns:Container="http://ns.google.com/photos/1.0/container/"
        xmlns:Item="http://ns.google.com/photos/1.0/container/item/"
        xmlns:hdrgm="http://ns.adobe.com/hdr-gain-map/1.0/"
        xmlns:xmp="http://ns.adobe.com/xap/1.0/"
        Camera:MotionPhoto="1"
        Camera:MotionPhotoVersion="1"
        Camera:MotionPhotoPresentationTimestampUs="968644"
        hdrgm:Version="1.0">
      <xmp:CreateDate>2026-05-01T08:30:15.5+02:00</xmp:CreateDate>
      <Container:Directory>
        <rdf:Seq>
          <rdf:li rdf:parseType="Resource">
            <Container:Item Item:Mime="image/jpeg" Item:Semantic="Primary" Item:Length="0" Item:Padding="0"/>
          </rdf:li>
          <rdf:li rdf:parseType="Resource">
            <Container:Item Item:Mime="image/jpeg" Item:Semantic="GainMap" Item:Length="20"/>
          </rdf:li>
          <rdf:li rdf:parseType="Resource">
            <Container:Item Item:Mime="video/mp4" Item:Semantic="MotionPhoto" Item:Length="40" Item:Padding="0"/>
          </rdf:li>
        </rdf:Seq>
      </Container:Directory>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>"#;

    #[test]
    fn reads_properties_in_either_form_and_the_directory() {
        let packet = format!("junk before {MOTION_PHOTO_XMP} junk after");
        let xmp = Xmp::parse(find_packet(packet.as_bytes()).expect("packet"));
        assert_eq!(xmp.get(CAMERA, "MotionPhoto"), Some("1"));
        assert!(xmp.has_gain_map());
        assert!(!xmp.is_panorama());
        assert_eq!(xmp.directory.len(), 3);
        assert_eq!(xmp.directory[2].semantic.as_deref(), Some("MotionPhoto"));
        assert_eq!(xmp.directory[2].length, Some(40));
        assert_eq!(
            xmp.date_created(),
            Some(CaptureTime {
                local: datetime!(2026-05-01 08:30:15.5),
                offset: Some(offset!(+2)),
            })
        );
    }

    #[test]
    fn reads_panoramas_and_bare_dates() {
        let xmp = Xmp::parse(
            br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description xmlns:GPano="http://ns.google.com/photos/1.0/panorama/" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/">
            <GPano:ProjectionType>equirectangular</GPano:ProjectionType>
            <photoshop:DateCreated>2020-02-29T23:59</photoshop:DateCreated>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#,
        );
        assert!(xmp.is_panorama());
        assert_eq!(
            xmp.date_created(),
            Some(CaptureTime {
                local: datetime!(2020-02-29 23:59:00),
                offset: None,
            })
        );
        assert_eq!(
            parse_iso("2021-06-01T12:00:00Z").unwrap().offset,
            Some(offset!(UTC))
        );
        assert_eq!(
            parse_iso("2021-06-01T12:00:00-04:00").unwrap().offset,
            Some(offset!(-4))
        );
    }

    #[test]
    fn survives_broken_xml() {
        let xmp = Xmp::parse(b"<x:xmpmeta><unclosed attr=\"1\"><<<");
        assert!(xmp.directory.is_empty());
    }
}
