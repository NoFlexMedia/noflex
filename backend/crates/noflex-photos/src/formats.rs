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
}
