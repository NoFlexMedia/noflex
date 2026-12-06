// SPDX-License-Identifier: AGPL-3.0-only

//! A photo's video as the stream stack plays it: who may play it, which of
//! its files to choose between with what each was probed as, and the file
//! lent to ffmpeg for as long as a transcode runs.
//!
//! A viewer may play what the photo access rules show them, asked again on
//! every request a session serves ([`PhotoStreams::allowed`]): its owner,
//! an album member or a partner, or whoever holds a public link, for what
//! that link shows. A locked video plays only from the session holding its
//! Locked Folder open, and its lease stops reading the moment that folder
//! locks. No one else, administrators included, plays one.

use std::sync::Arc;

use noflex_core::{MediaFileId, WorkId};
use noflex_graphql::{PhotoViewer, PlaybackError};
use noflex_storage::{
    PhotoAsset, PhotoFile, PhotoFileOrigin, PhotoFileRole, PhotoMedia, PhotoTrim,
};
use noflex_transcoder::ProbeReport;
use serde::Deserialize as _;
use time::OffsetDateTime;

use super::{
    files::FileKey,
    ingest::{Ingest, IngestError},
    loopback::Lease,
    video,
};

/// One of a video's files the stream stack may play, with its probe.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub file: PhotoFile,
    pub probe: ProbeReport,
}

/// A video a viewer may play now, and the files it could be played from.
pub struct PhotoSource {
    pub asset: PhotoAsset,
    key: FileKey,
    /// Best source first: the original while it's kept, then its copy,
    /// then a clip cut out of its still.
    pub candidates: Vec<Candidate>,
}

impl PhotoSource {
    /// Its owner's trim, when it has one.
    pub fn trim(&self) -> Option<PhotoTrim> {
        self.asset.edit.as_ref().and_then(|edit| edit.recipe.trim)
    }
}

/// What lets the stream stack play photos' videos.
pub struct PhotoStreams {
    ingest: Arc<Ingest>,
}

impl PhotoStreams {
    pub fn new(ingest: Arc<Ingest>) -> Self {
        Self { ingest }
    }

    /// Whether `viewer` may play `work` now: what a session asks before
    /// each playlist or segment it serves.
    pub async fn allowed(&self, viewer: PhotoViewer, work: WorkId) -> bool {
        match self.asset_for(viewer, work).await {
            Ok(asset) => match viewer {
                PhotoViewer::User { user, login } if asset.locked => self
                    .ingest
                    .unlocks()
                    .key(user, login, asset.library_id)
                    .is_some(),
                _ => true,
            },
            Err(_) => false,
        }
    }

    /// `work`, if `viewer` may see it, locked or not.
    async fn asset_for(
        &self,
        viewer: PhotoViewer,
        work: WorkId,
    ) -> Result<PhotoAsset, PlaybackError> {
        let storage = self.ingest.storage();
        match viewer {
            PhotoViewer::User { user, .. } => {
                let asset = storage
                    .get_photo_asset(work)
                    .await?
                    .ok_or(PlaybackError::MediaNotFound)?;
                // A locked video is no one's to the access predicate; its
                // owner reaches it only from a session holding its folder open.
                let sees = if asset.locked {
                    asset.owner_id == user
                } else {
                    storage.user_can_access_work(user, work).await?
                };
                sees.then_some(asset).ok_or(PlaybackError::MediaNotFound)
            }
            PhotoViewer::Link(link) => {
                let live = storage
                    .get_share_link(link)
                    .await?
                    .is_some_and(|shared| shared.live_at(OffsetDateTime::now_utc()));
                if !live {
                    return Err(PlaybackError::MediaNotFound);
                }
                storage
                    .share_link_asset(link, work)
                    .await?
                    .filter(|asset| !asset.locked)
                    .ok_or(PlaybackError::MediaNotFound)
            }
        }
    }

    /// The video `work`, or its `motion` clip, as `viewer` may play it.
    ///
    /// # Errors
    /// [`PlaybackError::MediaNotFound`] when they may not see it or it has no
    /// such video, [`PlaybackError::Locked`] for a locked one whose folder
    /// their session doesn't hold open.
    pub async fn open(
        &self,
        viewer: PhotoViewer,
        work: WorkId,
        motion: bool,
    ) -> Result<PhotoSource, PlaybackError> {
        let asset = self.asset_for(viewer, work).await?;
        // A link shows a video, never a still's clip.
        let shows = match (viewer, motion) {
            (_, false) => asset.media == PhotoMedia::Video,
            (PhotoViewer::User { .. }, true) => asset.has_motion,
            (PhotoViewer::Link(_), true) => false,
        };
        if !shows {
            return Err(PlaybackError::MediaNotFound);
        }
        let key = match viewer {
            PhotoViewer::User { user, login } => self.ingest.asset_key(&asset, user, login).await,
            // A link never shows a locked video, so this is the library's key.
            PhotoViewer::Link(_) => self.ingest.library_key(asset.library_id).await,
        }
        .map_err(|error| match error {
            IngestError::Locked => PlaybackError::Locked,
            error => PlaybackError::Internal(error.into()),
        })?;
        let role = if motion {
            PhotoFileRole::Motion
        } else {
            PhotoFileRole::Primary
        };
        let files = self.ingest.storage().photo_files(work).await?;
        let mut candidates = Vec::new();
        for origin in [
            PhotoFileOrigin::Upload,
            PhotoFileOrigin::Optimized,
            PhotoFileOrigin::Extracted,
        ] {
            for file in files
                .iter()
                .filter(|f| f.role == role && f.origin == origin && f.mime.starts_with("video/"))
            {
                match self.probe(&asset, &key, file).await {
                    Ok(probe) => candidates.push(Candidate {
                        file: file.clone(),
                        probe,
                    }),
                    Err(error) => {
                        tracing::warn!(%work, file = %file.media_file_id, %error, "photos: a video's file can't be probed to play");
                    }
                }
            }
        }
        if candidates.is_empty() {
            return Err(PlaybackError::MediaNotFound);
        }
        Ok(PhotoSource {
            asset,
            key,
            candidates,
        })
    }

    /// What `file` was probed as: kept since its pictures or copy were
    /// made, or probed now and kept.
    async fn probe(
        &self,
        asset: &PhotoAsset,
        key: &FileKey,
        file: &PhotoFile,
    ) -> anyhow::Result<ProbeReport> {
        let storage = self.ingest.storage();
        if let Some(media) = storage.media_file_by_id(file.media_file_id).await?
            && let Ok(probe) = ProbeReport::deserialize(&media.probe.0)
            && probe.video.is_some()
        {
            return Ok(probe);
        }
        let lease = self.ingest.lend(key, file).await?;
        let probed = video::probe_video(self.ingest.ffprobe(), &lease).await?;
        if let Err(error) = storage
            .record_photo_file_probe(file.media_file_id, &probed.stored())
            .await
        {
            tracing::warn!(work = %asset.work_id, %error, "photos: keeping a video's probe failed");
        }
        Ok(probed.report)
    }

    /// Lend `file` of `source` to ffmpeg for as long as the lease lives:
    /// a locked video's only while `viewer`'s session holds its folder
    /// open.
    pub async fn lend(
        &self,
        source: &PhotoSource,
        file: MediaFileId,
        viewer: PhotoViewer,
    ) -> Result<Lease, PlaybackError> {
        let file = source
            .candidates
            .iter()
            .find(|c| c.file.media_file_id == file)
            .map(|c| &c.file)
            .ok_or(PlaybackError::MediaNotFound)?;
        let lent = match viewer {
            PhotoViewer::User { user, login } if source.asset.locked => {
                let (unlocks, library) = (self.ingest.unlocks().clone(), source.asset.library_id);
                self.ingest
                    .lend_while(
                        &source.key,
                        file,
                        Arc::new(move || unlocks.key(user, login, library).is_some()),
                    )
                    .await
            }
            _ => self.ingest.lend(&source.key, file).await,
        };
        lent.map_err(|error| PlaybackError::Internal(error.into()))
    }
}
