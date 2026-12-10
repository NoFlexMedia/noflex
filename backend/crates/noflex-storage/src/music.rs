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
pub use noflex_core::AlbumType;
use noflex_core::WorkId;
use serde::{Deserialize, Serialize};

use crate::{Storage, StorageError};

/// An album's release, as its tracks' tags give it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct MusicAlbum {
    /// The album artist as credited, like "Simon & Garfunkel"; the album's
    /// parent work is that artist.
    pub artist_credit: String,
    pub album_type: AlbumType,
    /// Whether the files' tags say `album_type`. When they don't, writing
    /// the album keeps a type a metadata provider gave it
    /// ([`Storage::set_provider_album_type`](crate::Storage::set_provider_album_type)).
    #[graphql(skip)]
    pub album_type_tagged: bool,
    /// Various artists, under the "Various Artists" artist.
    pub compilation: bool,
    /// When the release first came out, where the album's `year` is a
    /// reissue's.
    pub original_year: Option<i32>,
    pub label: Option<String>,
    pub catalog_number: Option<String>,
    /// What makes albums editions of one release (an original, its deluxe,
    /// its remaster): albums sharing any of these are. Opaque; see
    /// [`edition_keys`]. Read through `Work.musicAlbum`, and empty elsewhere.
    #[serde(skip)]
    pub edition_keys: Vec<String>,
    /// The album's work and its artist's, set with `edition_keys`.
    #[graphql(skip)]
    #[serde(skip)]
    pub work_id: Option<WorkId>,
    #[graphql(skip)]
    #[serde(skip)]
    pub artist_id: Option<WorkId>,
}

/// The namespace the scanner keeps an album's MusicBrainz release group in,
/// from its files' tags: the one id every edition of a release shares.
pub const RELEASE_GROUP: &str = "musicbrainz-release-group";

/// Words that, in a bracketed or dashed suffix, name an edition rather than
/// a different record: "(Deluxe Edition)", "[Remastered 2011]", "- 2009
/// Remaster".
const EDITION_WORDS: &[&str] = &[
    "deluxe",
    "remaster",
    "remastered",
    "remasters",
    "edition",
    "expanded",
    "anniversary",
    "bonus",
    "special",
    "collector",
    "collectors",
    "legacy",
    "reissue",
    "version",
    "mono",
    "stereo",
    "explicit",
    "clean",
    "limited",
];

fn names_an_edition(suffix: &str) -> bool {
    suffix
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| EDITION_WORDS.contains(&word.to_lowercase().as_str()))
}

/// `title` as every edition of its release reads: lowercase, without the
/// suffixes that name an edition, so "Rumours (Super Deluxe)" and "Rumours
/// [2004 Remaster]" are both "rumours". "Live at Leeds" keeps its words: only
/// a bracketed or dashed suffix naming an edition goes.
#[must_use]
pub fn edition_title(title: &str) -> String {
    let mut rest = title.trim();
    loop {
        let stripped = if let Some(close) = rest.chars().last().filter(|c| matches!(c, ')' | ']')) {
            let open = if close == ')' { '(' } else { '[' };
            rest.rfind(open)
                .filter(|&at| at > 0 && names_an_edition(&rest[at..]))
                .map(|at| &rest[..at])
        } else {
            rest.rfind(" - ")
                .filter(|&at| at > 0 && names_an_edition(&rest[at..]))
                .map(|at| &rest[..at])
        };
        match stripped {
            Some(shorter) => rest = shorter.trim_end(),
            None => break,
        }
    }
    rest.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The [`MusicAlbum::edition_keys`] of `album`: its release group where the
/// tags give one, and its artist with its [`edition_title`].
#[must_use]
pub fn edition_keys(album: &crate::Work) -> Vec<String> {
    let group = album
        .external_ids
        .iter()
        .find(|id| id.namespace == RELEASE_GROUP)
        .map(|id| format!("group:{}", id.value));
    let titled = album
        .parent_id
        .map(|artist| format!("title:{artist}:{}", edition_title(&album.title)));
    group.into_iter().chain(titled).collect()
}

#[async_graphql::ComplexObject]
impl MusicAlbum {
    /// The other editions of this album's release the caller can see (an
    /// original and its deluxe or remaster): albums sharing one of its
    /// `editionKeys`, by its artist or under its release group, earliest
    /// first. Empty outside `Work.musicAlbum`.
    #[graphql(complexity = "10 + 20 * child_complexity")]
    async fn other_editions(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<crate::Work>> {
        let Some(id) = self.work_id else {
            return Ok(Vec::new());
        };
        let user = crate::access::request_user(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let internal = |e: StorageError| {
            tracing::error!(album = %id, error = %e, "other editions lookup failed");
            async_graphql::Error::new("storage error")
        };
        let mut candidates = Vec::new();
        if let Some(artist) = self.artist_id {
            candidates.extend(
                storage
                    .list_works(&crate::query::ListWorksQuery {
                        access_user_id: Some(user.user_id),
                        parent: Some(artist),
                        kinds: vec![noflex_core::WorkKind::Album],
                        limit: 500,
                        ..Default::default()
                    })
                    .await
                    .map_err(internal)?
                    .items,
            );
        }
        for key in &self.edition_keys {
            let Some(group) = key.strip_prefix("group:") else {
                continue;
            };
            let found: Vec<crate::Work> = storage
                .works_by_external_id(&noflex_core::ExternalId::new(RELEASE_GROUP, group))
                .await
                .map_err(internal)?
                .into_iter()
                .filter(|w| w.kind == noflex_core::WorkKind::Album)
                .collect();
            let ids: Vec<WorkId> = found.iter().map(|w| w.id).collect();
            let visible = storage
                .accessible_work_ids(user.user_id, &ids)
                .await
                .map_err(internal)?;
            candidates.extend(found.into_iter().filter(|w| visible.contains(&w.id)));
        }
        let mut seen = std::collections::HashSet::from([id]);
        let mut editions: Vec<crate::Work> = candidates
            .into_iter()
            .filter(|w| {
                edition_keys(w)
                    .iter()
                    .any(|key| self.edition_keys.contains(key))
                    && seen.insert(w.id)
            })
            .collect();
        editions.sort_by(|a, b| {
            a.year
                .unwrap_or(i32::MAX)
                .cmp(&b.year.unwrap_or(i32::MAX))
                .then_with(|| a.title.len().cmp(&b.title.len()))
                .then_with(|| a.title.cmp(&b.title))
        });
        Ok(editions)
    }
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
    /// It has lyrics: embedded in the file, kept beside it, or found online
    /// ([`OnlineLyrics`]). Writes record only the files' own.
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
    fn an_edition_suffix_goes_and_a_title_keeps_its_words() {
        for title in [
            "Rumours",
            "Rumours (Super Deluxe)",
            "Rumours [2004 Remaster]",
            "Rumours - 2013 Remaster",
            "RUMOURS  (Deluxe Edition) [Remastered]",
        ] {
            assert_eq!(edition_title(title), "rumours", "{title}");
        }
        assert_eq!(
            edition_title("Live at Leeds (Live)"),
            "live at leeds (live)"
        );
        assert_eq!(edition_title("Help!"), "help!");
        assert_eq!(
            edition_title("(What's the Story) Morning Glory?"),
            "(what's the story) morning glory?"
        );
        assert_eq!(edition_title("The Special"), "the special", "only a suffix");
    }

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

/// How far music's background analyses have got across every library:
/// how many tracks, and track files, there are, and how many each sweep has
/// a current result for (of the bytes the file has now).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, SimpleObject)]
pub struct MusicAnalysisCounts {
    pub tracks: u64,
    /// Every file of every track; loudness and waveforms are per file.
    pub track_files: u64,
    /// Files with a loudness measurement.
    pub loudness_measured: u64,
    /// Files with a waveform.
    pub waveforms_read: u64,
    /// Tracks the sound model has heard, by any model.
    pub sonic_analysed: u64,
}

/// What a library holds, for an app syncing it: its tracks, and when a work
/// in it last arrived or changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LibraryContents {
    pub library: noflex_core::LibraryId,
    pub tracks: u64,
    pub changed_at: Option<time::OffsetDateTime>,
}

/// What online lyrics providers answered for a track whose files carry
/// none, kept so they're asked once: the words and whom to credit, or
/// that none had any, and when to ask again.
#[derive(Debug, Clone, PartialEq)]
pub struct OnlineLyrics {
    pub work_id: WorkId,
    /// The plugin that answered; `None` when no provider had words for it.
    pub provider: Option<String>,
    /// LRC when `synced`, plain lines otherwise.
    pub text: Option<String>,
    pub synced: bool,
    /// A provider said the track has no words.
    pub instrumental: bool,
    pub source: Option<noflex_core::providers::TextSource>,
    pub fetched_at: time::OffsetDateTime,
    /// When to ask the providers again; `None` while the answer stands.
    pub retry_at: Option<time::OffsetDateTime>,
}
