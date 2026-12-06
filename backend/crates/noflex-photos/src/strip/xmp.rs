// SPDX-License-Identifier: AGPL-3.0-only

//! Rewriting an XMP packet without what it says of a place, or with only
//! what showing the picture needs, padded with whitespace to the length it
//! had: XMP's own way of being edited in place.

use std::borrow::Cow;

use quick_xml::{
    NsReader, Writer,
    events::{BytesStart, Event, attributes::Attribute},
    name::{QName, ResolveResult},
};

use super::StripLevel;

const EXIF: &str = "http://ns.adobe.com/exif/1.0/";
const PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
const IPTC_CORE: &str = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";
const IPTC_EXT: &str = "http://iptc.org/std/Iptc4xmpExt/2008-02-29/";
const DJI: &str = "http://www.dji.com/drone-dji/1.0/";
const GPANO: &str = "http://ns.google.com/photos/1.0/panorama/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const META: &str = "adobe:ns:meta/";

/// Namespaces kept whole under [`StripLevel::All`]: how a gain map is
/// applied, and where a container's parts lie.
const KEPT_NAMESPACES: &[&str] = &[
    "http://ns.adobe.com/hdr-gain-map/1.0/",
    "http://ns.google.com/photos/1.0/container/",
    "http://ns.google.com/photos/1.0/container/item/",
    "http://ns.apple.com/HDRGainMap/1.0/",
    "http://ns.apple.com/pixeldatainfo/1.0/",
];

/// Single properties kept under [`StripLevel::All`]: a motion photo's clip
/// and a panorama's projection.
const KEPT_PROPERTIES: &[(&str, &str)] = &[
    ("http://ns.google.com/photos/1.0/camera/", "MotionPhoto"),
    (
        "http://ns.google.com/photos/1.0/camera/",
        "MotionPhotoVersion",
    ),
    (
        "http://ns.google.com/photos/1.0/camera/",
        "MotionPhotoPresentationTimestampUs",
    ),
    ("http://ns.google.com/photos/1.0/camera/", "MicroVideo"),
    (
        "http://ns.google.com/photos/1.0/camera/",
        "MicroVideoVersion",
    ),
    (
        "http://ns.google.com/photos/1.0/camera/",
        "MicroVideoOffset",
    ),
    (
        "http://ns.google.com/photos/1.0/camera/",
        "MicroVideoPresentationTimestampUs",
    ),
    (GPANO, "UsePanoramaViewer"),
    (GPANO, "ProjectionType"),
    (GPANO, "CroppedAreaImageWidthPixels"),
    (GPANO, "CroppedAreaImageHeightPixels"),
    (GPANO, "FullPanoWidthPixels"),
    (GPANO, "FullPanoHeightPixels"),
    (GPANO, "CroppedAreaLeftPixels"),
    (GPANO, "CroppedAreaTopPixels"),
    (GPANO, "InitialViewHeadingDegrees"),
    (GPANO, "InitialViewPitchDegrees"),
    (GPANO, "InitialViewRollDegrees"),
    (GPANO, "InitialHorizontalFOVDegrees"),
    ("http://ns.adobe.com/tiff/1.0/", "Orientation"),
];

/// Whether `ns:name` says where the picture was taken.
fn is_location(ns: &str, name: &str) -> bool {
    match ns {
        EXIF => name.starts_with("GPS"),
        PHOTOSHOP => matches!(name, "City" | "State" | "Country"),
        IPTC_CORE => matches!(name, "Location" | "CountryCode"),
        IPTC_EXT => matches!(name, "LocationCreated" | "LocationShown"),
        DJI => {
            let lower = name.to_ascii_lowercase();
            lower.starts_with("gps") || lower.contains("altitude")
        }
        _ => false,
    }
}

/// What a rewrite leaves out: a [`StripLevel`]'s, or only what says where
/// the file's own parts lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Strip(StripLevel),
    Layout,
}

/// Whether a property survives `mode`.
fn keeps(mode: Mode, ns: &str, name: &str) -> bool {
    let kept = || {
        KEPT_NAMESPACES.contains(&ns) || KEPT_PROPERTIES.iter().any(|&(n, p)| n == ns && p == name)
    };
    match mode {
        Mode::Strip(StripLevel::Location) => !is_location(ns, name),
        Mode::Strip(StripLevel::All) => kept(),
        // What `All` keeps describes the file's parts, but for the
        // panorama, which describes the picture. The orientation goes too:
        // a copy's pixels are upright.
        Mode::Layout => !kept() || ns == GPANO,
    }
}

/// `packet` without what says where a file's parts lie and how they apply
/// (a container directory, a motion photo's clip, a gain map's XMP), for a
/// file made from the one it describes, whose parts lie elsewhere or are
/// described otherwise. `None` when it isn't XML.
pub fn without_layout(packet: &[u8]) -> Option<Vec<u8>> {
    filter(packet, Mode::Layout)
}

/// The smallest packet that says nothing.
const EMPTY: &[u8] = b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>";

/// `packet` rewritten for `level`, exactly as long as it was. A packet
/// that doesn't parse, or whose rewrite comes out longer, becomes an empty
/// one, as its properties can't be told apart; `None` only when even that
/// doesn't fit.
pub(super) fn rewrite(packet: &[u8], level: StripLevel) -> Option<Vec<u8>> {
    let rewritten = filter(packet, Mode::Strip(level)).filter(|out| out.len() <= packet.len());
    let out = match rewritten {
        Some(out) => out,
        None if EMPTY.len() <= packet.len() => EMPTY.to_vec(),
        None => return None,
    };
    Some(pad(out, packet.len()))
}

/// Pad `out` with whitespace to `len`, before the packet's closing
/// processing instruction where it has one, as XMP pads.
fn pad(mut out: Vec<u8>, len: usize) -> Vec<u8> {
    let room = len - out.len();
    if room == 0 {
        return out;
    }
    let mut padding: Vec<u8> = (0..room)
        .map(|i| if i % 100 == 99 { b'\n' } else { b' ' })
        .collect();
    match crate::xmp::find(&out, b"<?xpacket end") {
        Some(at) => {
            out.splice(at..at, padding);
        }
        None => out.append(&mut padding),
    }
    out
}

fn namespace(ns: &ResolveResult<'_>) -> Option<String> {
    match ns {
        ResolveResult::Bound(ns) => Some(ns.as_ref().to_string()),
        _ => None,
    }
}

/// What becomes of an element.
enum Judged {
    Drop,
    /// Kept, and with it everything inside when `whole`.
    Keep {
        whole: bool,
    },
}

fn judge(ns: Option<&str>, element: &BytesStart<'_>, mode: Mode, inside_kept: bool) -> Judged {
    if inside_kept {
        return Judged::Keep { whole: true };
    }
    match ns {
        None | Some(RDF) | Some(META) => Judged::Keep { whole: false },
        Some(ns) => {
            let name = element.local_name().as_ref().to_string();
            if keeps(mode, ns, &name) {
                Judged::Keep {
                    whole: mode == Mode::Strip(StripLevel::All),
                }
            } else {
                Judged::Drop
            }
        }
    }
}

/// `element` with only the attributes `mode` keeps: namespace
/// declarations, RDF's own, and properties written as attributes that
/// survive. Inside a kept property, all of them.
fn attributes<'a>(
    reader: &NsReader<&[u8]>,
    element: &BytesStart<'a>,
    mode: Mode,
    whole: bool,
) -> Option<BytesStart<'static>> {
    let name = element.name().as_ref().to_string();
    let mut out = BytesStart::new(name);
    for attr in element.attributes().with_checks(false) {
        let attr = attr.ok()?;
        let key = attr.key.as_ref();
        let kept = whole || key == "xmlns" || key.starts_with("xmlns:") || {
            let (ns, local) = reader.resolver().resolve_attribute(attr.key);
            match namespace(&ns).as_deref() {
                None | Some(RDF) => true,
                // The toolkit that wrote it.
                Some(META) => mode != Mode::Strip(StripLevel::All),
                Some(ns) => keeps(mode, ns, local.as_ref()),
            }
        };
        if !kept {
            continue;
        }
        // Written back between double quotes, whichever it came in.
        let value = attr.value.replace('"', "&quot;");
        out.push_attribute(Attribute {
            key: QName(key),
            value: Cow::Owned(value),
        });
    }
    Some(out)
}

/// `packet` without what `mode` drops, or `None` if it isn't XML.
fn filter(packet: &[u8], mode: Mode) -> Option<Vec<u8>> {
    let mut reader = NsReader::from_reader(packet);
    reader.config_mut().check_end_names = true;
    let mut writer = Writer::new(Vec::with_capacity(packet.len()));
    // How deep inside a dropped element; and for each open element written,
    // whether everything inside it stays.
    let mut dropping = 0usize;
    let mut open: Vec<bool> = Vec::new();
    loop {
        let (ns, event) = reader.read_resolved_event().ok()?;
        let ns = namespace(&ns);
        if dropping > 0 {
            match event {
                Event::Start(_) => dropping += 1,
                Event::End(_) => dropping -= 1,
                Event::Eof => return None,
                _ => {}
            }
            continue;
        }
        let inside_kept = open.last().copied().unwrap_or(false);
        match event {
            Event::Eof => break,
            Event::Start(element) => match judge(ns.as_deref(), &element, mode, inside_kept) {
                Judged::Drop => dropping = 1,
                Judged::Keep { whole } => {
                    let written = attributes(&reader, &element, mode, inside_kept || whole)?;
                    writer.write_event(Event::Start(written)).ok()?;
                    open.push(inside_kept || whole);
                }
            },
            Event::Empty(element) => {
                if let Judged::Keep { whole } = judge(ns.as_deref(), &element, mode, inside_kept) {
                    let written = attributes(&reader, &element, mode, inside_kept || whole)?;
                    writer.write_event(Event::Empty(written)).ok()?;
                }
            }
            Event::End(end) => {
                open.pop();
                writer.write_event(Event::End(end)).ok()?;
            }
            other => writer.write_event(other).ok()?,
        }
    }
    Some(writer.into_inner())
}
