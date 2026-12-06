// SPDX-License-Identifier: AGPL-3.0-only

//! Leaving where a photo was taken, or every detail, out of its files as
//! they're served, without re-encoding them.
//!
//! A file's metadata is rewritten in place as it streams
//! (`noflex_photos::strip`): the same length, so ranges and a zip's length
//! hold. What a viewer gets is whatever they asked for (`?strip=location`
//! or `all`, a download's choice) and never less than their share allows:
//! an album member or partner without location gets it stripped from every
//! file, the owner gets theirs as stored. A file that can't be cleaned in
//! place comes as its preview, a JPEG made from pixels alone, and a video
//! as a remux that keeps no metadata.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

use axum::{
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use noflex_core::UserId;
use noflex_graphql::photos::PhotoStrip;
use noflex_photos::{
    source::Seekable,
    strip::{self, Plan, StripError, StripLevel},
};
use noflex_storage::{PhotoAsset, PhotoDerivativeKind, PhotoFile, Storage, StorageError};
use serde::Deserialize;

use super::{
    files::{FileKey, Reader},
    routes::{Keep, PhotoRouteState, open_picture, serve_plaintext, serve_sealed},
};

/// `?strip=` on a byte route: what the viewer asks to leave out.
#[derive(Debug, Default, Deserialize)]
pub(super) struct StripQuery {
    strip: Option<String>,
}

impl StripQuery {
    /// What was asked for; anything unknown asks for everything, so a typo
    /// never leaves more in.
    pub(super) fn level(&self) -> Option<StripLevel> {
        match self.strip.as_deref()? {
            "" | "none" => None,
            "location" => Some(StripLevel::Location),
            _ => Some(StripLevel::All),
        }
    }
}

pub(super) fn level_of(strip: PhotoStrip) -> StripLevel {
    match strip {
        PhotoStrip::Location => StripLevel::Location,
        PhotoStrip::All => StripLevel::All,
    }
}

/// What `viewer` gets left out of `asset`'s files: what they `asked` for,
/// and at least location when the photo isn't theirs and isn't shared with
/// them with location.
///
/// # Errors
/// Reading the share failed.
pub(super) async fn level_for(
    storage: &dyn Storage,
    viewer: UserId,
    asset: &PhotoAsset,
    asked: Option<StripLevel>,
) -> Result<Option<StripLevel>, StorageError> {
    let required =
        if viewer == asset.owner_id || storage.photo_location_shown(viewer, asset.work_id).await? {
            None
        } else {
            Some(StripLevel::Location)
        };
    Ok(asked.max(required))
}

/// A stored file's path and what's left out of it.
type PlanKey = (String, StripLevel);

/// Plans made lately, by stored file and level, so a video played a range
/// at a time reads its header once rather than per request.
#[derive(Default)]
pub struct Plans {
    made: Mutex<Made>,
}

/// The plans kept, and the order they were made in.
#[derive(Default)]
struct Made {
    plans: HashMap<PlanKey, Arc<Plan>>,
    order: VecDeque<PlanKey>,
}

/// Plans kept; each is a few rewritten metadata blocks.
const PLANS_KEPT: usize = 256;

impl Plans {
    /// `reader` (the file at `path`) with `level` left out, or why
    /// it can't be. Blocking: it reads the file's metadata.
    pub(super) fn clean(
        &self,
        path: &str,
        level: StripLevel,
        reader: Reader,
    ) -> Result<strip::Patched<Reader>, StripError> {
        let key = (path.to_string(), level);
        let known = {
            let made = self.made.lock().unwrap_or_else(|p| p.into_inner());
            made.plans.get(&key).cloned()
        };
        let (plan, reader) = match known {
            Some(plan) => (plan, reader),
            None => {
                let mut source = Seekable::new(reader)?;
                let plan = Arc::new(strip::plan(&mut source, level)?);
                let mut made = self.made.lock().unwrap_or_else(|p| p.into_inner());
                if made.plans.insert(key.clone(), plan.clone()).is_none() {
                    made.order.push_back(key);
                    while made.order.len() > PLANS_KEPT {
                        if let Some(old) = made.order.pop_front() {
                            made.plans.remove(&old);
                        }
                    }
                }
                (plan, source.into_inner())
            }
        };
        let mut reader = reader;
        std::io::Seek::seek(&mut reader, std::io::SeekFrom::Start(0))?;
        Ok(Plan::clone(&plan).reader(reader))
    }
}

/// [`Plans::clean`] without keeping the plan, for a file read once.
pub(super) fn clean_once(
    level: StripLevel,
    reader: Reader,
) -> Result<strip::Patched<Reader>, StripError> {
    let mut source = Seekable::new(reader)?;
    let plan = strip::plan(&mut source, level)?;
    let mut reader = source.into_inner();
    std::io::Seek::seek(&mut reader, std::io::SeekFrom::Start(0))?;
    Ok(plan.reader(reader))
}

/// A file of a photo opened to serve, before anything is left out of it.
pub(super) struct Opened {
    pub reader: Reader,
    pub mime: String,
    pub keep: Keep,
    /// The file's path, which names its bytes.
    pub path: String,
    /// The photo file it is, when it's one (not an edit's picture).
    pub file: Option<PhotoFile>,
}

/// Serve `opened`, one of `asset`'s files, with `level` left out.
pub(super) async fn serve_cleaned(
    state: &PhotoRouteState,
    asset: &PhotoAsset,
    key: &FileKey,
    opened: Opened,
    level: StripLevel,
    request: &HeaderMap,
) -> Response {
    let Opened {
        reader,
        mime,
        keep,
        path,
        file,
    } = opened;
    let plans = state.plans.clone();
    let size = reader.len();
    let cleaned = {
        let path = path.clone();
        tokio::task::spawn_blocking(move || plans.clean(&path, level, reader)).await
    };
    match cleaned {
        Ok(Ok(reader)) => serve_plaintext(reader, size, &mime, cleaned_keep(keep, level), request),
        Ok(Err(StripError::Read(error))) => {
            tracing::error!(work = %asset.work_id, %error, "photos: reading a file to clean failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
        Ok(Err(error)) => {
            tracing::debug!(work = %asset.work_id, %error, "photos: a file can't be cleaned in place");
            match file.filter(|file| file.mime.starts_with("video/")) {
                Some(video) => remuxed(state, asset, key, &video).await,
                None => rendered(state, asset, key, request).await,
            }
        }
        Err(error) => {
            tracing::error!(%error, "photos: cleaning a file stopped");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// `keep` for the file with `level` left out: its own tag, so a copy kept
/// from before a share stopped showing location is never shown again for
/// one without it.
fn cleaned_keep(keep: Keep, level: StripLevel) -> Keep {
    let tag = |etag: String| {
        format!(
            "\"{}-{}\"",
            etag.trim_matches('"'),
            match level {
                StripLevel::Location => "nolocation",
                StripLevel::All => "bare",
            }
        )
    };
    match keep {
        Keep::Never => Keep::Never,
        Keep::Revalidated { etag } => Keep::Revalidated { etag: tag(etag) },
        // Only an owner's, who is never held back more than the URL asks.
        Keep::Versioned { etag } => Keep::Versioned { etag: tag(etag) },
    }
}

/// A video that can't be cleaned in place, remuxed with no metadata at all
/// as a public link's is. It has no length, so no ranges.
async fn remuxed(
    state: &PhotoRouteState,
    asset: &PhotoAsset,
    key: &FileKey,
    video: &PhotoFile,
) -> Response {
    match super::trim::cut(
        state.ingest.clone(),
        key,
        video,
        None,
        super::trim::Metadata::Strip,
    )
    .await
    {
        Ok(body) => (
            [
                (header::CONTENT_TYPE, HeaderValue::from_static("video/mp4")),
                (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            ],
            body,
        )
            .into_response(),
        Err(error) => {
            tracing::error!(work = %asset.work_id, %error, "photos: remuxing a video to clean it failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// A still that can't be cleaned in place, as its preview: a JPEG made
/// from its pixels alone, named for what it is.
async fn rendered(
    state: &PhotoRouteState,
    asset: &PhotoAsset,
    key: &FileKey,
    request: &HeaderMap,
) -> Response {
    let kind = if asset.edit.as_ref().is_some_and(|e| e.rendition.is_some()) {
        PhotoDerivativeKind::EditedPreview
    } else {
        PhotoDerivativeKind::Preview
    };
    let (reader, format, path) = match open_picture(state, asset, key, kind, false).await {
        Ok(found) => found,
        Err(status) => return status.into_response(),
    };
    let keep = if asset.locked {
        Keep::Never
    } else {
        Keep::file(&path)
    };
    let mut response = serve_sealed(reader, format.mime(), keep, request);
    let title = state
        .storage
        .get_work(asset.work_id)
        .await
        .ok()
        .flatten()
        .map(|work| work.title)
        .unwrap_or_default();
    let stem: String = title
        .rsplit_once('.')
        .map_or(title.as_str(), |(stem, _)| stem)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_ ".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = if stem.trim().is_empty() {
        "photo".to_string()
    } else {
        stem
    };
    if let Ok(value) = HeaderValue::from_str(&format!("inline; filename=\"{stem}.jpg\"")) {
        response
            .headers_mut()
            .insert(header::CONTENT_DISPOSITION, value);
    }
    response
}
