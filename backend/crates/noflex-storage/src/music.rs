// SPDX-License-Identifier: AGPL-3.0-only

//! What a music library's tags say beyond a work's own columns: an album's
//! release, a track's credits and loudness tags. Artists, albums and tracks
//! are [`crate::Work`]s (`Artist` → `Album` → `Track`); these are their
//! subtype rows.

use std::{collections::HashMap, sync::Arc};

use async_graphql::{
    Enum, SimpleObject,
    dataloader::{DataLoader, Loader},
};
use noflex_core::WorkId;
use serde::{Deserialize, Serialize};

use crate::{Storage, StorageError};

/// What sort of release an album is, from MusicBrainz's release types as
/// taggers write them. A secondary type (live, compilation, soundtrack,
/// remix) outranks the primary one, since that's what a listener sorts by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum AlbumType {
    #[default]
    Album,
    Ep,
    Single,
    Compilation,
    Live,
    Soundtrack,
    Remix,
    Other,
}

impl AlbumType {
    /// The stored spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Album => "album",
            Self::Ep => "ep",
            Self::Single => "single",
            Self::Compilation => "compilation",
            Self::Live => "live",
            Self::Soundtrack => "soundtrack",
            Self::Remix => "remix",
            Self::Other => "other",
        }
    }

    /// The type a stored spelling names; anything unknown is [`Self::Other`].
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text {
            "album" => Self::Album,
            "ep" => Self::Ep,
            "single" => Self::Single,
            "compilation" => Self::Compilation,
            "live" => Self::Live,
            "soundtrack" => Self::Soundtrack,
            "remix" => Self::Remix,
            _ => Self::Other,
        }
    }

    /// The type a `releasetype` tag names, like `album; compilation` or
    /// `album/live`. Absent or unrecognised is [`Self::Album`].
    #[must_use]
    pub fn from_release_type(tag: &str) -> Self {
        let parts: Vec<String> = tag
            .split([';', '/', ','])
            .map(|part| part.trim().to_ascii_lowercase())
            .filter(|part| !part.is_empty())
            .collect();
        let has = |name: &str| parts.iter().any(|part| part == name);
        if has("live") {
            Self::Live
        } else if has("soundtrack") {
            Self::Soundtrack
        } else if has("compilation") {
            Self::Compilation
        } else if has("remix") {
            Self::Remix
        } else if has("ep") {
            Self::Ep
        } else if has("single") {
            Self::Single
        } else if parts.is_empty() || has("album") {
            Self::Album
        } else {
            Self::Other
        }
    }
}

/// An album's release, as its tracks' tags give it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct MusicAlbum {
    /// The album artist as credited, like "Simon & Garfunkel"; the album's
    /// parent work is that artist.
    pub artist_credit: String,
    pub album_type: AlbumType,
    /// Various artists, under the "Various Artists" artist.
    pub compilation: bool,
    /// When the release first came out, where the album's `year` is a
    /// reissue's.
    pub original_year: Option<i32>,
    pub label: Option<String>,
    pub catalog_number: Option<String>,
}

/// ReplayGain as a file's tags carry it: gains in dB, peaks as linear
/// amplitude (1.0 is full scale).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, SimpleObject)]
pub struct ReplayGainTags {
    pub track_gain_db: Option<f64>,
    pub track_peak: Option<f64>,
    pub album_gain_db: Option<f64>,
    pub album_peak: Option<f64>,
}

impl ReplayGainTags {
    /// Whether any value is present.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.track_gain_db.is_none()
            && self.track_peak.is_none()
            && self.album_gain_db.is_none()
            && self.album_peak.is_none()
    }
}

/// A track's tags beyond its work's columns. Its disc is the work's
/// `parent_index`, its number `index_number`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct MusicTrack {
    #[graphql(skip)]
    pub work_id: WorkId,
    /// The performers as credited, like "Daft Punk feat. Pharrell Williams".
    pub artist_credit: String,
    pub disc_total: Option<u32>,
    pub track_total: Option<u32>,
    pub composer: Option<String>,
    pub isrc: Option<String>,
    pub bpm: Option<f64>,
    /// As tagged, like `Am` or `8A`.
    pub musical_key: Option<String>,
    /// From the file's tags; the server's own analysis outranks it.
    pub replay_gain: ReplayGainTags,
    /// Lyrics are embedded in the file or kept beside it.
    pub has_lyrics: bool,
}

/// How a performer is credited on a track.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum CreditRole {
    #[default]
    Main,
    /// Credited after "feat." or "with".
    Featured,
}

impl CreditRole {
    /// The stored spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Featured => "featured",
        }
    }

    /// The role a stored spelling names; anything unknown is [`Self::Main`].
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text {
            "featured" => Self::Featured,
            _ => Self::Main,
        }
    }
}

/// One performer of a track, in credit order: an `Artist` work of the
/// track's library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TrackArtist {
    pub artist: WorkId,
    pub role: CreditRole,
}

/// A performer credit as clients see it.
#[derive(Debug, Clone, SimpleObject)]
pub struct ArtistCredit {
    pub artist: crate::Work,
    pub role: CreditRole,
}

#[async_graphql::ComplexObject]
impl MusicTrack {
    /// Who performs the track, in credit order. Artists the caller can't see
    /// are left out.
    #[graphql(complexity = 5)]
    async fn artists(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<ArtistCredit>> {
        let user = crate::access::request_user(ctx)?;
        let credits = MusicLoader::from_context(ctx)?
            .load_one(TrackArtistsKey(self.work_id))
            .await?
            .unwrap_or_default();
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let internal = |e: StorageError| {
            tracing::error!(track = %self.work_id, error = %e, "track artists lookup failed");
            async_graphql::Error::new("storage error")
        };
        let ids: Vec<WorkId> = credits.iter().map(|c| c.artist).collect();
        let visible = storage
            .accessible_work_ids(user.user_id, &ids)
            .await
            .map_err(internal)?;
        let works = storage.get_works(&visible).await.map_err(internal)?;
        Ok(credits
            .into_iter()
            .filter_map(|credit| {
                works
                    .iter()
                    .find(|w| w.id == credit.artist)
                    .map(|w| ArtistCredit {
                        artist: w.clone(),
                        role: credit.role,
                    })
            })
            .collect())
    }
}

/// A track a listener played in some window, and how much.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listened {
    pub track: WorkId,
    pub plays: u32,
    pub listened_ms: i64,
}

/// One listen to a track's end, as the listen log keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MusicListen {
    pub track: WorkId,
    pub listened_at: time::OffsetDateTime,
    /// How long it was heard for.
    pub listened_ms: i64,
}

/// How often something was listened to in a window, and for how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListenCount<K> {
    pub key: K,
    pub listens: u32,
    pub listened_ms: i64,
}

/// What a listener heard most in a window, most listens first (then
/// longest), from the listen log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListeningTops {
    pub tracks: Vec<ListenCount<WorkId>>,
    /// By the track's album.
    pub albums: Vec<ListenCount<WorkId>>,
    /// By the track's first credited performer.
    pub artists: Vec<ListenCount<WorkId>>,
    /// By the `genre` tags on the track or its album; a listen counts once
    /// for each genre either carries.
    pub genres: Vec<ListenCount<noflex_core::TagId>>,
}

/// A track's subtype row.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct MusicTrackKey(pub(crate) WorkId);

/// An album's subtype row.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct MusicAlbumKey(pub(crate) WorkId);

/// A track's credits.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TrackArtistsKey(pub(crate) WorkId);

/// Batches an album's worth of tracks' music rows into one read each.
pub struct MusicLoader {
    storage: Arc<dyn Storage>,
}

impl MusicLoader {
    /// Loads through `storage`; install with [`DataLoader::new`].
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self { storage }
    }

    pub(crate) fn from_context<'a>(
        ctx: &'a async_graphql::Context<'_>,
    ) -> async_graphql::Result<&'a DataLoader<Self>> {
        ctx.data::<DataLoader<Self>>()
            .map_err(|_| async_graphql::Error::new("music loader not configured"))
    }
}

fn batch_error(field: &str, error: StorageError) -> async_graphql::Error {
    use async_graphql::ErrorExtensions;
    tracing::error!(field, %error, "music batch failed");
    async_graphql::Error::new("internal server error")
        .extend_with(|_, ext| ext.set("code", "INTERNAL"))
}

impl Loader<MusicTrackKey> for MusicLoader {
    type Value = MusicTrack;
    type Error = async_graphql::Error;

    async fn load(
        &self,
        keys: &[MusicTrackKey],
    ) -> Result<HashMap<MusicTrackKey, Self::Value>, Self::Error> {
        let ids: Vec<_> = keys.iter().map(|k| k.0).collect();
        Ok(self
            .storage
            .music_tracks(&ids)
            .await
            .map_err(|e| batch_error("musicTrack", e))?
            .into_iter()
            .map(|(id, track)| (MusicTrackKey(id), track))
            .collect())
    }
}

impl Loader<MusicAlbumKey> for MusicLoader {
    type Value = MusicAlbum;
    type Error = async_graphql::Error;

    async fn load(
        &self,
        keys: &[MusicAlbumKey],
    ) -> Result<HashMap<MusicAlbumKey, Self::Value>, Self::Error> {
        let ids: Vec<_> = keys.iter().map(|k| k.0).collect();
        Ok(self
            .storage
            .music_albums(&ids)
            .await
            .map_err(|e| batch_error("musicAlbum", e))?
            .into_iter()
            .map(|(id, album)| (MusicAlbumKey(id), album))
            .collect())
    }
}

impl Loader<TrackArtistsKey> for MusicLoader {
    type Value = Vec<TrackArtist>;
    type Error = async_graphql::Error;

    async fn load(
        &self,
        keys: &[TrackArtistsKey],
    ) -> Result<HashMap<TrackArtistsKey, Self::Value>, Self::Error> {
        let ids: Vec<_> = keys.iter().map(|k| k.0).collect();
        Ok(self
            .storage
            .track_artists(&ids)
            .await
            .map_err(|e| batch_error("artists", e))?
            .into_iter()
            .map(|(id, credits)| (TrackArtistsKey(id), credits))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_types_prefer_the_secondary_type() {
        assert_eq!(
            AlbumType::from_release_type("album; compilation"),
            AlbumType::Compilation
        );
        assert_eq!(AlbumType::from_release_type("Album/Live"), AlbumType::Live);
        assert_eq!(AlbumType::from_release_type("single"), AlbumType::Single);
        assert_eq!(AlbumType::from_release_type("EP"), AlbumType::Ep);
        assert_eq!(AlbumType::from_release_type(""), AlbumType::Album);
        assert_eq!(AlbumType::from_release_type("broadcast"), AlbumType::Other);
    }
}
