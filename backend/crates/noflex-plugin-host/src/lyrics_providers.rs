// SPDX-License-Identifier: AGPL-3.0-only
//
// Online lyrics: asking the `lyrics` plugins about a track whose files carry
// none, in the administrator's provider order, and keeping the first answer
// with the track, or that none had any and when to ask again. A provider that
// can't answer now never costs the track what an earlier one found.

use std::sync::Arc;

use noflex_core::{WorkId, WorkKind, providers::TextSource};
use noflex_storage::{Storage, StorageError, music::OnlineLyrics};
use time::{Duration, OffsetDateTime};

use crate::{
    HookKind, MetadataService, ProviderError, integration_hooks::lyr, registry::to_wit_id,
    segment_providers::provider_error,
};

/// How long before asking again about a track no provider had words for:
/// someone may add them any day, but not every play.
const RETRY_UNKNOWN: Duration = Duration::days(7);
/// How long before asking again for a track only plain words were found
/// for, in case someone has timed them since.
const RETRY_UNTIMED: Duration = Duration::days(30);
/// How long a provider that failed is left before the track is asked about
/// again, when it said nothing of when.
const RETRY_FAILED: Duration = Duration::hours(1);

/// Why a track couldn't be asked about.
#[derive(Debug, thiserror::Error)]
pub enum LyricsFetchError {
    #[error("not a track")]
    NotATrack,
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Asks online lyrics providers about tracks and keeps their answers.
pub struct LyricsProviders {
    storage: Arc<dyn Storage>,
    metadata: Arc<MetadataService>,
}

impl LyricsProviders {
    pub fn new(storage: Arc<dyn Storage>, metadata: Arc<MetadataService>) -> Self {
        Self { storage, metadata }
    }

    /// Whether any lyrics provider is loaded.
    pub fn any(&self) -> bool {
        self.metadata.has_exporters(HookKind::Lyrics)
    }

    /// Ask the providers about `track` now, best first, keep the first
    /// answer with words (or saying it has none), and record when to ask
    /// again. Every provider not knowing it replaces what was kept; a
    /// failure keeps a found answer and only moves when to ask.
    ///
    /// # Errors
    /// [`LyricsFetchError::NotATrack`] for anything but a track; storage
    /// failing.
    pub async fn fetch(&self, track: WorkId) -> Result<OnlineLyrics, LyricsFetchError> {
        let query = self.query_for(track).await?;
        let previous = self.storage.online_lyrics(track).await?;
        let now = OffsetDateTime::now_utc();
        let mut failed: Option<Duration> = None;
        for id in self
            .metadata
            .candidates(HookKind::Lyrics, WorkKind::Track, None)
            .await
        {
            let Some(plugin) = self.metadata.registry().get_plugin(&id) else {
                continue;
            };
            let answer = match plugin.call_lyrics(query.clone()).await {
                Ok(Ok(answer)) => answer,
                Ok(Err(e)) => {
                    match provider_error(e) {
                        ProviderError::NotFound => {}
                        ProviderError::RateLimited { retry_after_secs } => {
                            let wait = Duration::seconds(i64::from(retry_after_secs.max(60)));
                            failed = Some(failed.map_or(wait, |f| f.min(wait)));
                        }
                        error => {
                            tracing::debug!(plugin = %id, %track, %error, "lyrics fetch failed");
                            failed.get_or_insert(RETRY_FAILED);
                        }
                    }
                    continue;
                }
                Err(error) => {
                    tracing::debug!(plugin = %id, %track, %error, "lyrics fetch failed");
                    failed.get_or_insert(RETRY_FAILED);
                    continue;
                }
            };
            let Some(kept) = from_answer(track, &id.0, answer, now) else {
                continue;
            };
            self.storage.record_online_lyrics(&kept).await?;
            return Ok(kept);
        }
        let kept = match (failed, previous) {
            // A provider that failed may yet know it: keep what was found
            // and ask again later.
            (Some(wait), Some(previous)) => OnlineLyrics {
                retry_at: Some(now + wait),
                ..previous
            },
            (Some(wait), None) => miss(track, now, now + wait),
            (None, _) => miss(track, now, now + RETRY_UNKNOWN),
        };
        self.storage.record_online_lyrics(&kept).await?;
        Ok(kept)
    }

    async fn query_for(&self, track: WorkId) -> Result<lyr::LyricsQuery, LyricsFetchError> {
        let work = self
            .storage
            .get_work(track)
            .await?
            .filter(|w| w.kind == WorkKind::Track)
            .ok_or(LyricsFetchError::NotATrack)?;
        let artist = self
            .storage
            .music_tracks(&[track])
            .await?
            .remove(&track)
            .map(|t| t.artist_credit)
            .unwrap_or_default();
        let album = match work.parent_id {
            Some(parent) => self.storage.get_work(parent).await?.map(|a| a.title),
            None => None,
        };
        let duration_ms = self
            .storage
            .editions_for_work(track)
            .await?
            .iter()
            .find_map(|e| e.runtime_ms);
        Ok(lyr::LyricsQuery {
            title: work.title,
            artist,
            album,
            duration_ms,
            external_ids: work.external_ids.iter().map(to_wit_id).collect(),
        })
    }
}

fn miss(track: WorkId, now: OffsetDateTime, retry_at: OffsetDateTime) -> OnlineLyrics {
    OnlineLyrics {
        work_id: track,
        provider: None,
        text: None,
        synced: false,
        instrumental: false,
        source: None,
        fetched_at: now,
        retry_at: Some(retry_at),
    }
}

/// What to keep of `provider`'s answer: its timed words over its plain
/// ones, or that the track has none. `None` for an answer with neither, or
/// one whose credit names nobody.
fn from_answer(
    track: WorkId,
    provider: &str,
    answer: lyr::LyricsAnswer,
    now: OffsetDateTime,
) -> Option<OnlineLyrics> {
    let source = TextSource {
        name: answer.source.name,
        url: answer.source.url,
        license: answer.source.license,
        license_url: answer.source.license_url,
    }
    .sanitized()?;
    let words = |t: Option<String>| t.filter(|t| !t.trim().is_empty());
    let (text, synced) = match (words(answer.synced), words(answer.plain)) {
        (Some(synced), _) => (Some(synced), true),
        (None, Some(plain)) => (Some(plain), false),
        (None, None) if answer.instrumental => (None, false),
        (None, None) => return None,
    };
    let retry_at = (text.is_some() && !synced).then(|| now + RETRY_UNTIMED);
    Some(OnlineLyrics {
        work_id: track,
        provider: Some(provider.to_string()),
        text,
        synced,
        instrumental: answer.instrumental,
        source: Some(source),
        fetched_at: now,
        retry_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_types::TextSource as WitSource;

    fn answer(synced: Option<&str>, plain: Option<&str>, instrumental: bool) -> lyr::LyricsAnswer {
        lyr::LyricsAnswer {
            synced: synced.map(str::to_string),
            plain: plain.map(str::to_string),
            instrumental,
            source: WitSource {
                name: "Lyrics".into(),
                url: Some("https://lyrics.example".into()),
                license: None,
                license_url: None,
            },
        }
    }

    #[test]
    fn timed_words_win_and_plain_ones_are_asked_about_again() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let track = WorkId::new();
        let timed = from_answer(
            track,
            "p",
            answer(Some("[00:01.00] a"), Some("a"), false),
            now,
        )
        .unwrap();
        assert!(timed.synced && timed.retry_at.is_none());
        let plain = from_answer(track, "p", answer(Some(" "), Some("a"), false), now).unwrap();
        assert_eq!(plain.text.as_deref(), Some("a"));
        assert_eq!(plain.retry_at, Some(now + RETRY_UNTIMED));
        let instrumental = from_answer(track, "p", answer(None, None, true), now).unwrap();
        assert!(instrumental.instrumental && instrumental.text.is_none());
        assert_eq!(
            from_answer(track, "p", answer(None, Some(""), false), now),
            None
        );
    }
}
