// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::HashMap,
    io::{Cursor, Read as _},
    path::Path,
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

use super::{Ingest, PREVIEW_EDGE, files::FileKey, ingest::derivative_file_id};
use crate::file_serve::open_strict_from_roots;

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
        // The store reads the edit and derivative separately. A pending edit
        // can retain the previous rendition; neither an old edit nor the
        // uncropped preview can stand in for the one that is now saved.
        if self.asset(owner, work).await? != asset {
            return Err(MediaError::Stale);
        }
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
            let (file, key, form) = service.open(&selection).await?;
            if cancel.is_cancelled()
                || Instant::now() >= deadline
                || service.pressure.overall() != PressureLevel::Normal
            {
                return Err(MediaError::Unavailable);
            }
            if service.select(&plugin, owner, work).await? != selection {
                return Err(MediaError::Stale);
            }
            let preview = selection.preview.clone();
            let decode_cancel = cancel.clone();
            let pixels = tokio::task::spawn_blocking(move || {
                if decode_cancel.is_cancelled() || Instant::now() >= deadline {
                    return Err(MediaError::Unavailable);
                }
                decode(file, &key, form, &preview, request)
            })
            .await
            .map_err(|_| MediaError::Unavailable)??;
            if cancel.is_cancelled() || Instant::now() >= deadline {
                return Err(MediaError::Unavailable);
            }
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

    async fn open(
        &self,
        selection: &Selection,
    ) -> Result<(std::fs::File, FileKey, FileForm), MediaError> {
        let preview = &selection.preview;
        let path = Path::new(&preview.path);
        let root = self
            .ingest
            .root()
            .join(selection.asset.library.to_string())
            .join("derived");
        let form = FileForm::of(&preview.path);
        if path.parent() != Some(&root) || form == FileForm::Locked || !preview_name(selection) {
            return Err(MediaError::Denied);
        }
        let (root, path) = if root.is_absolute() {
            (root, path.to_path_buf())
        } else {
            let cwd = std::env::current_dir().map_err(|_| MediaError::Unavailable)?;
            (cwd.join(root), cwd.join(path))
        };
        let root = root.to_str().ok_or(MediaError::Unavailable)?;
        let opened = open_strict_from_roots(&[root.to_owned()], &path)
            .await
            .map_err(|_| MediaError::Unavailable)?;
        let key = if form == FileForm::Sealed {
            Some(
                self.ingest
                    .keys()
                    .existing_data_key(selection.asset.library)
                    .await
                    .map_err(|_| MediaError::Unavailable)?
                    .ok_or(MediaError::Unavailable)?,
            )
        } else {
            None
        };
        Ok((
            opened.into_file().into_std().await,
            FileKey::plain(key),
            form,
        ))
    }
}

fn preview_name(selection: &Selection) -> bool {
    let path = Path::new(FileForm::strip(&selection.preview.path));
    if path.extension().and_then(|ext| ext.to_str()) != Some(PhotoImageFormat::Jpeg.extension()) {
        return false;
    }
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    // Conversion changes the move mark, not the rendition named by the stem.
    let stem = match stem.rsplit_once('~') {
        Some((stem, mark)) if mark.len() == 32 && mark.bytes().all(|b| b.is_ascii_hexdigit()) => {
            stem
        }
        _ => stem,
    };
    let work = selection.preview.work_id;
    match selection.asset.rendition {
        Some((_, id)) => stem == format!("{work}-edited-{id}-preview"),
        None => stem
            .strip_prefix(&format!("{work}-preview-"))
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())),
    }
}

fn decode(
    file: std::fs::File,
    key: &FileKey,
    form: FileForm,
    preview: &PhotoDerivative,
    request: PhotoPreviewRequest,
) -> Result<Vec<u8>, MediaError> {
    let id = derivative_file_id(preview.work_id, preview.kind, preview.format);
    let reader = key
        .open_descriptor(file, form, &id)
        .map_err(|_| MediaError::Unavailable)?;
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
