// SPDX-License-Identifier: AGPL-3.0-only

//! What a music library's tags say beyond a work's own columns: an album's
//! release, a track's credits and loudness tags. Artists, albums and tracks
//! are [`crate::Work`]s (`Artist` → `Album` → `Track`); these are their
//! subtype rows.

use async_graphql::{Enum, SimpleObject};
use noflex_core::WorkId;
use serde::{Deserialize, Serialize};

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
        let storage = ctx
            .data::<std::sync::Arc<dyn crate::Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let internal = |e: crate::StorageError| {
            tracing::error!(track = %self.work_id, error = %e, "track artists lookup failed");
            async_graphql::Error::new("storage error")
        };
        let credits = storage
            .track_artists(&[self.work_id])
            .await
            .map_err(internal)?
            .remove(&self.work_id)
            .unwrap_or_default();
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
