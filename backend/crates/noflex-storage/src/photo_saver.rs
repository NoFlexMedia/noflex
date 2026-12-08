// SPDX-License-Identifier: AGPL-3.0-only

//! Storage-shape types for the storage saver and multi-frame captures: the
//! files a photo is kept as, and how an upload lands among the others.

use async_graphql::{Enum, SimpleObject};
use noflex_core::{MediaFileId, WorkId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::photos::PhotoFidelity;

/// What a file of a photo or video holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoFileRole {
    /// The picture or video itself, as uploaded or optimized.
    Primary,
    /// A motion photo's or Live Photo's clip.
    Motion,
    /// Another picture of the same moment, as Top Shot keeps.
    Frame,
    /// The RAW file a JPEG was shot alongside.
    Raw,
}

/// Where a file of a photo or video came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoFileOrigin {
    /// Uploaded as it is.
    Upload,
    /// An AVIF or AV1 copy of an upload, kept once the upload is discarded.
    Optimized,
    /// Cut out of an upload that carries it, as a motion photo carries its
    /// clip.
    Extracted,
}

/// One file of a photo or video.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct PhotoFile {
    #[graphql(name = "id")]
    pub media_file_id: MediaFileId,
    pub work_id: WorkId,
    pub role: PhotoFileRole,
    pub origin: PhotoFileOrigin,
    /// The file it was made from, while that's kept; null for an upload. A
    /// file with no source counts toward its owner's quota.
    #[graphql(skip)]
    pub source_id: Option<MediaFileId>,
    pub mime: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub size_bytes: u64,
    /// Where it's sealed on disk.
    #[graphql(skip)]
    pub path: String,
    /// An upload's SHA-256, hex.
    #[graphql(skip)]
    pub checksum: Option<String>,
    /// For an optimized copy: decoded and found to match its original.
    #[graphql(skip)]
    pub verified: bool,
}

impl PhotoFile {
    /// Whether it counts toward its owner's quota.
    pub fn counts(&self) -> bool {
        self.source_id.is_none()
    }
}

#[async_graphql::ComplexObject]
impl PhotoFile {
    /// Where to fetch it, signed for the caller. Honours byte ranges.
    async fn url(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<String> {
        crate::photos::signed_photo_url(
            ctx,
            self.work_id,
            &format!("files/{}", self.media_file_id),
            None,
        )
    }

    /// A video's codecs as RFC 6381 names them (`hvc1.2.4.L153.B0,mp4a.40.2`),
    /// for asking a browser whether it plays the file; null for a still, and
    /// for a video until it's been probed or when a codec has no such name.
    async fn codecs(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        if !self.mime.starts_with("video/") {
            return Ok(None);
        }
        let media = crate::domain::complex_storage(ctx)?
            .media_file_by_id(self.media_file_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(media.and_then(|m| Some(m.probe.0.get("codecs")?.as_str()?.to_string())))
    }
}

/// The two encodings a made picture comes in: AVIF for whatever asks for it,
/// JPEG for the rest. Also what a library's storage saver makes a still's
/// copy as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Enum)]
pub enum PhotoImageFormat {
    #[default]
    Avif,
    Jpeg,
}

impl PhotoImageFormat {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Avif => "image/avif",
            Self::Jpeg => "image/jpeg",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Avif => "avif",
            Self::Jpeg => "jpeg",
        }
    }
}

/// Where a committed upload went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhotoCommit {
    /// It's a new asset. `absorbed` are assets it took in as its own parts,
    /// now gone: a Live Photo's clip or a RAW that arrived first. Their made
    /// pictures are left on disk for the caller to remove.
    Landed { work: WorkId, absorbed: Vec<WorkId> },
    /// It joined `work` as one of its parts: a Live Photo's clip, or a RAW
    /// beside its JPEG.
    Attached { work: WorkId, role: PhotoFileRole },
}

impl PhotoCommit {
    /// The asset the upload is now part of.
    pub fn work(&self) -> WorkId {
        match self {
            Self::Landed { work, .. } | Self::Attached { work, .. } => *work,
        }
    }
}

/// What making an asset's optimized copies came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Optimization {
    /// These copies were made, each naming the upload it's a copy of.
    Made(Vec<PhotoFile>),
    /// These copies were made (a clip's, say), and its still keeps its
    /// original for `why`.
    Kept {
        made: Vec<PhotoFile>,
        why: PhotoKeptReason,
    },
    /// They couldn't be made; the asset isn't tried again.
    Failed,
}

/// Why the storage saver keeps a still's original rather than a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoKeptReason {
    /// A camera's RAW file, which is never optimized.
    Raw,
    /// Already in the library's copy format, and within its cap.
    SameFormat,
    /// Already compressed as far as a copy would be.
    Compact,
    /// A copy saved too little to be worth what it loses, or, converting it,
    /// came out much larger.
    SmallSaving,
    /// It has transparency, which copies don't keep.
    Transparent,
    /// Too large to decode safely.
    TooLarge,
    /// An animation, whose copy would be its first frame.
    Animated,
    /// It carries parts that couldn't all be read, which a copy would lose.
    PartsUnread,
}

impl PhotoKeptReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::SameFormat => "same_format",
            Self::Compact => "compact",
            Self::SmallSaving => "small_saving",
            Self::Transparent => "transparent",
            Self::TooLarge => "too_large",
            Self::Animated => "animated",
            Self::PartsUnread => "parts_unread",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Raw,
            Self::SameFormat,
            Self::Compact,
            Self::SmallSaving,
            Self::Transparent,
            Self::TooLarge,
            Self::Animated,
            Self::PartsUnread,
        ]
        .into_iter()
        .find(|reason| reason.as_str() == text)
    }
}

/// A file a library keeps exactly as it was uploaded, outside the Locked
/// Folder and the trash: what a device checks before deleting its own copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoHeldOriginal {
    /// Its SHA-256, hex.
    pub checksum: String,
    /// How the photo it's part of is kept: `OPTIMIZED` keeps only the
    /// storage saver's copy once `originalDiscardAt` passes.
    pub fidelity: PhotoFidelity,
    /// When the original goes; null while it's kept for good.
    pub original_discard_at: Option<OffsetDateTime>,
}

/// How the storage saver makes a video's copy: in which codec, and on the
/// server's processor or its graphics hardware. In the order a library that
/// hasn't chosen is offered them ([`PhotoVideoEncoders::recommended`]): the
/// processor first, whose copies are about two thirds the size of the
/// hardware's at the same quality (`docs/IMAGE_ENCODING.md#hardware`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PhotoVideoEncoding {
    /// AV1 on the processor (SVT-AV1): the smallest copies, and the slowest.
    #[graphql(name = "AV1_SOFTWARE")]
    Av1Software,
    /// AV1 on the graphics hardware: small copies, made quickly.
    #[graphql(name = "AV1_HARDWARE")]
    Av1Hardware,
    /// H.264 on the processor (x264): copies anything plays.
    #[graphql(name = "H264_SOFTWARE")]
    H264Software,
    /// H.264 on the graphics hardware.
    #[graphql(name = "H264_HARDWARE")]
    H264Hardware,
    /// No copy: every video keeps its original.
    Original,
}

impl PhotoVideoEncoding {
    pub const ALL: [Self; 5] = [
        Self::Av1Software,
        Self::Av1Hardware,
        Self::H264Software,
        Self::H264Hardware,
        Self::Original,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Av1Hardware => "av1_hardware",
            Self::Av1Software => "av1_software",
            Self::H264Hardware => "h264_hardware",
            Self::H264Software => "h264_software",
            Self::Original => "original",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.as_str() == text)
    }

    /// Whether it runs on the processor, where [`PhotoVideoEffort`] applies.
    pub fn is_software(self) -> bool {
        matches!(self, Self::Av1Software | Self::H264Software)
    }
}

/// How hard a processor encoder works on a video's copy: more effort makes
/// a smaller copy and takes longer. Graphics hardware has none to choose.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize, Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum PhotoVideoEffort {
    Quick,
    #[default]
    Balanced,
    Thorough,
}

impl PhotoVideoEffort {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Balanced => "balanced",
            Self::Thorough => "thorough",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Quick, Self::Balanced, Self::Thorough]
            .into_iter()
            .find(|e| e.as_str() == text)
    }
}

/// What an administrator lets every library make its video copies with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoVideoPolicy {
    /// The encodings a library may choose, in [`PhotoVideoEncoding::ALL`]'s
    /// order. Never empty.
    pub allowed: Vec<PhotoVideoEncoding>,
    /// The most effort a library may ask of a processor encoder.
    pub max_effort: PhotoVideoEffort,
}

impl Default for PhotoVideoPolicy {
    fn default() -> Self {
        Self {
            allowed: PhotoVideoEncoding::ALL.to_vec(),
            max_effort: PhotoVideoEffort::Balanced,
        }
    }
}

/// Which of the video encodings this server can run, found when it starts:
/// hardware only once it has encoded a frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhotoVideoEncoders {
    /// What encodes AV1 in hardware (`Intel Quick Sync`); `None` when
    /// nothing here does.
    pub av1_hardware: Option<String>,
    /// What encodes H.264 in hardware.
    pub h264_hardware: Option<String>,
    /// Whether ffmpeg has SVT-AV1.
    pub av1_software: bool,
    /// Whether ffmpeg has x264.
    pub h264_software: bool,
}

impl PhotoVideoEncoders {
    /// SVT-AV1 and x264 alone, as a server without working hardware has.
    pub fn software() -> Self {
        Self {
            av1_software: true,
            h264_software: true,
            ..Self::default()
        }
    }

    /// Whether this server can make copies with `encoding`.
    pub fn available(&self, encoding: PhotoVideoEncoding) -> bool {
        match encoding {
            PhotoVideoEncoding::Av1Hardware => self.av1_hardware.is_some(),
            PhotoVideoEncoding::Av1Software => self.av1_software,
            PhotoVideoEncoding::H264Hardware => self.h264_hardware.is_some(),
            PhotoVideoEncoding::H264Software => self.h264_software,
            PhotoVideoEncoding::Original => true,
        }
    }

    /// The hardware `encoding` runs on; `None` for the processor's.
    pub fn hardware(&self, encoding: PhotoVideoEncoding) -> Option<&str> {
        match encoding {
            PhotoVideoEncoding::Av1Hardware => self.av1_hardware.as_deref(),
            PhotoVideoEncoding::H264Hardware => self.h264_hardware.as_deref(),
            _ => None,
        }
    }

    /// The encodings `policy` allows that run here, in
    /// [`PhotoVideoEncoding::ALL`]'s order.
    pub fn offered(&self, policy: &PhotoVideoPolicy) -> Vec<PhotoVideoEncoding> {
        PhotoVideoEncoding::ALL
            .into_iter()
            .filter(|e| policy.allowed.contains(e) && self.available(*e))
            .collect()
    }

    /// What a library that hasn't chosen gets: the first offered, so SVT-AV1
    /// wherever it's allowed, and hardware AV1 where only that is. With
    /// nothing offered, videos keep their originals.
    pub fn recommended(&self, policy: &PhotoVideoPolicy) -> PhotoVideoEncoding {
        self.offered(policy)
            .first()
            .copied()
            .unwrap_or(PhotoVideoEncoding::Original)
    }

    /// What applies to a library that chose `chosen` at `effort`: its own
    /// encoding while it's offered, else the recommended one, and its effort
    /// no more than the policy's most.
    pub fn resolve(
        &self,
        policy: &PhotoVideoPolicy,
        chosen: Option<PhotoVideoEncoding>,
        effort: PhotoVideoEffort,
    ) -> (PhotoVideoEncoding, PhotoVideoEffort) {
        let offered = self.offered(policy);
        let encoding = chosen
            .filter(|e| offered.contains(e))
            .unwrap_or_else(|| self.recommended(policy));
        (encoding, effort.min(policy.max_effort))
    }
}

/// One way a library may make its video copies.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct PhotoVideoOption {
    pub encoding: PhotoVideoEncoding,
    /// The hardware it runs on (`Intel Quick Sync`); null on the processor.
    pub hardware: Option<String>,
}

/// What a library may choose for its video copies.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct PhotoVideoChoices {
    /// What it may choose from, best first; `ORIGINAL` among them only when
    /// the administrator allows it.
    pub offered: Vec<PhotoVideoOption>,
    /// What applies while it hasn't chosen.
    pub recommended: PhotoVideoEncoding,
    /// The most effort it may ask of the processor's encoders.
    pub max_effort: PhotoVideoEffort,
}

/// One encoding as an administrator sees it.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct PhotoVideoEncodingStatus {
    pub encoding: PhotoVideoEncoding,
    /// Whether libraries may choose it.
    pub allowed: bool,
    /// Whether this server can run it: hardware once it has encoded a frame
    /// at startup.
    pub available: bool,
    pub hardware: Option<String>,
}

/// The server-wide video policy, with what this server can run.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct PhotoVideoSettings {
    /// Every encoding, best first.
    pub encodings: Vec<PhotoVideoEncodingStatus>,
    pub max_effort: PhotoVideoEffort,
    /// What a library that hasn't chosen gets.
    pub recommended: PhotoVideoEncoding,
}

impl PhotoVideoEncoders {
    /// What a library may choose under `policy`.
    pub fn choices(&self, policy: &PhotoVideoPolicy) -> PhotoVideoChoices {
        PhotoVideoChoices {
            offered: self
                .offered(policy)
                .into_iter()
                .map(|encoding| PhotoVideoOption {
                    encoding,
                    hardware: self.hardware(encoding).map(str::to_string),
                })
                .collect(),
            recommended: self.recommended(policy),
            max_effort: policy.max_effort,
        }
    }

    /// `policy` as an administrator sees it here.
    pub fn settings(&self, policy: &PhotoVideoPolicy) -> PhotoVideoSettings {
        PhotoVideoSettings {
            encodings: PhotoVideoEncoding::ALL
                .into_iter()
                .map(|encoding| PhotoVideoEncodingStatus {
                    encoding,
                    allowed: policy.allowed.contains(&encoding),
                    available: self.available(encoding),
                    hardware: self.hardware(encoding).map(str::to_string),
                })
                .collect(),
            max_effort: policy.max_effort,
            recommended: self.recommended(policy),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoders(av1_hardware: bool) -> PhotoVideoEncoders {
        PhotoVideoEncoders {
            av1_hardware: av1_hardware.then(|| "Intel Quick Sync".into()),
            h264_hardware: Some("Intel Quick Sync".into()),
            av1_software: true,
            h264_software: true,
        }
    }

    #[test]
    fn svt_av1_is_recommended_and_hardware_av1_only_when_it_alone_is_allowed() {
        let policy = PhotoVideoPolicy::default();
        assert_eq!(
            encoders(true).recommended(&policy),
            PhotoVideoEncoding::Av1Software
        );
        let hardware_first = PhotoVideoPolicy {
            allowed: vec![
                PhotoVideoEncoding::Av1Hardware,
                PhotoVideoEncoding::H264Software,
            ],
            ..PhotoVideoPolicy::default()
        };
        assert_eq!(
            encoders(true).recommended(&hardware_first),
            PhotoVideoEncoding::Av1Hardware
        );
        assert_eq!(
            encoders(false).recommended(&hardware_first),
            PhotoVideoEncoding::H264Software
        );
    }

    #[test]
    fn a_choice_no_longer_offered_falls_back_and_effort_is_capped() {
        let policy = PhotoVideoPolicy {
            allowed: vec![
                PhotoVideoEncoding::H264Software,
                PhotoVideoEncoding::Original,
            ],
            max_effort: PhotoVideoEffort::Balanced,
        };
        assert_eq!(
            encoders(true).resolve(
                &policy,
                Some(PhotoVideoEncoding::Av1Software),
                PhotoVideoEffort::Thorough
            ),
            (PhotoVideoEncoding::H264Software, PhotoVideoEffort::Balanced)
        );
        assert_eq!(
            encoders(true).resolve(
                &policy,
                Some(PhotoVideoEncoding::Original),
                PhotoVideoEffort::Quick
            ),
            (PhotoVideoEncoding::Original, PhotoVideoEffort::Quick)
        );
    }

    #[test]
    fn hardware_allowed_but_absent_leaves_originals() {
        let policy = PhotoVideoPolicy {
            allowed: vec![PhotoVideoEncoding::Av1Hardware],
            max_effort: PhotoVideoEffort::Balanced,
        };
        assert_eq!(
            encoders(false).recommended(&policy),
            PhotoVideoEncoding::Original
        );
    }
}
