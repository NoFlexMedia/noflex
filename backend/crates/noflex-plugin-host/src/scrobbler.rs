// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{MediaFileId, UserId, WorkId, events::DomainEvent};
use noflex_storage::{Storage, domain::Work};
use uuid::Uuid;

use crate::{
    bindings::event_consumer::noflex::plugin::types as wit, events::envelope,
    registry::to_wit_kind_id,
};

/// One playback-derived occurrence before storage enrichment.
pub(crate) struct Occurrence {
    pub(crate) user: UserId,
    work: WorkId,
    media_file: Option<MediaFileId>,
    title: String,
    action: wit::ScrobbleAction,
    position_ms: Option<u64>,
}

impl Occurrence {
    /// A session stop carries no position. Wait for progress-at-stop;
    /// a stop without a position means the title was marked played.
    pub(crate) fn from_event(event: &DomainEvent) -> Option<Self> {
        use wit::ScrobbleAction::{Paused, Started, Stopped};
        let (user, work, title, media_file, action, position_ms) = match event {
            DomainEvent::PlaybackStarted {
                user,
                work,
                title,
                media_file,
            } => (user, work, title, Some(*media_file), Started, None),
            DomainEvent::PlaybackPaused {
                user,
                work,
                title,
                media_file,
                position_ms,
            } => (
                user,
                work,
                title,
                Some(*media_file),
                Paused,
                Some(*position_ms),
            ),
            // Trakt resumes with another start.
            DomainEvent::PlaybackResumed {
                user,
                work,
                title,
                media_file,
                position_ms,
            } => (
                user,
                work,
                title,
                Some(*media_file),
                Started,
                Some(*position_ms),
            ),
            DomainEvent::ProgressAtStop {
                user,
                work,
                title,
                position_ms,
            } => (user, work, title, None, Stopped, Some(*position_ms)),
            DomainEvent::WorkPlayed { user, work, title } => {
                (user, work, title, None, Stopped, None)
            }
            _ => return None,
        };
        Some(Self {
            user: *user,
            work: *work,
            media_file,
            title: title.clone(),
            action,
            position_ms,
        })
    }

    /// Resolve the payload once a linked recipient needs it. A deleted work
    /// no longer has enough information to scrobble.
    pub(crate) async fn enrich(
        &self,
        storage: &dyn Storage,
        id: Uuid,
    ) -> Option<wit::EventEnvelope> {
        let work = match storage.get_work(self.work).await {
            Ok(work) => work?,
            Err(e) => {
                tracing::warn!(work = %self.work, error = %e, "scrobble: work fetch failed");
                return None;
            }
        };
        if work.kind == noflex_core::WorkKind::Photo {
            return None;
        }
        let event = enrich(storage, &work, self).await;
        let scope = wit::EventScope {
            library: Some(work.library_id.to_string()),
            user: Some(event.user.clone()),
            work: Some(event.work.clone()),
            media_file: self.media_file.map(|file| file.to_string()),
            kind: Some(event.kind),
        };
        Some(envelope(id, scope, wit::EventPayload::Scrobble(event)))
    }
}

/// An episode's series and its season and episode numbers, as far as
/// storage knows them; `None` for anything but an episode.
pub(crate) async fn episode_place(
    storage: &dyn Storage,
    work: &Work,
) -> Option<(Option<Work>, Option<u32>, Option<u32>)> {
    if work.kind != noflex_core::model::WorkKind::Episode {
        return None;
    }
    let season = match work.parent_id {
        Some(id) => storage.get_work(id).await.ok().flatten(),
        None => None,
    };
    let series = match season.as_ref().and_then(|season| season.parent_id) {
        Some(id) => storage.get_work(id).await.ok().flatten(),
        None => None,
    };
    let season_number = work
        .parent_index
        .or_else(|| season.as_ref().and_then(|season| season.index_number));
    let number = |n: Option<i32>| n.and_then(|n| u32::try_from(n).ok());
    Some((series, number(season_number), number(work.index_number)))
}

fn wit_ids(work: &Work) -> Vec<wit::ExternalId> {
    work.external_ids
        .iter()
        .filter(|id| id.kind != noflex_core::model::ExternalIdKind::Custom)
        .map(|id| wit::ExternalId {
            kind: retag_kind_id(to_wit_kind_id(id.kind)),
            value: id.value.clone(),
        })
        .collect()
}

async fn enrich(storage: &dyn Storage, work: &Work, occ: &Occurrence) -> wit::ScrobbleEvent {
    let runtime_ms = match storage.editions_for_work(work.id).await {
        Ok(editions) => editions
            .iter()
            .find_map(|e| e.runtime_ms)
            .and_then(|ms| u64::try_from(ms).ok()),
        Err(e) => {
            tracing::warn!(work = %work.id, error = %e, "scrobble: editions fetch failed");
            None
        }
    };
    let (series, season_number, episode_number) =
        episode_place(storage, work).await.unwrap_or_default();
    wit::ScrobbleEvent {
        user: occ.user.to_string(),
        work: occ.work.to_string(),
        kind: work_kind_to_wit(work.kind),
        title: occ.title.clone(),
        year: work.year,
        external_ids: wit_ids(work),
        series_external_ids: series.as_ref().map(wit_ids).unwrap_or_default(),
        season_number,
        episode_number,
        action: occ.action,
        position_ms: occ.position_ms,
        runtime_ms,
    }
}

/// Translate the work kind without deriving authority from its payload.
pub(crate) fn work_kind_to_wit(k: noflex_core::model::WorkKind) -> wit::WorkKind {
    use noflex_core::model::WorkKind;
    match k {
        WorkKind::Movie => wit::WorkKind::Movie,
        WorkKind::Series => wit::WorkKind::Series,
        WorkKind::Season => wit::WorkKind::Season,
        WorkKind::Episode => wit::WorkKind::Episode,
        WorkKind::Album => wit::WorkKind::Album,
        WorkKind::Track => wit::WorkKind::Track,
        WorkKind::Artist => wit::WorkKind::Artist,
        WorkKind::AudioBook => wit::WorkKind::AudioBook,
        WorkKind::Photo => wit::WorkKind::Photo,
    }
}

fn retag_kind_id(k: crate::plugin_types::ExternalIdKind) -> wit::ExternalIdKind {
    use crate::plugin_types::ExternalIdKind as M;
    match k {
        M::Tmdb => wit::ExternalIdKind::Tmdb,
        M::Tvdb => wit::ExternalIdKind::Tvdb,
        M::Imdb => wit::ExternalIdKind::Imdb,
        M::MusicBrainzReleaseGroup => wit::ExternalIdKind::MusicBrainzReleaseGroup,
        M::MusicBrainzArtist => wit::ExternalIdKind::MusicBrainzArtist,
        M::MusicBrainzRecording => wit::ExternalIdKind::MusicBrainzRecording,
        M::AniDb => wit::ExternalIdKind::AniDb,
        M::Custom => wit::ExternalIdKind::Custom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transitions_distinguish_positionless_mark_played_from_progress_at_stop() {
        let user = UserId::new();
        let work = WorkId::new();
        let media_file = MediaFileId::new();
        let title = || "Alien".into();
        for (event, action, position, expected_file) in [
            (
                DomainEvent::PlaybackStarted {
                    user,
                    work,
                    title: title(),
                    media_file,
                },
                wit::ScrobbleAction::Started,
                None,
                Some(media_file),
            ),
            (
                DomainEvent::PlaybackPaused {
                    user,
                    work,
                    title: title(),
                    media_file,
                    position_ms: 61_000,
                },
                wit::ScrobbleAction::Paused,
                Some(61_000),
                Some(media_file),
            ),
            (
                DomainEvent::PlaybackResumed {
                    user,
                    work,
                    title: title(),
                    media_file,
                    position_ms: 61_000,
                },
                wit::ScrobbleAction::Started,
                Some(61_000),
                Some(media_file),
            ),
            (
                DomainEvent::ProgressAtStop {
                    user,
                    work,
                    title: title(),
                    position_ms: 42_000,
                },
                wit::ScrobbleAction::Stopped,
                Some(42_000),
                None,
            ),
            (
                DomainEvent::WorkPlayed {
                    user,
                    work,
                    title: title(),
                },
                wit::ScrobbleAction::Stopped,
                None,
                None,
            ),
        ] {
            let occurrence = Occurrence::from_event(&event).expect("playback-derived occurrence");
            assert_eq!(
                std::mem::discriminant(&occurrence.action),
                std::mem::discriminant(&action)
            );
            assert_eq!(occurrence.position_ms, position);
            assert_eq!(occurrence.media_file, expected_file);
        }
        assert!(
            Occurrence::from_event(&DomainEvent::PlaybackStopped {
                user,
                work,
                title: title(),
                media_file
            })
            .is_none()
        );
        assert!(
            Occurrence::from_event(&DomainEvent::UserStateImported {
                user,
                plugin: "trakt".into(),
                works: vec![work]
            })
            .is_none()
        );
    }
}
