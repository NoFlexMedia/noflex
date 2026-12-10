// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::HashMap,
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use noflex_core::{AudioCodec, LibraryId, MediaFileId, UserId, VideoCodec, WorkId, WorkKind};
use noflex_plugin_host::{
    PluginGrants, PluginId, PressureHandle, PressureLevel,
    analysis::AudioSpan,
    media::{
        Container, ImageDetails, ImageRequest, MAX_READ_BYTES, MediaError, MediaInfo, MediaReader,
        MediaRevision, MediaService, MediaStream, StreamKind, Transform,
    },
};
use noflex_storage::{
    FileForm, Storage,
    domain::{Library, LibraryKind, MediaFile},
    plugin_analysis::AnalysisJobId,
};
use noflex_transcoder::{ProbeReport, map_audio_codec};
use serde::Deserialize as _;
use time::OffsetDateTime;
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    task::JoinHandle,
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use crate::file_serve::open_from_roots;

#[cfg(any(unix, windows))]
mod decode;
#[cfg(any(unix, windows))]
mod sessions;

const MEDIA_OPERATIONS: usize = 8;
/// What one caller (a plugin, or analysis as a whole) may hold of
/// [`MEDIA_OPERATIONS`], so a busy plugin can't starve the rest.
const CALLER_OPERATIONS: usize = MEDIA_OPERATIONS / 2;
const OPEN_RANGES: usize = 32;
const RANGE_TTL: Duration = Duration::from_secs(120);
const MAX_STREAMS: usize = 64;
const METADATA_HEAD_BYTES: u32 = 256 * 1024;

#[derive(Clone, PartialEq, Eq)]
struct Authority {
    principal: Principal,
    file: MediaFileId,
}

#[derive(Clone, PartialEq, Eq)]
enum Principal {
    Plugin(PluginId, UserId),
    Analysis(LibraryId, Option<UserId>),
}

impl Principal {
    /// Whose share of the operation slots a call takes.
    fn caller(&self) -> &str {
        match self {
            Self::Plugin(plugin, _) => &plugin.0,
            Self::Analysis(..) => "",
        }
    }
}

/// A held operation slot, counted against its caller's share until dropped.
struct Slot {
    _permit: OwnedSemaphorePermit,
    caller: String,
    held: Arc<Mutex<HashMap<String, usize>>>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut held = self.held.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(count) = held.get_mut(&self.caller) {
            *count -= 1;
            if *count == 0 {
                held.remove(&self.caller);
            }
        }
    }
}

/// `host-media` backed by the server's live ACLs and confined library opens.
#[derive(Clone)]
pub struct ServerPluginMedia {
    storage: Arc<dyn Storage>,
    grants: Arc<PluginGrants>,
    #[cfg(any(unix, windows))]
    photos: Option<crate::photos::plugin_preview::PluginPreviews>,
    slots: Arc<Semaphore>,
    held: Arc<Mutex<HashMap<String, usize>>>,
    ranges: Arc<Semaphore>,
    pressure: PressureHandle,
    #[cfg(any(unix, windows))]
    decoder: Arc<decode::Decoder>,
}

impl ServerPluginMedia {
    /// Checks the grants in force at each use, not the settings sent to guests.
    pub fn new(
        storage: Arc<dyn Storage>,
        grants: Arc<PluginGrants>,
        ffmpeg: PathBuf,
        pressure: PressureHandle,
    ) -> Self {
        #[cfg(not(any(unix, windows)))]
        let _ = ffmpeg;
        Self {
            storage,
            grants,
            #[cfg(any(unix, windows))]
            photos: None,
            slots: Arc::new(Semaphore::new(MEDIA_OPERATIONS)),
            held: Arc::default(),
            ranges: Arc::new(Semaphore::new(OPEN_RANGES)),
            pressure,
            #[cfg(any(unix, windows))]
            decoder: Arc::new(decode::Decoder::new(ffmpeg)),
        }
    }

    /// Serve managed previews to the owners each plugin is granted, a grant
    /// apart from media reads.
    pub fn with_photo_previews(self, ingest: Arc<crate::photos::Ingest>) -> Self {
        #[cfg(any(unix, windows))]
        return Self {
            photos: Some(crate::photos::plugin_preview::PluginPreviews::new(
                ingest,
                self.grants.clone(),
                self.pressure.clone(),
            )),
            ..self
        };
        #[cfg(not(any(unix, windows)))]
        {
            let _ = ingest;
            self
        }
    }

    /// The library the principal may read in, and the user whose access it
    /// rides on.
    fn scope(&self, access: &Authority) -> Result<(Vec<LibraryId>, Option<UserId>), MediaError> {
        Ok(match &access.principal {
            Principal::Plugin(plugin, user) => {
                let libraries = self.grants.current().media_libraries(&plugin.0).to_vec();
                if libraries.is_empty() {
                    return Err(MediaError::Denied);
                }
                (libraries, Some(*user))
            }
            Principal::Analysis(library, user) => (vec![*library], *user),
        })
    }

    /// Whether a plugin's grant still covers `source`'s library, checked on
    /// every read of an open range so a revocation stops the next one.
    /// Analysis (no caller) is checked by its own service.
    fn still_granted(&self, source: &Source) -> Result<(), MediaError> {
        if source.caller.is_empty()
            || self
                .grants
                .current()
                .media_libraries(&source.caller)
                .contains(&source.library.id)
        {
            Ok(())
        } else {
            Err(MediaError::Denied)
        }
    }

    /// Whether the principal's user can still see `work`; checked on every
    /// read of an open range.
    async fn authorize(&self, user: Option<UserId>, work: WorkId) -> Result<(), MediaError> {
        let Some(user) = user else {
            return Ok(());
        };
        let visible = self
            .storage
            .accessible_work_ids(user, &[work])
            .await
            .map_err(|_| MediaError::Unavailable)?;
        if visible.contains(&work) {
            Ok(())
        } else {
            Err(MediaError::Denied)
        }
    }

    async fn resolve(&self, access: &Authority) -> Result<Source, MediaError> {
        let (allowed, user) = self.scope(access)?;
        let unavailable = |_| MediaError::Unavailable;
        let media = self
            .storage
            .media_file_by_id(access.file)
            .await
            .map_err(unavailable)?
            .ok_or(MediaError::Denied)?;
        let work = self
            .storage
            .work_for_edition(media.edition_id)
            .await
            .map_err(unavailable)?
            .ok_or(MediaError::Denied)?;
        if !allowed.contains(&work.library_id)
            || work.kind == WorkKind::Photo
            || FileForm::of(&media.path) != FileForm::Plain
        {
            return Err(MediaError::Denied);
        }
        self.authorize(user, work.id).await?;
        let library = self
            .storage
            .get_library(work.library_id)
            .await
            .map_err(unavailable)?
            .ok_or(MediaError::Denied)?;
        // A Photos library's files are its owner's alone, whatever a grant says.
        if library.kind == LibraryKind::Photos
            || self
                .storage
                .get_photo_library(library.id)
                .await
                .map_err(unavailable)?
                .is_some()
        {
            return Err(MediaError::Denied);
        }
        Ok(Source {
            caller: access.principal.caller().to_owned(),
            work: work.id,
            user,
            library,
            media,
        })
    }

    fn access(plugin: &PluginId, user: UserId, file: MediaFileId) -> Authority {
        Authority {
            principal: Principal::Plugin(plugin.clone(), user),
            file,
        }
    }

    fn slot(&self, caller: &str) -> Result<Slot, MediaError> {
        let mut held = self.held.lock().unwrap_or_else(|p| p.into_inner());
        let count = held.entry(caller.to_owned()).or_default();
        if *count >= CALLER_OPERATIONS {
            return Err(MediaError::Unavailable);
        }
        let permit = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| MediaError::Unavailable)?;
        *count += 1;
        Ok(Slot {
            _permit: permit,
            caller: caller.to_owned(),
            held: self.held.clone(),
        })
    }

    async fn with_source<T, F, Fut>(
        &self,
        access: Authority,
        revision: Option<MediaRevision>,
        operation: F,
    ) -> Result<T, MediaError>
    where
        T: Send + 'static,
        F: FnOnce(Arc<Source>, Arc<Descriptor>, CancellationToken) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, MediaError>> + Send + 'static,
    {
        if let Principal::Plugin(plugin, _) = &access.principal
            && self.grants.current().media_libraries(&plugin.0).is_empty()
        {
            return Err(MediaError::Denied);
        }
        if !cfg!(any(unix, windows)) {
            return Err(MediaError::Unavailable);
        }
        let permit = self.slot(access.principal.caller())?;
        let service = self.clone();
        let cancel = CancellationToken::new();
        let _cancel = cancel.clone().drop_guard();
        // Leave the permit with blocking I/O; cancellation still stops decode.
        tokio::spawn(async move {
            let _permit = permit;
            let source = Arc::new(service.resolve(&access).await?);
            if cancel.is_cancelled() {
                return Err(MediaError::Unavailable);
            }
            let opened = Arc::new(source.open(revision).await?);
            if cancel.is_cancelled() {
                return Err(MediaError::Unavailable);
            }
            operation(source, opened, cancel).await
        })
        .await
        .map_err(|_| MediaError::Unavailable)?
    }
}

struct Source {
    caller: String,
    work: WorkId,
    user: Option<UserId>,
    library: Library,
    media: MediaFile,
}

impl Source {
    async fn open(&self, expected: Option<MediaRevision>) -> Result<Descriptor, MediaError> {
        let file = open_from_roots(&self.library.paths, Path::new(&self.media.path))
            .await
            .map_err(|_| MediaError::Denied)?;
        if !matches_scan(file.metadata(), &self.media) {
            return Err(if expected.is_some() {
                MediaError::Stale
            } else {
                MediaError::Denied
            });
        }
        let size = file.metadata().len();
        let identity = revision(self.media.id, file.metadata())?;
        let file = Arc::new(file.into_file().into_std().await);
        if expected.is_some_and(|expected| expected != identity) {
            return Err(MediaError::Stale);
        }
        Ok(Descriptor {
            id: self.media.id,
            revision: identity,
            size,
            file,
        })
    }
}

fn matches_scan(stat: &std::fs::Metadata, media: &MediaFile) -> bool {
    stat.len() == media.size_bytes
        && stat
            .modified()
            .is_ok_and(|mtime| OffsetDateTime::from(mtime) == media.mtime)
}

#[cfg(unix)]
fn revision(id: MediaFileId, stat: &std::fs::Metadata) -> Result<MediaRevision, MediaError> {
    use std::os::unix::fs::MetadataExt as _;

    use sha2::{Digest, Sha256};

    let mut hash = Sha256::new();
    hash.update(b"noflex media revision 1\0");
    hash.update(id.into_uuid().as_bytes());
    for value in [stat.dev(), stat.ino(), stat.len()] {
        hash.update(value.to_le_bytes());
    }
    for value in [
        stat.mtime(),
        stat.mtime_nsec(),
        stat.ctime(),
        stat.ctime_nsec(),
    ] {
        hash.update(value.to_le_bytes());
    }
    Ok(MediaRevision(hash.finalize().into()))
}

#[cfg(windows)]
fn revision(id: MediaFileId, stat: &std::fs::Metadata) -> Result<MediaRevision, MediaError> {
    use std::os::windows::fs::MetadataExt as _;

    use sha2::{Digest, Sha256};

    let mut hash = Sha256::new();
    hash.update(b"noflex media revision 1\0");
    hash.update(id.into_uuid().as_bytes());
    for value in [
        stat.file_size(),
        stat.creation_time(),
        stat.last_write_time(),
    ] {
        hash.update(value.to_le_bytes());
    }
    Ok(MediaRevision(hash.finalize().into()))
}

#[cfg(not(any(unix, windows)))]
fn revision(_: MediaFileId, _: &std::fs::Metadata) -> Result<MediaRevision, MediaError> {
    Err(MediaError::Unavailable)
}

struct Descriptor {
    id: MediaFileId,
    revision: MediaRevision,
    size: u64,
    file: Arc<std::fs::File>,
}

impl Descriptor {
    async fn read(&self, offset: u64, length: u32) -> Result<Vec<u8>, MediaError> {
        let size = self.size.saturating_sub(offset).min(u64::from(length)) as usize;
        if size == 0 {
            return Ok(Vec::new());
        }
        let file = self.file.clone();
        let id = self.id;
        let expected = self.revision;
        tokio::task::spawn_blocking(move || {
            #[cfg(unix)]
            {
                use std::os::unix::fs::FileExt as _;

                let mut bytes = vec![0; size];
                file.read_exact_at(&mut bytes, offset)
                    .map_err(|_| MediaError::Stale)?;
                let stat = file.metadata().map_err(|_| MediaError::Stale)?;
                if revision(id, &stat)? != expected {
                    return Err(MediaError::Stale);
                }
                Ok(bytes)
            }
            #[cfg(windows)]
            {
                use std::{io::ErrorKind, os::windows::fs::FileExt as _};

                let mut bytes = vec![0; size];
                let mut read = 0;
                while read < size {
                    match file.seek_read(&mut bytes[read..], offset + read as u64) {
                        Ok(0) => return Err(MediaError::Stale),
                        Ok(n) => read += n,
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(_) => return Err(MediaError::Stale),
                    }
                }
                let stat = file.metadata().map_err(|_| MediaError::Stale)?;
                if revision(id, &stat)? != expected {
                    return Err(MediaError::Stale);
                }
                Ok(bytes)
            }
            #[cfg(not(any(unix, windows)))]
            {
                let _ = (file, id, expected);
                Err(MediaError::Unavailable)
            }
        })
        .await
        .map_err(|_| MediaError::Unavailable)?
    }
}

struct RangeStore {
    descriptor: Arc<Descriptor>,
    _permit: OwnedSemaphorePermit,
}

struct RangeLease {
    store: Arc<Mutex<Option<Arc<RangeStore>>>>,
    expires: Instant,
    timer: JoinHandle<()>,
}

impl RangeLease {
    fn new(descriptor: Arc<Descriptor>, permit: OwnedSemaphorePermit, expires: Instant) -> Self {
        let store = Arc::new(Mutex::new(Some(Arc::new(RangeStore {
            descriptor,
            _permit: permit,
        }))));
        let state = Arc::downgrade(&store);
        let timer = tokio::spawn(async move {
            tokio::time::sleep_until(expires).await;
            if let Some(state) = state.upgrade()
                && let Ok(mut store) = state.lock()
            {
                drop(store.take());
            }
        });
        Self {
            store,
            expires,
            timer,
        }
    }

    fn get(&self) -> Result<Arc<RangeStore>, MediaError> {
        if Instant::now() >= self.expires {
            return Err(MediaError::Expired);
        }
        self.store
            .lock()
            .ok()
            .and_then(|store| store.as_ref().cloned())
            .ok_or(MediaError::Expired)
    }
}

impl Drop for RangeLease {
    fn drop(&mut self) {
        self.timer.abort();
    }
}

struct OpenRange {
    service: ServerPluginMedia,
    source: Arc<Source>,
    lease: RangeLease,
    start: u64,
    length: u64,
}

#[async_trait]
impl MediaReader for OpenRange {
    async fn read(&self, offset: u64, length: u32) -> Result<Vec<u8>, MediaError> {
        if length > MAX_READ_BYTES {
            return Err(MediaError::BadInput);
        }
        let store = self.lease.get()?;
        let expires = self.lease.expires;
        let permit = self.service.slot(&self.source.caller)?;
        let service = self.service.clone();
        let source = self.source.clone();
        let length = self.length.saturating_sub(offset).min(u64::from(length)) as u32;
        let offset = self.start.saturating_add(offset);
        tokio::spawn(async move {
            let _permit = permit;
            service.still_granted(&source)?;
            service.authorize(source.user, source.work).await?;
            if Instant::now() >= expires {
                return Err(MediaError::Expired);
            }
            store.descriptor.read(offset, length).await
        })
        .await
        .map_err(|_| MediaError::Unavailable)?
    }
}

impl ServerPluginMedia {
    async fn describe(&self, access: Authority) -> Result<MediaInfo, MediaError> {
        self.with_source(access, None, |source, opened, _| async move {
            let mut info = scanner_info(&source.media, opened.revision);
            let head = opened
                .read(0, noflex_photos::formats::SNIFF_LEN as u32)
                .await?;
            if let Some(container) = image_container(&head) {
                info.container = Some(container);
            }
            Ok(info)
        })
        .await
    }

    async fn decode(
        &self,
        access: Authority,
        revision: MediaRevision,
        request: Transform,
    ) -> Result<Vec<u8>, MediaError> {
        let limit = request.output_limit()?;
        // An analysis step was admitted through the worker's pressure gate.
        let gated = matches!(access.principal, Principal::Analysis(..));
        let service = self.clone();
        self.with_source(
            access,
            Some(revision),
            move |source, opened, cancel| async move {
                #[cfg(any(unix, windows))]
                return service
                    .decoder
                    .run(
                        &source.media,
                        &opened,
                        request,
                        limit,
                        (!gated).then_some(&service.pressure),
                        &cancel,
                    )
                    .await;
                #[cfg(not(any(unix, windows)))]
                {
                    let _ = (service, source, opened, cancel, limit, gated);
                    Err(MediaError::Unavailable)
                }
            },
        )
        .await
    }
}

#[async_trait]
impl noflex_plugin_host::analysis::AnalysisMedia for ServerPluginMedia {
    async fn info(
        &self,
        user: Option<UserId>,
        library: LibraryId,
        file: MediaFileId,
    ) -> Result<MediaInfo, MediaError> {
        self.describe(Authority {
            principal: Principal::Analysis(library, user),
            file,
        })
        .await
    }

    async fn transform(
        &self,
        user: Option<UserId>,
        library: LibraryId,
        file: MediaFileId,
        revision: MediaRevision,
        request: Transform,
    ) -> Result<Vec<u8>, MediaError> {
        self.decode(
            Authority {
                principal: Principal::Analysis(library, user),
                file,
            },
            revision,
            request,
        )
        .await
    }

    async fn audio(
        &self,
        user: Option<UserId>,
        library: LibraryId,
        file: MediaFileId,
        revision: MediaRevision,
        job: AnalysisJobId,
        span: AudioSpan,
    ) -> Result<Vec<u8>, MediaError> {
        let service = self.clone();
        // Each read resolves and opens the source again, so access and the
        // revision are checked as for any decode; only ffmpeg carries on.
        self.with_source(
            Authority {
                principal: Principal::Analysis(library, user),
                file,
            },
            Some(revision),
            move |source, opened, cancel| async move {
                #[cfg(any(unix, windows))]
                return service
                    .decoder
                    .audio(
                        job,
                        &source.media,
                        &opened,
                        span,
                        &service.pressure,
                        &cancel,
                    )
                    .await;
                #[cfg(not(any(unix, windows)))]
                {
                    let _ = (service, source, opened, cancel, job, span);
                    Err(MediaError::Unavailable)
                }
            },
        )
        .await
    }

    fn release(&self, job: AnalysisJobId) {
        #[cfg(any(unix, windows))]
        self.decoder.release(job);
        #[cfg(not(any(unix, windows)))]
        let _ = job;
    }
}

#[async_trait]
impl MediaService for ServerPluginMedia {
    async fn photo_preview(
        &self,
        plugin: &PluginId,
        owner: UserId,
        work: WorkId,
        request: ImageRequest,
    ) -> Result<Vec<u8>, MediaError> {
        #[cfg(any(unix, windows))]
        return self
            .photos
            .as_ref()
            .ok_or(MediaError::Denied)?
            .pixels(plugin, owner, work, request)
            .await;
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (plugin, owner, work, request);
            Err(MediaError::Denied)
        }
    }

    async fn info(
        &self,
        plugin: &PluginId,
        user: UserId,
        id: MediaFileId,
    ) -> Result<MediaInfo, MediaError> {
        self.describe(Self::access(plugin, user, id)).await
    }

    async fn read_at(
        &self,
        plugin: &PluginId,
        user: UserId,
        id: MediaFileId,
        revision: MediaRevision,
        offset: u64,
        length: u32,
    ) -> Result<Vec<u8>, MediaError> {
        if length > MAX_READ_BYTES {
            return Err(MediaError::BadInput);
        }
        self.with_source(
            Self::access(plugin, user, id),
            Some(revision),
            move |_, opened, _| async move { opened.read(offset, length).await },
        )
        .await
    }

    async fn open_range(
        &self,
        plugin: &PluginId,
        user: UserId,
        id: MediaFileId,
        revision: MediaRevision,
        offset: u64,
        length: Option<u64>,
    ) -> Result<Arc<dyn MediaReader>, MediaError> {
        let service = self.clone();
        self.with_source(
            Self::access(plugin, user, id),
            Some(revision),
            move |source, descriptor, _| async move {
                let permit = service
                    .ranges
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| MediaError::Unavailable)?;
                let left = descriptor.size.saturating_sub(offset);
                let reader: Arc<dyn MediaReader> = Arc::new(OpenRange {
                    service,
                    source,
                    lease: RangeLease::new(descriptor, permit, Instant::now() + RANGE_TTL),
                    start: offset,
                    length: length.unwrap_or(left).min(left),
                });
                Ok(reader)
            },
        )
        .await
    }

    async fn transform(
        &self,
        plugin: &PluginId,
        user: UserId,
        id: MediaFileId,
        revision: MediaRevision,
        request: Transform,
    ) -> Result<Vec<u8>, MediaError> {
        self.decode(Self::access(plugin, user, id), revision, request)
            .await
    }

    async fn image_metadata(
        &self,
        plugin: &PluginId,
        user: UserId,
        id: MediaFileId,
        revision: MediaRevision,
    ) -> Result<ImageDetails, MediaError> {
        let pressure = self.pressure.clone();
        self.with_source(
            Self::access(plugin, user, id),
            Some(revision),
            move |_, opened, _| async move {
                if pressure.overall() != PressureLevel::Normal {
                    return Err(MediaError::Unavailable);
                }
                let head = opened.read(0, METADATA_HEAD_BYTES).await?;
                if image_container(&head).is_none() {
                    return Err(MediaError::Unavailable);
                }
                let meta = tokio::task::spawn_blocking(move || noflex_photos::read_still(&head))
                    .await
                    .map_err(|_| MediaError::Unavailable)?;
                Ok(ImageDetails {
                    width: meta.width,
                    height: meta.height,
                    orientation: meta.orientation.value(),
                })
            },
        )
        .await
    }
}

fn image_container(head: &[u8]) -> Option<Container> {
    use noflex_photos::formats::Container as Still;

    Some(match Still::of(head)? {
        Still::Jpeg => Container::Jpeg,
        Still::Png => Container::Png,
        Still::Webp => Container::Webp,
        Still::Gif => Container::Gif,
        _ => return None,
    })
}

fn scanner_info(media: &MediaFile, revision: MediaRevision) -> MediaInfo {
    let probe = ProbeReport::deserialize(&media.probe.0).ok();
    let container = probe
        .as_ref()
        .and_then(|p| normalized_container(p.container.as_deref()))
        .or_else(|| normalized_container(media.container.as_deref()));
    let duration_ms = probe.as_ref().and_then(|p| p.duration_ms);
    let mut streams = Vec::new();
    if let Some(probe) = probe {
        let video = probe.video.into_iter().map(|v| MediaStream {
            kind: StreamKind::Video,
            index: None,
            track: Some(0),
            codec: (v.codec != VideoCodec::Other).then(|| v.codec.as_str()),
        });
        let audio = probe
            .audio
            .into_iter()
            .enumerate()
            .map(|(i, a)| MediaStream {
                kind: StreamKind::Audio,
                index: Some(a.index),
                track: Some(i as u32),
                codec: map_audio_codec(&a.codec).map(AudioCodec::as_str),
            });
        let subtitle = probe
            .subtitle
            .into_iter()
            .filter(|s| !s.external)
            .map(|s| MediaStream {
                kind: StreamKind::Subtitle,
                index: Some(s.index),
                track: None,
                codec: Some(s.codec.as_str()),
            });
        streams.extend(video.chain(audio).chain(subtitle).take(MAX_STREAMS));
    }
    MediaInfo {
        revision,
        size_bytes: media.size_bytes,
        container,
        duration_ms,
        streams,
    }
}

fn normalized_container(raw: Option<&str>) -> Option<Container> {
    Some(match raw? {
        "matroska" | "mkv" | "webm" => Container::Matroska,
        "mov" | "mp4" | "m4a" | "m4v" | "3gp" => Container::IsoBmff,
        "mpegts" | "ts" | "m2ts" => Container::MpegTs,
        "mpeg" | "mpg" | "vob" => Container::MpegPs,
        "avi" => Container::Avi,
        "ogg" | "oga" | "opus" => Container::Ogg,
        "flac" => Container::Flac,
        "mp3" => Container::Mp3,
        "wav" => Container::Wav,
        "aac" => Container::Aac,
        "asf" | "wmv" | "wma" => Container::Asf,
        _ => return None,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use noflex_core::{EditionId, MetadataStatus, UserRole};
    use noflex_plugin_host::{
        PluginGrant, analysis,
        media::{AudioFormat, ChannelLayout, ImageRequest, PixelFormat, SampleFormat},
    };
    use noflex_storage::{
        PhotoFidelity, PhotoImageFormat, PhotoLibrary,
        domain::{Edition, User, UserRestrictions, Work},
    };
    use noflex_storage_turso::TursoStore;

    use super::*;

    async fn migrated_store() -> Arc<TursoStore> {
        let store = TursoStore::open_temp().await.unwrap();
        store.migrate().await.unwrap();
        Arc::new(store)
    }

    async fn user(store: &dyn Storage, name: &str, role: UserRole) -> UserId {
        let id = UserId::new();
        store
            .upsert_user(&User {
                id,
                username: name.into(),
                display_name: None,
                password_hash: String::new(),
                is_admin: role == UserRole::Admin,
                role,
                created_at: OffsetDateTime::now_utc(),
                avatar_updated_at: None,
                has_pin: false,
                browses_people: false,
            })
            .await
            .unwrap();
        id
    }

    fn library(root: &Path, name: &str, kind: LibraryKind) -> Library {
        let path = root.join(name);
        std::fs::create_dir(&path).unwrap();
        Library {
            id: LibraryId::new(),
            name: name.into(),
            kind,
            paths: vec![path.to_str().unwrap().into()],
            ..Default::default()
        }
    }

    async fn media(
        store: &dyn Storage,
        library: &Library,
        kind: WorkKind,
        name: &str,
    ) -> MediaFile {
        let work = WorkId::new();
        let now = OffsetDateTime::now_utc();
        store
            .upsert_work(&Work {
                id: work,
                kind,
                parent_id: None,
                library_id: library.id,
                title: name.into(),
                sort_title: name.into(),
                year: None,
                release_date: None,
                overview: None,
                tagline: None,
                original_title: None,
                community_rating: None,
                external_ids: Vec::new(),
                index_number: None,
                index_end: None,
                parent_index: None,
                metadata_status: MetadataStatus::Unconfirmed,
                locked_fields: Vec::new(),
                metadata_provider: None,
                scan_key: None,
                added_at: now,
                updated_at: now,
            })
            .await
            .unwrap();
        let edition = store
            .upsert_edition(&Edition {
                chapters_source: Default::default(),
                id: EditionId::new(),
                work_id: work,
                name: "Original".into(),
                runtime_ms: None,
                chapters: Vec::new(),
            })
            .await
            .unwrap();
        let path = Path::new(&library.paths[0]).join(name);
        if !path.exists() {
            std::fs::write(&path, b"abcd").unwrap();
        }
        let stat = std::fs::metadata(&path).unwrap();
        let media = MediaFile {
            id: MediaFileId::new(),
            edition_id: edition,
            path: path.to_str().unwrap().into(),
            part_index: 0,
            size_bytes: stat.len(),
            mtime: stat.modified().unwrap().into(),
            container: path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_owned),
            probe: serde_json::json!({}).into(),
            subtitle_tracks: Vec::new(),
        };
        store.upsert_media_file(&media).await.unwrap();
        media
    }

    async fn service(
        store: Arc<TursoStore>,
        plugin: &PluginId,
        libraries: Vec<LibraryId>,
    ) -> ServerPluginMedia {
        let grants = Arc::new(PluginGrants::default());
        grants
            .set(&plugin.0, PluginGrant::MediaRead { libraries })
            .await
            .unwrap();
        ServerPluginMedia::new(store, grants, ffmpeg(), PressureHandle::unmonitored())
    }

    fn ffmpeg() -> PathBuf {
        noflex_core::bundle::ffmpeg_tool("ffmpeg", "FFMPEG_BIN")
    }

    async fn denied(
        service: &ServerPluginMedia,
        plugin: &PluginId,
        user: UserId,
        file: MediaFileId,
    ) {
        assert_eq!(
            service.info(plugin, user, file).await,
            Err(MediaError::Denied)
        );
        assert_eq!(
            service
                .read_at(plugin, user, file, MediaRevision([0; 32]), 0, 1)
                .await,
            Err(MediaError::Denied)
        );
    }

    #[tokio::test]
    async fn media_intersects_operator_grants_with_live_user_visibility() {
        let store = migrated_store().await;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let a = library(&root, "a", LibraryKind::Movies);
        let b = library(&root, "b", LibraryKind::Movies);
        let admin = user(store.as_ref(), "admin", UserRole::Admin).await;
        let viewer = user(store.as_ref(), "viewer", UserRole::User).await;
        for lib in [&a, &b] {
            store.upsert_library(lib).await.unwrap();
        }
        let file_a = media(store.as_ref(), &a, WorkKind::Movie, "a.mkv").await;
        let file_b = media(store.as_ref(), &b, WorkKind::Movie, "b.mkv").await;
        let plugin = PluginId("reader".into());
        let service = service(store.clone(), &plugin, vec![a.id]).await;
        denied(&service, &PluginId("not-granted".into()), admin, file_a.id).await;
        denied(&service, &plugin, admin, file_b.id).await;
        denied(&service, &plugin, viewer, file_a.id).await;

        store.grant_library_access(viewer, a.id).await.unwrap();
        let info = service.info(&plugin, viewer, file_a.id).await.unwrap();
        let range = service
            .open_range(&plugin, viewer, file_a.id, info.revision, 1, Some(2))
            .await
            .unwrap();
        assert_eq!(range.read(0, 1).await.unwrap(), b"b");
        assert_eq!(range.read(1, 4).await.unwrap(), b"c");
        assert_eq!(range.read(2, 4).await.unwrap(), b"");
        assert_eq!(range.read(0, 2).await.unwrap(), b"bc");
        store
            .set_user_restrictions(&UserRestrictions {
                allow_unrated: false,
                ..UserRestrictions::unrestricted(viewer)
            })
            .await
            .unwrap();
        denied(&service, &plugin, viewer, file_a.id).await;
        assert_eq!(range.read(0, 1).await, Err(MediaError::Denied));
        assert_eq!(
            analysis::AnalysisMedia::info(&service, Some(viewer), a.id, file_a.id).await,
            Err(MediaError::Denied)
        );
        assert_eq!(
            analysis::AnalysisMedia::info(&service, None, b.id, file_a.id).await,
            Err(MediaError::Denied)
        );
        assert_eq!(
            analysis::AnalysisMedia::info(&service, None, a.id, file_a.id)
                .await
                .unwrap()
                .revision,
            info.revision
        );
        assert!(service.info(&plugin, admin, file_a.id).await.is_ok());
        denied(&service, &plugin, admin, MediaFileId::new()).await;
    }

    #[tokio::test]
    async fn media_denies_photos_with_or_without_the_photos_kind() {
        let store = migrated_store().await;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let typed = library(&root, "photo-kind", LibraryKind::Photos);
        let subtype = library(&root, "photo-subtype", LibraryKind::Mixed);
        let admin = user(store.as_ref(), "owner", UserRole::Admin).await;
        store.upsert_library(&typed).await.unwrap();
        store
            .create_photo_library(
                &subtype,
                &PhotoLibrary {
                    library_id: subtype.id,
                    owner_id: admin,
                    default_fidelity: PhotoFidelity::Optimized,
                    original_grace_days: None,
                    pregenerate_previews: false,
                    encrypted: false,
                    created_at: OffsetDateTime::now_utc(),
                    saver_format: PhotoImageFormat::Avif,
                    saver_max_megapixels: None,
                    video_encoding: None,
                    video_effort: Default::default(),
                },
            )
            .await
            .unwrap();
        let plugin = PluginId("reader".into());
        let service = service(store.clone(), &plugin, vec![typed.id, subtype.id]).await;
        for library in [&typed, &subtype] {
            let file = media(store.as_ref(), library, WorkKind::Movie, "photo-clip.mkv").await;
            denied(&service, &plugin, admin, file.id).await;
        }
    }

    #[tokio::test]
    async fn media_read_bounds_and_stale_sources() {
        use std::os::unix::fs::symlink;

        let store = migrated_store().await;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let lib = library(&root, "library", LibraryKind::Movies);
        store.upsert_library(&lib).await.unwrap();
        let mut file = media(store.as_ref(), &lib, WorkKind::Movie, "movie.mkv").await;
        let probe = ProbeReport::from_ffprobe_json(serde_json::json!({
            "format": {"format_name": "matroska,webm", "duration": "5.25"},
            "streams": [
                {"codec_type": "audio", "codec_name": "ac3", "index": 4},
                {"codec_type": "audio", "codec_name": "/private/tag", "index": 5}
            ]
        }))
        .unwrap();
        file.probe = serde_json::to_value(probe).unwrap().into();
        store.upsert_media_file(&file).await.unwrap();
        let admin = user(store.as_ref(), "admin", UserRole::Admin).await;
        let plugin = PluginId("reader".into());
        let service = service(store, &plugin, vec![lib.id]).await;
        let info = service.info(&plugin, admin, file.id).await.unwrap();
        assert_eq!(info.container, Some(Container::Matroska));
        assert_eq!(info.duration_ms, Some(5250));
        assert_eq!(
            info.streams.iter().map(|s| s.codec).collect::<Vec<_>>(),
            [Some("ac3"), None]
        );
        assert_eq!(
            service
                .read_at(&plugin, admin, file.id, info.revision, 2, MAX_READ_BYTES)
                .await
                .unwrap(),
            b"cd"
        );
        for offset in [4, u64::MAX] {
            assert_eq!(
                service
                    .read_at(
                        &plugin,
                        admin,
                        file.id,
                        info.revision,
                        offset,
                        MAX_READ_BYTES
                    )
                    .await
                    .unwrap(),
                b""
            );
        }
        assert_eq!(
            service
                .read_at(
                    &plugin,
                    admin,
                    file.id,
                    info.revision,
                    0,
                    MAX_READ_BYTES + 1
                )
                .await,
            Err(MediaError::BadInput)
        );
        let range = service
            .open_range(&plugin, admin, file.id, info.revision, 0, None)
            .await
            .unwrap();
        assert_eq!(
            service
                .info(&plugin, admin, file.id)
                .await
                .unwrap()
                .revision,
            info.revision
        );
        let replacement = root.join("same-scan-stat.mkv");
        std::fs::write(&replacement, b"efgh").unwrap();
        std::fs::File::open(&replacement)
            .unwrap()
            .set_modified(file.mtime.into())
            .unwrap();
        std::fs::rename(replacement, &file.path).unwrap();
        assert_eq!(range.read(0, 1).await, Err(MediaError::Stale));
        assert_eq!(
            service
                .read_at(&plugin, admin, file.id, info.revision, 0, 1)
                .await,
            Err(MediaError::Stale)
        );
        assert_ne!(
            service
                .info(&plugin, admin, file.id)
                .await
                .unwrap()
                .revision,
            info.revision
        );
        std::fs::write(&file.path, b"replacement").unwrap();
        assert_eq!(
            service.info(&plugin, admin, file.id).await,
            Err(MediaError::Denied)
        );
        std::fs::remove_file(&file.path).unwrap();
        let outside = root.join("outside.mkv");
        let same_stat = std::fs::File::create(&outside).unwrap();
        same_stat.set_len(file.size_bytes).unwrap();
        same_stat.set_modified(file.mtime.into()).unwrap();
        symlink(&outside, &file.path).unwrap();
        denied(&service, &plugin, admin, file.id).await;
    }

    fn fixture(root: &Path, name: &str, args: &[&str]) {
        let output = std::process::Command::new(ffmpeg())
            .args(["-nostdin", "-v", "error"])
            .args(args)
            .arg(root.join(name))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[tokio::test]
    async fn media_range_expiry_releases_descriptor_even_if_retained() {
        let dir = tempfile::Builder::new()
            .prefix("plugin-media-")
            .tempdir()
            .unwrap();
        let descriptor = Arc::new(Descriptor {
            id: MediaFileId::new(),
            revision: MediaRevision([0; 32]),
            size: 0,
            file: Arc::new(std::fs::File::create(dir.path().join("range")).unwrap()),
        });
        let weak = Arc::downgrade(&descriptor);
        let slots = Arc::new(Semaphore::new(1));
        let lease = RangeLease::new(
            descriptor,
            slots.clone().try_acquire_owned().unwrap(),
            Instant::now(),
        );
        let _slot = tokio::time::timeout(Duration::from_secs(1), slots.acquire())
            .await
            .unwrap()
            .unwrap();
        assert!(weak.upgrade().is_none());
        assert!(matches!(lease.get(), Err(MediaError::Expired)));
    }

    fn add_png_orientation(path: &Path) {
        let mut png = std::fs::read(path).unwrap();
        let tiff = b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut chunk = (tiff.len() as u32).to_be_bytes().to_vec();
        chunk.extend_from_slice(b"eXIf");
        chunk.extend_from_slice(tiff);
        chunk.extend_from_slice(&crc32fast::hash(&chunk[4..]).to_be_bytes());
        png.splice(33..33, chunk);
        std::fs::write(path, png).unwrap();
    }

    #[tokio::test]
    async fn media_decodes_confined_mpeg_matroska_wav_and_image() {
        let store = migrated_store().await;
        let dir = tempfile::Builder::new()
            .prefix("plugin-media-")
            .tempdir()
            .unwrap();
        let lib = library(
            &dir.path().canonicalize().unwrap(),
            "media",
            LibraryKind::Mixed,
        );
        store.upsert_library(&lib).await.unwrap();
        let dir = Path::new(&lib.paths[0]);
        fixture(
            dir,
            "tracks.mkv",
            &[
                "-f",
                "lavfi",
                "-i",
                "color=red:s=32x32:r=10:d=1",
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=32x32:r=10:d=1",
                "-map",
                "0:v",
                "-map",
                "1:v",
                "-c:v",
                "mpeg2video",
                "-threads",
                "1",
            ],
        );
        fixture(
            dir,
            "video.mpg",
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=32x32:r=25:d=1",
                "-c:v",
                "mpeg2video",
                "-threads",
                "1",
                "-f",
                "mpeg",
            ],
        );
        fixture(
            dir,
            "tone.wav",
            &[
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=16000:duration=1",
                "-c:a",
                "pcm_s16le",
            ],
        );
        fixture(
            dir,
            "tile.png",
            &[
                "-f",
                "lavfi",
                "-i",
                "color=green:s=16x16",
                "-frames:v",
                "1",
                "-threads",
                "1",
            ],
        );
        add_png_orientation(&dir.join("tile.png"));
        let plugin = PluginId("reader".into());
        let service = service(store.clone(), &plugin, vec![lib.id]).await;
        let admin = user(store.as_ref(), "admin", UserRole::Admin).await;
        let viewer = user(store.as_ref(), "viewer", UserRole::User).await;
        let mkv = media(store.as_ref(), &lib, WorkKind::Movie, "tracks.mkv").await;
        let mpg = media(store.as_ref(), &lib, WorkKind::Movie, "video.mpg").await;
        let wav = media(store.as_ref(), &lib, WorkKind::Track, "tone.wav").await;
        let png = media(store.as_ref(), &lib, WorkKind::Movie, "tile.png").await;
        let info = service.info(&plugin, admin, mkv.id).await.unwrap();
        let image = ImageRequest {
            width: 16,
            height: 16,
            format: PixelFormat::Rgb24,
        };
        let frame = Transform::Video {
            timestamp_ms: 200,
            track: 1,
            image,
        };
        let pixels = service
            .transform(&plugin, admin, mkv.id, info.revision, frame)
            .await
            .unwrap();
        assert_eq!(pixels.len(), 16 * 16 * 3);
        assert!(
            pixels
                .as_chunks::<3>()
                .0
                .iter()
                .all(|p| p[0] < 16 && p[2] > 200)
        );
        assert_eq!(
            service
                .transform(&plugin, viewer, mkv.id, info.revision, frame)
                .await,
            Err(MediaError::Denied)
        );
        assert_eq!(
            service
                .transform(
                    &PluginId("ungranted".into()),
                    admin,
                    mkv.id,
                    info.revision,
                    frame
                )
                .await,
            Err(MediaError::Denied)
        );
        let mpg_info = service.info(&plugin, admin, mpg.id).await.unwrap();
        let frame = |timestamp_ms| Transform::Video {
            timestamp_ms,
            track: 0,
            image,
        };
        let first = service
            .transform(&plugin, admin, mpg.id, mpg_info.revision, frame(0))
            .await
            .unwrap();
        let later = service
            .transform(&plugin, admin, mpg.id, mpg_info.revision, frame(400))
            .await
            .unwrap();
        assert_eq!(first.len(), 16 * 16 * 3);
        assert_eq!(first.len(), later.len());
        assert_ne!(first, later);

        let wav_info = service.info(&plugin, admin, wav.id).await.unwrap();
        let audio = |duration_ms| Transform::Audio {
            start_ms: 125,
            duration_ms,
            track: 0,
            format: AudioFormat {
                sample_rate: 8000,
                layout: ChannelLayout::Stereo,
                sample: SampleFormat::F32Le,
            },
        };
        let pcm = service
            .transform(&plugin, admin, wav.id, wav_info.revision, audio(123))
            .await
            .unwrap();
        assert_eq!(pcm.len(), 984 * 2 * 4);
        assert!(
            pcm.as_chunks::<8>()
                .0
                .iter()
                .all(|stereo| stereo[..4] == stereo[4..])
        );
        assert!(pcm.iter().any(|&byte| byte != 0));
        assert_eq!(
            service
                .transform(&plugin, admin, wav.id, wav_info.revision, audio(5001))
                .await,
            Err(MediaError::BadInput)
        );

        let png_info = service.info(&plugin, admin, png.id).await.unwrap();
        assert_eq!(png_info.container, Some(Container::Png));
        let image = ImageRequest {
            width: 8,
            height: 8,
            format: PixelFormat::Rgba,
        };
        let rgba = service
            .transform(
                &plugin,
                admin,
                png.id,
                png_info.revision,
                Transform::Image(image),
            )
            .await
            .unwrap();
        assert_eq!(rgba.len(), 8 * 8 * 4);
        assert!(
            rgba.as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[1] > 100 && p[3] == 255)
        );
        let oversized = Transform::Image(ImageRequest {
            width: 2000,
            height: 2000,
            ..image
        });
        assert_eq!(
            service
                .transform(&plugin, admin, png.id, png_info.revision, oversized)
                .await,
            Err(MediaError::BadInput)
        );
        assert_eq!(
            service
                .image_metadata(&plugin, admin, png.id, png_info.revision)
                .await
                .unwrap(),
            ImageDetails {
                width: Some(16),
                height: Some(16),
                orientation: 6
            }
        );
        assert_eq!(
            service
                .image_metadata(&plugin, viewer, png.id, png_info.revision)
                .await,
            Err(MediaError::Denied)
        );
    }

    /// A host transcoding all day: CPU elevated and staying there.
    #[tokio::test]
    async fn analysis_decodes_on_a_host_that_never_quiets() {
        use analysis::{AnalysisMedia as _, AudioSpan};
        use noflex_plugin_host::pressure::{PressureMonitor, PressureSettings, Readings};

        let store = migrated_store().await;
        let dir = tempfile::Builder::new()
            .prefix("plugin-media-")
            .tempdir()
            .unwrap();
        let lib = library(
            &dir.path().canonicalize().unwrap(),
            "audio",
            LibraryKind::Music,
        );
        store.upsert_library(&lib).await.unwrap();
        fixture(
            Path::new(&lib.paths[0]),
            "tone.wav",
            &[
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=16000:duration=1",
                "-c:a",
                "pcm_s16le",
            ],
        );
        let wav = media(store.as_ref(), &lib, WorkKind::Track, "tone.wav").await;
        let plugin = PluginId("reader".into());
        let admin = user(store.as_ref(), "admin", UserRole::Admin).await;
        let grants = Arc::new(PluginGrants::default());
        grants
            .set(
                &plugin.0,
                PluginGrant::MediaRead {
                    libraries: vec![lib.id],
                },
            )
            .await
            .unwrap();
        let mut monitor = PressureMonitor::new(PressureSettings::default());
        let service = ServerPluginMedia::new(store, grants, ffmpeg(), monitor.handle());
        let busy = Readings {
            cpu_others_percent: Some(80.0),
            ..Default::default()
        };
        let now = Instant::now();
        monitor.observe(busy.clone(), now);
        monitor.observe(busy.clone(), now + Duration::from_secs(2));
        assert_eq!(monitor.handle().overall(), PressureLevel::Elevated);

        let format = AudioFormat {
            sample_rate: 8000,
            layout: ChannelLayout::Mono,
            sample: SampleFormat::S16Le,
        };
        let revision = analysis::AnalysisMedia::info(&service, None, lib.id, wav.id)
            .await
            .unwrap()
            .revision;
        let clip = Transform::Audio {
            start_ms: 0,
            duration_ms: 400,
            track: 0,
            format,
        };
        assert_eq!(
            MediaService::transform(&service, &plugin, admin, wav.id, revision, clip).await,
            Err(MediaError::Unavailable),
            "a plugin's own decode, which no gate admitted, waits"
        );
        assert_eq!(
            analysis::AnalysisMedia::transform(&service, None, lib.id, wav.id, revision, clip)
                .await
                .unwrap()
                .len(),
            6400,
            "an analysis step was admitted through the worker's gate"
        );
        let span = |start_ms, end_ms| AudioSpan {
            start_ms,
            end_ms,
            track: 0,
            format,
        };
        let job = AnalysisJobId(uuid::Uuid::now_v7());
        let read = |span| service.audio(None, lib.id, wav.id, revision, job, span);
        let started = || {
            service
                .decoder
                .sessions
                .started
                .load(std::sync::atomic::Ordering::Relaxed)
        };
        assert_eq!(read(span(0, 400)).await.unwrap().len(), 6400);
        assert_eq!(read(span(400, 800)).await.unwrap().len(), 6400);
        assert_eq!(started(), 1, "busy CPU keeps the run going between reads");

        // An idle run only holds memory, so it goes once memory is short.
        let short = Readings {
            mem_available_bytes: Some(1 << 30),
            mem_limit_bytes: Some(10 << 30),
            ..busy
        };
        monitor.observe(short, now + Duration::from_secs(4));
        tokio::time::timeout(Duration::from_secs(5), async {
            while service.decoder.sessions.holds(job) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the idle run is let go");
        assert_eq!(read(span(800, 1000)).await.unwrap().len(), 3200);
        assert_eq!(started(), 2);
    }

    #[tokio::test]
    async fn analysis_audio_carries_one_decode_across_reads_to_the_track_end() {
        use analysis::{AnalysisMedia as _, AudioSpan};

        let store = migrated_store().await;
        let dir = tempfile::Builder::new()
            .prefix("plugin-media-")
            .tempdir()
            .unwrap();
        let lib = library(
            &dir.path().canonicalize().unwrap(),
            "audio",
            LibraryKind::Music,
        );
        store.upsert_library(&lib).await.unwrap();
        fixture(
            Path::new(&lib.paths[0]),
            "tone.wav",
            &[
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=16000:duration=1",
                "-c:a",
                "pcm_s16le",
            ],
        );
        let wav = media(store.as_ref(), &lib, WorkKind::Track, "tone.wav").await;
        let service = service(store, &PluginId("unused".into()), Vec::new()).await;
        let revision = analysis::AnalysisMedia::info(&service, None, lib.id, wav.id)
            .await
            .unwrap()
            .revision;
        let format = AudioFormat {
            sample_rate: 8000,
            layout: ChannelLayout::Mono,
            sample: SampleFormat::S16Le,
        };
        let span = |start_ms, end_ms| AudioSpan {
            start_ms,
            end_ms,
            track: 0,
            format,
        };
        let read = |job, span| service.audio(None, lib.id, wav.id, revision, job, span);
        let started = || {
            service
                .decoder
                .sessions
                .started
                .load(std::sync::atomic::Ordering::Relaxed)
        };
        let job = AnalysisJobId(uuid::Uuid::now_v7());

        let first = read(job, span(0, 400)).await.unwrap();
        let second = read(job, span(400, 800)).await.unwrap();
        assert_eq!((first.len(), second.len()), (6400, 6400));
        assert_eq!(
            started(),
            1,
            "the second read carries on the first's decode"
        );
        let whole = read(AnalysisJobId(uuid::Uuid::now_v7()), span(0, 800))
            .await
            .unwrap();
        assert_eq!([first, second].concat(), whole);
        assert_eq!(started(), 2);

        // The track ends 200 ms into this span: short, not an error.
        let tail = read(job, span(800, 1300)).await.unwrap();
        assert!(tail.len().abs_diff(3200) <= 16, "{} bytes", tail.len());
        assert!(read(job, span(1300, 1800)).await.unwrap().is_empty());
        assert_eq!(started(), 2);

        assert_eq!(read(job, span(0, 400)).await.unwrap().len(), 6400);
        assert_eq!(started(), 3, "a seek starts a new decode");
        service.release(job);
        assert_eq!(read(job, span(400, 800)).await.unwrap().len(), 6400);
        assert_eq!(started(), 4, "a released job's decode is gone");
    }
}
