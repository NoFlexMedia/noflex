// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::HashMap,
    io::{Cursor, Read as _},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use image::{DynamicImage, ImageDecoder as _, ImageReader, imageops::FilterType};
use noflex_core::{LibraryId, MediaFileId, UserId, WorkId, WorkKind};
use noflex_plugin_host::{
    PluginId, PressureHandle, PressureLevel,
    media::{MediaError, PhotoPixelFormat, PhotoPreviewRequest},
};
use noflex_storage::{
    FileForm, LibraryKind, PhotoDerivative, PhotoDerivativeKind, PhotoEditState, PhotoImageFormat,
    PhotoMedia,
};
use tokio::{sync::Semaphore, time::Instant};
use tokio_util::sync::CancellationToken;

use super::{Ingest, PREVIEW_EDGE, files::Reader, ingest::derivative_file_id};

const SLOTS: usize = 2;
const WALL_BUDGET: Duration = Duration::from_secs(5);
const MAX_PREVIEW_BYTES: u64 = 16 * 1024 * 1024;

/// Owner-granted, derivative-only access to managed stills for plugins.
#[derive(Clone)]
pub(crate) struct PluginPreviews {
    ingest: Arc<Ingest>,
    grants: Arc<HashMap<String, Vec<UserId>>>,
    slots: Arc<Semaphore>,
    pressure: PressureHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Asset {
    library: LibraryId,
    rendition: Option<(i64, MediaFileId)>,
}

#[derive(PartialEq, Eq)]
struct Selection {
    asset: Asset,
    preview: PhotoDerivative,
}

impl PluginPreviews {
    /// Install immutable operator grants for this server run.
    pub(crate) fn new(
        ingest: Arc<Ingest>,
        grants: HashMap<String, Vec<UserId>>,
        pressure: PressureHandle,
    ) -> Self {
        Self {
            ingest,
            grants: Arc::new(grants),
            slots: Arc::new(Semaphore::new(SLOTS)),
            pressure,
        }
    }

    fn check_grant(&self, plugin: &PluginId, user: UserId) -> Result<(), MediaError> {
        if self
            .grants
            .get(&plugin.0)
            .is_some_and(|ids| ids.contains(&user))
        {
            Ok(())
        } else {
            Err(MediaError::Denied)
        }
    }

    async fn asset(&self, owner: UserId, work: WorkId) -> Result<Asset, MediaError> {
        let asset = self
            .ingest
            .storage()
            .get_photo_asset(work)
            .await
            .map_err(|_| MediaError::Unavailable)?
            .filter(|asset| {
                asset.owner_id == owner
                    && asset.media == PhotoMedia::Still
                    && !asset.locked
                    && asset.trashed_at.is_none()
            })
            .ok_or(MediaError::Denied)?;
        let rendition = match asset.edit {
            None => None,
            Some(edit) if edit.state == PhotoEditState::Ready => Some((
                edit.revision,
                edit.rendition.ok_or(MediaError::Unavailable)?.media_file_id,
            )),
            Some(_) => return Err(MediaError::Unavailable),
        };
        Ok(Asset {
            library: asset.library_id,
            rendition,
        })
    }

    async fn select(
        &self,
        plugin: &PluginId,
        owner: UserId,
        work: WorkId,
    ) -> Result<Selection, MediaError> {
        self.check_grant(plugin, owner)?;
        let asset = self.asset(owner, work).await?;
        let storage = self.ingest.storage();
        let work_record = storage
            .get_work(work)
            .await
            .map_err(|_| MediaError::Unavailable)?;
        let library = storage
            .get_library(asset.library)
            .await
            .map_err(|_| MediaError::Unavailable)?;
        if !work_record
            .is_some_and(|row| row.kind == WorkKind::Photo && row.library_id == asset.library)
            || !library.is_some_and(|row| row.kind == LibraryKind::Photos)
        {
            return Err(MediaError::Denied);
        }
        let kind = if asset.rendition.is_some() {
            PhotoDerivativeKind::EditedPreview
        } else {
            PhotoDerivativeKind::Preview
        };
        let preview = storage
            .photo_derivative(work, kind, PhotoImageFormat::Jpeg)
            .await
            .map_err(|_| MediaError::Unavailable)?
            .ok_or(MediaError::Unavailable)?;
        if preview.kind != kind
            || preview.work_id != work
            || preview.format != PhotoImageFormat::Jpeg
            || !(1..=MAX_PREVIEW_BYTES).contains(&preview.size_bytes)
            || !(1..=PREVIEW_EDGE).contains(&preview.width)
            || !(1..=PREVIEW_EDGE).contains(&preview.height)
        {
            return Err(MediaError::Unavailable);
        }
        Ok(Selection { asset, preview })
    }

    /// Return pixels only while the owner and selected preview still match.
    pub(crate) async fn pixels(
        &self,
        plugin: &PluginId,
        owner: UserId,
        work: WorkId,
        request: PhotoPreviewRequest,
    ) -> Result<Vec<u8>, MediaError> {
        self.check_grant(plugin, owner)?;
        request.output_len()?;
        let permit = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| MediaError::Unavailable)?;
        let deadline = Instant::now() + WALL_BUDGET;
        let cancel = CancellationToken::new();
        let _cancel = cancel.clone().drop_guard();
        let service = self.clone();
        let plugin = plugin.clone();
        // A slow disk read or in-process decode can outlive the caller. Keep
        // the slot occupied until it actually stops, even on plugin unload.
        let task = tokio::spawn(async move {
            let _permit = permit;
            let selection = service.select(&plugin, owner, work).await?;
            let reader = service.open(&selection).await?;
            if cancel.is_cancelled()
                || Instant::now() >= deadline
                || service.pressure.overall() != PressureLevel::Normal
            {
                return Err(MediaError::Unavailable);
            }
            let preview = selection.preview.clone();
            let decode_cancel = cancel.clone();
            let pixels = tokio::task::spawn_blocking(move || {
                if decode_cancel.is_cancelled() || Instant::now() >= deadline {
                    return Err(MediaError::Unavailable);
                }
                decode(reader, &preview, request)
            })
            .await
            .map_err(|_| MediaError::Unavailable)??;
            if cancel.is_cancelled() || Instant::now() >= deadline {
                return Err(MediaError::Unavailable);
            }
            // The store reads the edit and its preview separately, and either
            // can change while this one decodes: a pending edit keeps the old
            // rendition, and neither it nor the uncropped preview can stand in
            // for the one now saved.
            if service.select(&plugin, owner, work).await? != selection {
                return Err(MediaError::Stale);
            }
            if Instant::now() >= deadline {
                return Err(MediaError::Unavailable);
            }
            Ok(pixels)
        });
        tokio::time::timeout_at(deadline, task)
            .await
            .map_err(|_| MediaError::Unavailable)?
            .map_err(|_| MediaError::Unavailable)?
    }

    async fn open(&self, selection: &Selection) -> Result<Reader, MediaError> {
        let preview = &selection.preview;
        if FileForm::of(&preview.path) == FileForm::Locked {
            return Err(MediaError::Denied);
        }
        let key = self
            .ingest
            .library_key(selection.asset.library)
            .await
            .map_err(|_| MediaError::Unavailable)?;
        let id = derivative_file_id(preview.work_id, preview.kind, preview.format);
        self.ingest
            .open_at(&key, PathBuf::from(&preview.path), id)
            .await
            .map_err(|_| MediaError::Unavailable)
    }
}

fn decode(
    reader: Reader,
    preview: &PhotoDerivative,
    request: PhotoPreviewRequest,
) -> Result<Vec<u8>, MediaError> {
    if reader.len() != preview.size_bytes {
        return Err(MediaError::Unavailable);
    }
    let mut jpeg = Vec::with_capacity(preview.size_bytes as usize);
    reader
        .take(preview.size_bytes + 1)
        .read_to_end(&mut jpeg)
        .map_err(|_| MediaError::Unavailable)?;
    if jpeg.len() as u64 != preview.size_bytes {
        return Err(MediaError::Unavailable);
    }
    let mut reader = ImageReader::with_format(Cursor::new(jpeg), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(PREVIEW_EDGE);
    limits.max_image_height = Some(PREVIEW_EDGE);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|_| MediaError::Unavailable)?;
    if decoder.dimensions() != (preview.width, preview.height) {
        return Err(MediaError::Unavailable);
    }
    let pixels = DynamicImage::from_decoder(decoder).map_err(|_| MediaError::Unavailable)?;
    let resized = pixels.resize_exact(request.width, request.height, FilterType::Triangle);
    Ok(match request.format {
        PhotoPixelFormat::Rgb24 => resized.into_rgb8().into_raw(),
        PhotoPixelFormat::Rgba => resized.into_rgba8().into_raw(),
    })
}
