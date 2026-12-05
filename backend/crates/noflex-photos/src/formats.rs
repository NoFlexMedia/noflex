// SPDX-License-Identifier: AGPL-3.0-only

//! The files a Photos library takes, by extension.

/// Whether a file is a still or a video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Still,
    Video,
}

/// A format a Photos library takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub kind: MediaKind,
    /// The lowercase extension it's kept under.
    pub extension: &'static str,
    pub mime: &'static str,
}

const FORMATS: &[(&[&str], MediaKind, &str)] = &[
    (&["jpg", "jpeg", "jpe"], MediaKind::Still, "image/jpeg"),
    (&["heic", "heif", "hif"], MediaKind::Still, "image/heic"),
    (&["avif"], MediaKind::Still, "image/avif"),
    (&["png"], MediaKind::Still, "image/png"),
    (&["webp"], MediaKind::Still, "image/webp"),
    (&["gif"], MediaKind::Still, "image/gif"),
    (&["jxl"], MediaKind::Still, "image/jxl"),
    (&["tif", "tiff"], MediaKind::Still, "image/tiff"),
    (&["dng"], MediaKind::Still, "image/x-adobe-dng"),
    (
        &[
            "arw", "cr2", "cr3", "nef", "nrw", "orf", "raf", "rw2", "pef", "srw",
        ],
        MediaKind::Still,
        "image/x-raw",
    ),
    (&["mp4", "m4v"], MediaKind::Video, "video/mp4"),
    (&["mov", "qt"], MediaKind::Video, "video/quicktime"),
    (&["3gp", "3gpp"], MediaKind::Video, "video/3gpp"),
    (&["mkv"], MediaKind::Video, "video/x-matroska"),
    (&["webm"], MediaKind::Video, "video/webm"),
    (&["avi"], MediaKind::Video, "video/x-msvideo"),
    (&["mts", "m2ts"], MediaKind::Video, "video/mp2t"),
];

/// The format `file_name` names by its extension, if a Photos library takes
/// it.
pub fn format_of(file_name: &str) -> Option<Format> {
    let (_, extension) = file_name.rsplit_once('.')?;
    let extension = extension.to_ascii_lowercase();
    FORMATS.iter().find_map(|(extensions, kind, mime)| {
        let found = extensions.iter().find(|e| **e == extension)?;
        Some(Format {
            kind: *kind,
            extension: found,
            mime,
        })
    })
}

/// Whether `mime` is a camera's RAW format, whose pixels are sensor data
/// to be developed rather than a picture.
pub fn is_raw(mime: &str) -> bool {
    matches!(mime, "image/x-raw" | "image/x-adobe-dng")
}

/// The format a file kept under `extension` is, for serving it back.
pub fn format_of_extension(extension: &str) -> Option<Format> {
    format_of(&format!(".{extension}"))
}

/// What a file's first bytes say it is: the containers the formats a
/// Photos library takes come in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Container {
    Jpeg,
    Png,
    Webp,
    Gif,
    /// JPEG XL, bare or in its box container.
    Jxl,
    /// TIFF, and the RAW formats built on it (DNG, ARW, CR2, NEF, ORF,
    /// RW2, ...).
    Tiff,
    /// Fujifilm's RAF.
    Raf,
    /// ISO base media files: HEIF, AVIF, CR3, MP4, QuickTime and 3GP.
    Isobmff,
    /// Matroska and WebM.
    Matroska,
    Avi,
    /// MPEG transport streams, bare or with the 4-byte timestamps of M2TS.
    MpegTs,
}

/// How many of a file's first bytes [`Container::of`] needs.
pub const SNIFF_LEN: usize = 200;

impl Container {
    /// The container `head`, a file's first bytes (at least
    /// [`SNIFF_LEN`] of them where the file has that many), says the file
    /// is; `None` for anything a Photos library doesn't take.
    pub fn of(head: &[u8]) -> Option<Self> {
        let at =
            |offset: usize, magic: &[u8]| head.get(offset..offset + magic.len()) == Some(magic);
        if at(0, b"\xFF\xD8\xFF") {
            Some(Self::Jpeg)
        } else if at(0, b"\x89PNG\r\n\x1A\n") {
            Some(Self::Png)
        } else if at(0, b"RIFF") && at(8, b"WEBP") {
            Some(Self::Webp)
        } else if at(0, b"RIFF") && at(8, b"AVI ") {
            Some(Self::Avi)
        } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
            Some(Self::Gif)
        } else if at(0, b"\xFF\x0A") || at(0, b"\0\0\0\x0CJXL \r\n\x87\n") {
            Some(Self::Jxl)
        } else if [
            b"II*\0".as_slice(),
            b"MM\0*",
            // Olympus' ORF and Panasonic's RW2 change TIFF's magic number.
            b"IIRO",
            b"IIRS",
            b"MMOR",
            b"IIU\0",
        ]
        .iter()
        .any(|magic| at(0, magic))
        {
            Some(Self::Tiff)
        } else if at(0, b"FUJIFILMCCD-RAW ") {
            Some(Self::Raf)
        } else if at(0, b"\x1A\x45\xDF\xA3") {
            Some(Self::Matroska)
        } else if (at(0, b"\x47") && at(188, b"\x47")) || (at(4, b"\x47") && at(196, b"\x47")) {
            Some(Self::MpegTs)
        } else if [
            b"ftyp".as_slice(),
            // QuickTime files may open with any of these atoms instead.
            b"moov",
            b"mdat",
            b"wide",
            b"free",
            b"skip",
            b"pnot",
        ]
        .iter()
        .any(|atom| at(4, atom))
        {
            Some(Self::Isobmff)
        } else {
            None
        }
    }

    /// Whether a file of this container can be of `kind`. ISO base media
    /// files are both.
    pub fn holds(self, kind: MediaKind) -> bool {
        match self {
            Self::Isobmff => true,
            Self::Matroska | Self::Avi | Self::MpegTs => kind == MediaKind::Video,
            Self::Jpeg
            | Self::Png
            | Self::Webp
            | Self::Gif
            | Self::Jxl
            | Self::Tiff
            | Self::Raf => kind == MediaKind::Still,
        }
    }
}

/// The format whose type is `mime`, for a file kept without a name.
pub fn format_of_mime(mime: &str) -> Option<Format> {
    FORMATS.iter().find_map(|(extensions, kind, known)| {
        (*known == mime).then(|| Format {
            kind: *kind,
            extension: extensions[0],
            mime: known,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_stills_videos_and_raw() {
        assert_eq!(format_of("IMG_0001.HEIC").unwrap().kind, MediaKind::Still);
        assert_eq!(format_of("IMG_0001.HEIC").unwrap().extension, "heic");
        assert_eq!(format_of("clip.MOV").unwrap().mime, "video/quicktime");
        assert_eq!(format_of("DSC01234.ARW").unwrap().mime, "image/x-raw");
        assert_eq!(format_of("notes.txt"), None);
        assert_eq!(format_of("no-extension"), None);
        assert_eq!(format_of_extension("jpeg").unwrap().mime, "image/jpeg");
        assert_eq!(format_of_mime("video/quicktime").unwrap().extension, "mov");
    }

    #[test]
    fn knows_a_container_by_its_first_bytes() {
        let mut heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic".to_vec();
        heic.resize(SNIFF_LEN, 0);
        assert_eq!(Container::of(&heic), Some(Container::Isobmff));
        assert_eq!(
            Container::of(b"\xFF\xD8\xFF\xE1\0\0Exif"),
            Some(Container::Jpeg)
        );
        assert_eq!(Container::of(b"IIRO\x08\0"), Some(Container::Tiff));
        assert_eq!(
            Container::of(b"RIFF\0\0\0\0WEBPVP8 "),
            Some(Container::Webp)
        );
        let mut ts = vec![0u8; 2 * 188];
        ts[0] = 0x47;
        ts[188] = 0x47;
        assert_eq!(Container::of(&ts), Some(Container::MpegTs));
        // A playlist, a concat script or a page is no photo, whatever its
        // name says.
        assert_eq!(Container::of(b"ffconcat version 1.0\nfile 12\n"), None);
        assert_eq!(Container::of(b"#EXTM3U\n"), None);
        assert_eq!(Container::of(b""), None);
        assert!(Container::Isobmff.holds(MediaKind::Still));
        assert!(Container::Isobmff.holds(MediaKind::Video));
        assert!(!Container::Png.holds(MediaKind::Video));
        assert!(!Container::Matroska.holds(MediaKind::Still));
    }
}
