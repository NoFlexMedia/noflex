// SPDX-License-Identifier: AGPL-3.0-only

use std::{future::Future, sync::Arc};

use async_trait::async_trait;
use noflex_core::{MediaFileId, UserId, WorkId};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};
use wasmtime::component::{Accessor, HasSelf, Linker, Resource};
use wasmtime_wasi::WasiView as _;

use crate::{
    PluginCtx, PluginId,
    dispatch::{current_principal, has_capability},
};

/// Also the analysis bindings' `media-types`, so both share one set of types.
pub(crate) mod bindings {
    wasmtime::component::bindgen!({
        inline: "
            package noflex:host-media;

            world media {
                import noflex:plugin/host-media@0.1.0;
            }
        ",
        path: "../noflex-plugin-wit/wit",
        world: "noflex:host-media/media",
        imports: { default: trappable },
        with: { "noflex:plugin/host-media.media-reader": crate::media::ByteReader },
    });
}
use bindings::noflex::plugin::{host_media as wit, media_types};

/// Maximum bytes requested or returned by one import.
pub const MAX_READ_BYTES: u32 = 1024 * 1024;
const MAX_READERS: usize = 8;
const MAX_TRACK: u32 = 63;
const MAX_TIMESTAMP_MS: u64 = 24 * 60 * 60 * 1000;

/// Filesystem byte identity, not a content digest or grant of access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MediaRevision(pub [u8; 32]);

impl MediaRevision {
    fn parse(raw: &str) -> Result<Self, MediaError> {
        let mut bytes = [0; 32];
        hex::decode_to_slice(raw, &mut bytes).map_err(|_| MediaError::BadInput)?;
        Ok(Self(bytes))
    }
}

/// Failure classes that are safe to expose without filesystem diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaError {
    Denied,
    Stale,
    BadInput,
    Unavailable,
    /// An open range outlived its lease; reopen it to continue.
    Expired,
}

/// Container families reported by the scanner that the ABI names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    Matroska,
    IsoBmff,
    MpegTs,
    MpegPs,
    Avi,
    Ogg,
    Flac,
    Mp3,
    Wav,
    Aac,
    Asf,
    Jpeg,
    Png,
    Webp,
    Gif,
}

/// The kinds of streams described by the scanner summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Video,
    Audio,
    Subtitle,
}

/// A stream from the file itself, not a sidecar or downloaded subtitle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaStream {
    pub kind: StreamKind,
    pub index: Option<u32>,
    /// Ordinal for decode, relative to the stream kind.
    pub track: Option<u32>,
    /// A normalized codec name, never a file tag or other free text.
    pub codec: Option<&'static str>,
}

/// Scanner summary for a file whose recorded size and mtime still match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaInfo {
    pub revision: MediaRevision,
    pub size_bytes: u64,
    pub container: Option<Container>,
    pub duration_ms: Option<u64>,
    pub streams: Vec<MediaStream>,
}

/// Packed pixel encoding for a decoded frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Rgb24,
    Rgba,
    Gray8,
}

/// Exact output size and pixel encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageRequest {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
}

impl ImageRequest {
    /// The exact packed length, rejecting an empty picture, one past
    /// 1,048,576 pixels, or an edge past 4,096.
    pub fn output_len(self) -> Result<usize, MediaError> {
        let pixels = u64::from(self.width) * u64::from(self.height);
        if !(1..=1_048_576).contains(&pixels) || self.width > 4096 || self.height > 4096 {
            return Err(MediaError::BadInput);
        }
        let packed_bytes = match self.format {
            PixelFormat::Rgb24 => 3,
            PixelFormat::Rgba => 4,
            PixelFormat::Gray8 => 1,
        };
        Ok(pixels as usize * packed_bytes)
    }

    /// [`Self::output_len`] for a managed photo preview, which also has at
    /// most 1,024 pixels an edge.
    pub fn preview_len(self) -> Result<usize, MediaError> {
        if self.width > 1024 || self.height > 1024 {
            return Err(MediaError::BadInput);
        }
        self.output_len()
    }
}

/// Number and order of interleaved PCM channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelLayout {
    Mono,
    Stereo,
}

/// Little-endian PCM sample encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    S16Le,
    F32Le,
}

/// Interleaved little-endian PCM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub layout: ChannelLayout,
    pub sample: SampleFormat,
}

impl AudioFormat {
    /// Reject a sample rate outside 8,000 through 48,000 Hz.
    pub fn check(self) -> Result<Self, MediaError> {
        if (8000..=48000).contains(&self.sample_rate) {
            Ok(self)
        } else {
            Err(MediaError::BadInput)
        }
    }

    /// Bytes in one sample of every channel.
    pub fn frame_bytes(self) -> usize {
        let channels = match self.layout {
            ChannelLayout::Mono => 1,
            ChannelLayout::Stereo => 2,
        };
        let sample = match self.sample {
            SampleFormat::S16Le => 2,
            SampleFormat::F32Le => 4,
        };
        channels * sample
    }

    /// Frames from the start of the timeline to `ms`, rounded down. Reading
    /// `frames_at(end) - frames_at(start)` for each span keeps back-to-back
    /// spans exact at rates like 44.1 kHz, where a millisecond isn't a whole
    /// number of frames.
    pub fn frames_at(self, ms: u64) -> u64 {
        ms.saturating_mul(u64::from(self.sample_rate)) / 1000
    }
}

/// Bounded native media operation. Offsets are relative to the input timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transform {
    Video {
        timestamp_ms: u64,
        track: u32,
        image: ImageRequest,
    },
    Audio {
        start_ms: u64,
        duration_ms: u32,
        track: u32,
        format: AudioFormat,
    },
    Image(ImageRequest),
}

impl Transform {
    /// Validate the request and return the largest permitted packed output.
    pub fn output_limit(self) -> Result<usize, MediaError> {
        match self {
            Self::Video {
                timestamp_ms,
                track,
                image,
            } => {
                if timestamp_ms > MAX_TIMESTAMP_MS || track > MAX_TRACK {
                    return Err(MediaError::BadInput);
                }
                image.output_len()
            }
            Self::Image(image) => image.output_len(),
            Self::Audio {
                start_ms,
                duration_ms,
                track,
                format,
            } => {
                if start_ms > MAX_TIMESTAMP_MS
                    || !(1..=5000).contains(&duration_ms)
                    || track > MAX_TRACK
                {
                    return Err(MediaError::BadInput);
                }
                let frames = (u64::from(duration_ms) * u64::from(format.check()?.sample_rate))
                    .div_ceil(1000);
                Ok(frames as usize * format.frame_bytes())
            }
        }
    }
}

/// Allowlisted metadata from the bounded still-image header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageDetails {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub orientation: u8,
}

/// A confined, bounded byte range. Reads still require live access and freshness.
#[async_trait]
pub trait MediaReader: Send + Sync {
    /// Read from `offset` relative to the beginning of the range, short at EOF.
    async fn read(&self, offset: u64, length: u32) -> Result<Vec<u8>, MediaError>;
}

/// Server-side media boundary. `plugin` and `user` come from the host call,
/// not guest arguments. Implementations check the operator grant and live
/// user access before opening a source, and never return paths or raw errors.
#[async_trait]
pub trait MediaService: Send + Sync {
    /// The current scanner summary, or `Denied` if the source cannot be exposed.
    async fn info(
        &self,
        plugin: &PluginId,
        user: UserId,
        file: MediaFileId,
    ) -> Result<MediaInfo, MediaError>;

    /// A bounded slice. An offset at or beyond EOF returns an empty vector.
    async fn read_at(
        &self,
        plugin: &PluginId,
        user: UserId,
        file: MediaFileId,
        revision: MediaRevision,
        offset: u64,
        length: u32,
    ) -> Result<Vec<u8>, MediaError>;

    /// Open a descriptor-backed byte range with subsequent authorization checks.
    async fn open_range(
        &self,
        plugin: &PluginId,
        user: UserId,
        file: MediaFileId,
        revision: MediaRevision,
        offset: u64,
        length: Option<u64>,
    ) -> Result<Arc<dyn MediaReader>, MediaError>;

    /// Apply a bounded decode to the authorized byte revision.
    async fn transform(
        &self,
        plugin: &PluginId,
        user: UserId,
        file: MediaFileId,
        revision: MediaRevision,
        request: Transform,
    ) -> Result<Vec<u8>, MediaError>;

    /// Read only the allowlisted still metadata from the authorized revision.
    async fn image_metadata(
        &self,
        plugin: &PluginId,
        user: UserId,
        file: MediaFileId,
        revision: MediaRevision,
    ) -> Result<ImageDetails, MediaError>;

    /// Decode only a managed still's current safe preview for its granted owner.
    async fn photo_preview(
        &self,
        plugin: &PluginId,
        owner: UserId,
        work: WorkId,
        request: ImageRequest,
    ) -> Result<Vec<u8>, MediaError>;
}

/// Media access for one loaded generation, shared across instance recycling.
#[derive(Clone)]
pub(crate) struct MediaAccess {
    service: Arc<dyn MediaService>,
    live: crate::activation::Activation,
    readers: Arc<Semaphore>,
    /// The service checks the grant in force; this keeps one made after a
    /// call began from reaching it.
    grants: Arc<crate::PluginGrants>,
}

impl MediaAccess {
    /// A fresh generation's access to the server service.
    pub(crate) fn new(
        service: Arc<dyn MediaService>,
        live: crate::activation::Activation,
        grants: Arc<crate::PluginGrants>,
    ) -> Self {
        Self {
            service,
            live,
            readers: Arc::new(Semaphore::new(MAX_READERS)),
            grants,
        }
    }

    /// Refuse a call begun before `plugin` was last granted more of `kind`.
    fn granted_before(
        &self,
        plugin: &PluginId,
        kind: crate::grants::GrantKind,
        started: Option<std::time::Instant>,
    ) -> Result<(), MediaError> {
        let started = started.ok_or(MediaError::Denied)?;
        if self
            .grants
            .current()
            .unchanged_since(&plugin.0, kind, started)
        {
            Ok(())
        } else {
            Err(MediaError::Denied)
        }
    }

    fn check(&self) -> Result<(), MediaError> {
        if self.live.is_live() {
            Ok(())
        } else {
            Err(MediaError::Denied)
        }
    }

    async fn while_live<T>(
        &self,
        operation: impl Future<Output = Result<T, MediaError>>,
    ) -> Result<T, MediaError> {
        let mut live = self.live.subscribe();
        tokio::select! {
            biased;
            _ = live.wait_for(|live| !*live) => Err(MediaError::Denied),
            result = operation => {
                self.check()?;
                result
            }
        }
    }
}

/// Register only `host-media`; guests need not import it in their main world.
pub(crate) fn add_to_linker(linker: &mut Linker<PluginCtx>) -> wasmtime::Result<()> {
    wit::add_to_linker::<_, HasSelf<PluginCtx>>(linker, |ctx| ctx)
}

struct Call {
    plugin: PluginId,
    user: Option<UserId>,
    started: Option<std::time::Instant>,
    declared: bool,
    media: Option<MediaAccess>,
}

impl Call {
    fn from_store(accessor: &Accessor<PluginCtx, HasSelf<PluginCtx>>) -> Self {
        accessor.with(|mut access| {
            let user = current_principal(&mut access);
            let ctx = access.get();
            Self {
                plugin: ctx.plugin_id.clone(),
                user,
                started: ctx.calls.started(),
                declared: has_capability(&ctx.declared_capabilities, "media.read"),
                media: ctx.media.clone(),
            }
        })
    }

    fn authorize(&self) -> Result<(UserId, &MediaAccess), MediaError> {
        let user = self
            .user
            .filter(|_| self.declared)
            .ok_or(MediaError::Denied)?;
        let media = self.media.as_ref().ok_or(MediaError::Unavailable)?;
        media.check()?;
        media.granted_before(
            &self.plugin,
            crate::grants::GrantKind::MediaRead,
            self.started,
        )?;
        Ok((user, media))
    }

    async fn info(&self, file: Result<MediaFileId, MediaError>) -> Result<MediaInfo, MediaError> {
        let (user, media) = self.authorize()?;
        media
            .while_live(media.service.info(&self.plugin, user, file?))
            .await
    }

    async fn read_at(
        &self,
        file: Result<MediaFileId, MediaError>,
        revision: &str,
        offset: u64,
        length: u32,
    ) -> Result<Vec<u8>, MediaError> {
        let (user, media) = self.authorize()?;
        if length > MAX_READ_BYTES {
            return Err(MediaError::BadInput);
        }
        let result = media
            .while_live(media.service.read_at(
                &self.plugin,
                user,
                file?,
                MediaRevision::parse(revision)?,
                offset,
                length,
            ))
            .await;
        result.and_then(|bytes| {
            if bytes.len() <= length as usize {
                Ok(bytes)
            } else {
                Err(MediaError::Unavailable)
            }
        })
    }

    async fn transform(
        &self,
        file: Result<MediaFileId, MediaError>,
        revision: &str,
        request: Transform,
    ) -> Result<Vec<u8>, MediaError> {
        let (user, media) = self.authorize()?;
        let limit = request.output_limit()?;
        let bytes = media
            .while_live(media.service.transform(
                &self.plugin,
                user,
                file?,
                MediaRevision::parse(revision)?,
                request,
            ))
            .await?;
        if bytes.len() > limit {
            return Err(MediaError::Unavailable);
        }
        Ok(bytes)
    }

    fn audit(&self, op: &str, file: Option<MediaFileId>, outcome: Result<usize, MediaError>) {
        tracing::info!(
            target: crate::audit::TARGET,
            event = "media_read",
            plugin = %self.plugin,
            user = ?self.user,
            file = ?file,
            op,
            outcome = ?outcome,
        );
    }
}

/// Host state carried by the component's byte-reader resource.
#[doc(hidden)]
#[derive(Clone)]
pub struct ByteReader {
    file: MediaFileId,
    user: UserId,
    reader: Arc<dyn MediaReader>,
    cursor: Arc<Mutex<u64>>,
    _permit: Arc<OwnedSemaphorePermit>,
}

impl ByteReader {
    async fn read(
        &self,
        call: &Call,
        length: u32,
        offset: Option<u64>,
    ) -> Result<Vec<u8>, MediaError> {
        let (user, media) = call.authorize()?;
        if user != self.user {
            return Err(MediaError::Denied);
        }
        if length > MAX_READ_BYTES {
            return Err(MediaError::BadInput);
        }
        let mut cursor = self
            .cursor
            .try_lock()
            .map_err(|_| MediaError::Unavailable)?;
        let offset = offset.unwrap_or(*cursor);
        let bytes = media.while_live(self.reader.read(offset, length)).await?;
        if bytes.len() > length as usize {
            return Err(MediaError::Unavailable);
        }
        *cursor = offset.saturating_add(bytes.len() as u64);
        Ok(bytes)
    }
}

impl wit::HostMediaReader for PluginCtx {
    fn drop(&mut self, reader: Resource<ByteReader>) -> wasmtime::Result<()> {
        self.ctx().table.delete(reader)?;
        Ok(())
    }
}

impl wit::HostMediaReaderWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn read(
        accessor: &Accessor<PluginCtx, Self>,
        reader: Resource<ByteReader>,
        length: u32,
        offset: Option<u64>,
    ) -> wasmtime::Result<Result<Vec<u8>, wit::MediaError>> {
        let call = Call::from_store(accessor);
        let reader = accessor.with(|mut access| access.get().ctx().table.get(&reader).cloned())?;
        let result = reader.read(&call, length, offset).await;
        call.audit(
            "read",
            Some(reader.file),
            result.as_ref().map(Vec::len).map_err(|e| *e),
        );
        Ok(result.map_err(Into::into))
    }
}

impl wit::Host for PluginCtx {}

impl wit::HostWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn info(
        accessor: &Accessor<PluginCtx, Self>,
        file: String,
    ) -> wasmtime::Result<Result<wit::MediaInfo, wit::MediaError>> {
        let call = Call::from_store(accessor);
        let id = parse_id(&file);
        let result = call.info(id).await;
        call.audit("info", id.ok(), result.as_ref().map(|_| 0).map_err(|e| *e));
        Ok(result.map(Into::into).map_err(Into::into))
    }

    async fn read_at(
        accessor: &Accessor<PluginCtx, Self>,
        file: String,
        revision: String,
        offset: u64,
        length: u32,
    ) -> wasmtime::Result<Result<Vec<u8>, wit::MediaError>> {
        let call = Call::from_store(accessor);
        let id = parse_id(&file);
        let result = call.read_at(id, &revision, offset, length).await;
        call.audit(
            "read-at",
            id.ok(),
            result.as_ref().map(Vec::len).map_err(|e| *e),
        );
        Ok(result.map_err(Into::into))
    }

    async fn open_range(
        accessor: &Accessor<PluginCtx, Self>,
        file: String,
        revision: String,
        offset: u64,
        length: Option<u64>,
    ) -> wasmtime::Result<Result<Resource<ByteReader>, wit::MediaError>> {
        let call = Call::from_store(accessor);
        let id = parse_id(&file);
        let result = async {
            let (user, media) = call.authorize()?;
            let file = id?;
            let revision = MediaRevision::parse(&revision)?;
            let permit = media
                .readers
                .clone()
                .try_acquire_owned()
                .map_err(|_| MediaError::Unavailable)?;
            let reader = media
                .while_live(media.service.open_range(
                    &call.plugin,
                    user,
                    file,
                    revision,
                    offset,
                    length,
                ))
                .await?;
            Ok::<_, MediaError>(ByteReader {
                file,
                user,
                reader,
                cursor: Default::default(),
                _permit: Arc::new(permit),
            })
        }
        .await;
        call.audit(
            "open-range",
            id.ok(),
            result.as_ref().map(|_| 0).map_err(|e| *e),
        );
        match result {
            Ok(reader) => {
                Ok(Ok(accessor.with(|mut access| {
                    access.get().ctx().table.push(reader)
                })?))
            }
            Err(error) => Ok(Err(error.into())),
        }
    }

    async fn video_frame(
        accessor: &Accessor<PluginCtx, Self>,
        file: String,
        revision: String,
        request: wit::FrameRequest,
    ) -> wasmtime::Result<Result<Vec<u8>, wit::MediaError>> {
        Ok(run_transform(
            accessor,
            &file,
            &revision,
            "video-frame",
            Transform::Video {
                timestamp_ms: request.timestamp_ms,
                track: request.track,
                image: request.image.into(),
            },
        )
        .await)
    }

    async fn audio_range(
        accessor: &Accessor<PluginCtx, Self>,
        file: String,
        revision: String,
        request: wit::AudioRequest,
    ) -> wasmtime::Result<Result<Vec<u8>, wit::MediaError>> {
        Ok(run_transform(
            accessor,
            &file,
            &revision,
            "audio-range",
            Transform::Audio {
                start_ms: request.start_ms,
                duration_ms: request.duration_ms,
                track: request.track,
                format: request.format.into(),
            },
        )
        .await)
    }

    async fn image_pixels(
        accessor: &Accessor<PluginCtx, Self>,
        file: String,
        revision: String,
        request: wit::ImageRequest,
    ) -> wasmtime::Result<Result<Vec<u8>, wit::MediaError>> {
        Ok(run_transform(
            accessor,
            &file,
            &revision,
            "image-pixels",
            Transform::Image(request.into()),
        )
        .await)
    }

    async fn image_metadata(
        accessor: &Accessor<PluginCtx, Self>,
        file: String,
        revision: String,
    ) -> wasmtime::Result<Result<wit::ImageDetails, wit::MediaError>> {
        let call = Call::from_store(accessor);
        let id = parse_id(&file);
        let result = async {
            let (user, media) = call.authorize()?;
            media
                .while_live(media.service.image_metadata(
                    &call.plugin,
                    user,
                    id?,
                    MediaRevision::parse(&revision)?,
                ))
                .await
        }
        .await;
        call.audit(
            "image-metadata",
            id.ok(),
            result.as_ref().map(|_| 0).map_err(|e| *e),
        );
        Ok(result
            .map(|details| wit::ImageDetails {
                width: details.width,
                height: details.height,
                orientation: details.orientation,
            })
            .map_err(Into::into))
    }

    async fn photo_preview(
        accessor: &Accessor<PluginCtx, Self>,
        work: String,
        request: wit::ImageRequest,
    ) -> wasmtime::Result<Result<Vec<u8>, wit::MediaError>> {
        let (plugin, caller, started, declared, media) = accessor.with(|mut access| {
            let ctx = access.get();
            (
                ctx.plugin_id.clone(),
                ctx.calls.authenticated_route(),
                ctx.calls.started(),
                has_capability(&ctx.declared_capabilities, "photos.preview"),
                ctx.media.clone(),
            )
        });
        let user = caller.as_ref().and_then(|caller| caller.user());
        let result = async {
            let owner = user.filter(|_| declared).ok_or(MediaError::Denied)?;
            let media = media.ok_or(MediaError::Unavailable)?;
            media.check()?;
            media.granted_before(&plugin, crate::grants::GrantKind::PhotoPreviews, started)?;
            if work.len() != 36 {
                return Err(MediaError::BadInput);
            }
            let work = work
                .parse::<uuid::Uuid>()
                .map(WorkId::from_uuid)
                .map_err(|_| MediaError::BadInput)?;
            let request = ImageRequest::from(request);
            let len = request.preview_len()?;
            let pixels = media
                .while_live(media.service.photo_preview(&plugin, owner, work, request))
                .await;
            if caller.as_ref().and_then(|caller| caller.user()) != Some(owner) {
                return Err(MediaError::Denied);
            }
            let pixels = pixels?;
            if pixels.len() != len {
                return Err(MediaError::Unavailable);
            }
            Ok(pixels)
        }
        .await;
        tracing::info!(
            target: crate::audit::TARGET,
            event = "photos_preview",
            plugin = %plugin,
            user = ?user,
            outcome = ?result.as_ref().map(Vec::len),
        );
        Ok(result.map_err(Into::into))
    }
}

async fn run_transform(
    accessor: &Accessor<PluginCtx>,
    file: &str,
    revision: &str,
    op: &str,
    request: Transform,
) -> Result<Vec<u8>, wit::MediaError> {
    let call = Call::from_store(accessor);
    let id = parse_id(file);
    let result = call.transform(id, revision, request).await;
    call.audit(op, id.ok(), result.as_ref().map(Vec::len).map_err(|e| *e));
    result.map_err(Into::into)
}

impl From<media_types::ImageRequest> for ImageRequest {
    fn from(request: media_types::ImageRequest) -> Self {
        Self {
            width: request.width,
            height: request.height,
            format: match request.format {
                media_types::PixelFormat::Rgb24 => PixelFormat::Rgb24,
                media_types::PixelFormat::Rgba => PixelFormat::Rgba,
                media_types::PixelFormat::Gray8 => PixelFormat::Gray8,
            },
        }
    }
}

impl From<media_types::AudioFormat> for AudioFormat {
    fn from(format: media_types::AudioFormat) -> Self {
        Self {
            sample_rate: format.sample_rate,
            layout: match format.layout {
                media_types::ChannelLayout::Mono => ChannelLayout::Mono,
                media_types::ChannelLayout::Stereo => ChannelLayout::Stereo,
            },
            sample: match format.sample {
                media_types::SampleFormat::S16Le => SampleFormat::S16Le,
                media_types::SampleFormat::F32Le => SampleFormat::F32Le,
            },
        }
    }
}

fn parse_id(raw: &str) -> Result<MediaFileId, MediaError> {
    if raw.len() != 36 {
        return Err(MediaError::BadInput);
    }
    raw.parse::<uuid::Uuid>()
        .map(MediaFileId::from_uuid)
        .map_err(|_| MediaError::BadInput)
}

impl From<MediaError> for wit::MediaError {
    fn from(error: MediaError) -> Self {
        match error {
            MediaError::Denied => Self::Denied,
            MediaError::Stale => Self::Stale,
            MediaError::BadInput => Self::BadInput,
            MediaError::Unavailable => Self::Unavailable,
            MediaError::Expired => Self::Expired,
        }
    }
}

impl From<MediaInfo> for wit::MediaInfo {
    fn from(info: MediaInfo) -> Self {
        Self {
            revision: hex::encode(info.revision.0),
            size_bytes: info.size_bytes,
            duration_ms: info.duration_ms,
            container: info.container.map(|container| match container {
                Container::Matroska => wit::Container::Matroska,
                Container::IsoBmff => wit::Container::IsoBmff,
                Container::MpegTs => wit::Container::MpegTs,
                Container::MpegPs => wit::Container::MpegPs,
                Container::Avi => wit::Container::Avi,
                Container::Ogg => wit::Container::Ogg,
                Container::Flac => wit::Container::Flac,
                Container::Mp3 => wit::Container::Mp3,
                Container::Wav => wit::Container::Wav,
                Container::Aac => wit::Container::Aac,
                Container::Asf => wit::Container::Asf,
                Container::Jpeg => wit::Container::Jpeg,
                Container::Png => wit::Container::Png,
                Container::Webp => wit::Container::Webp,
                Container::Gif => wit::Container::Gif,
            }),
            streams: info
                .streams
                .into_iter()
                .map(|stream| wit::MediaStream {
                    kind: match stream.kind {
                        StreamKind::Video => wit::StreamKind::Video,
                        StreamKind::Audio => wit::StreamKind::Audio,
                        StreamKind::Subtitle => wit::StreamKind::Subtitle,
                    },
                    index: stream.index,
                    track: stream.track,
                    codec: stream.codec.map(str::to_owned),
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REVISION: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    struct Reader {
        started: tokio::sync::Notify,
        finish: tokio::sync::Notify,
    }

    #[async_trait]
    impl MediaService for Reader {
        async fn info(
            &self,
            _: &PluginId,
            _: UserId,
            _: MediaFileId,
        ) -> Result<MediaInfo, MediaError> {
            panic!("unauthorized info reached the server")
        }

        async fn read_at(
            &self,
            _: &PluginId,
            _: UserId,
            _: MediaFileId,
            _: MediaRevision,
            _: u64,
            _: u32,
        ) -> Result<Vec<u8>, MediaError> {
            self.started.notify_one();
            self.finish.notified().await;
            Ok(vec![1])
        }

        async fn open_range(
            &self,
            _: &PluginId,
            _: UserId,
            _: MediaFileId,
            _: MediaRevision,
            _: u64,
            _: Option<u64>,
        ) -> Result<Arc<dyn MediaReader>, MediaError> {
            panic!("unexpected open")
        }

        async fn transform(
            &self,
            _: &PluginId,
            _: UserId,
            _: MediaFileId,
            _: MediaRevision,
            _: Transform,
        ) -> Result<Vec<u8>, MediaError> {
            panic!("unexpected transform")
        }

        async fn image_metadata(
            &self,
            _: &PluginId,
            _: UserId,
            _: MediaFileId,
            _: MediaRevision,
        ) -> Result<ImageDetails, MediaError> {
            panic!("unexpected metadata read")
        }

        async fn photo_preview(
            &self,
            _: &PluginId,
            _: UserId,
            _: WorkId,
            _: ImageRequest,
        ) -> Result<Vec<u8>, MediaError> {
            panic!("unexpected photo preview")
        }
    }

    #[tokio::test]
    async fn media_requires_bound_principal_and_live_declared_capability() {
        let reader = Arc::new(Reader {
            started: Default::default(),
            finish: Default::default(),
        });
        let live = crate::activation::Activation::default();
        let grants = Arc::new(crate::PluginGrants::default());
        let media = MediaAccess::new(reader.clone(), live.clone(), grants.clone());
        let mut call = Call {
            plugin: PluginId("reader".into()),
            user: None,
            started: Some(std::time::Instant::now()),
            declared: true,
            media: Some(media.clone()),
        };
        let id = Ok(MediaFileId::new());
        assert_eq!(call.info(id).await, Err(MediaError::Denied));
        call.user = Some(UserId::new());
        call.declared = false;
        assert_eq!(call.info(id).await, Err(MediaError::Denied));
        call.declared = true;
        assert_eq!(
            call.read_at(id, REVISION, 0, MAX_READ_BYTES + 1).await,
            Err(MediaError::BadInput)
        );
        grants
            .set(
                "reader",
                crate::PluginGrant::MediaRead {
                    libraries: vec![noflex_core::LibraryId::new()],
                },
            )
            .await
            .expect("grant");
        assert_eq!(
            call.read_at(id, REVISION, 0, 1).await,
            Err(MediaError::Denied),
            "a grant made after the call began doesn't reach it"
        );
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        call.started = Some(std::time::Instant::now());

        let result = tokio::spawn(async move { call.read_at(id, REVISION, 0, 1).await });
        reader.started.notified().await;
        live.retire();
        reader.finish.notify_one();
        assert_eq!(result.await.unwrap(), Err(MediaError::Denied));
    }
}
