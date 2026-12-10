// SPDX-License-Identifier: AGPL-3.0-only

use async_graphql::SimpleObject;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{
    error::PluginResult,
    external_id::{ExternalId, ExternalIdView, IdSubject},
    ids::WorkId,
    model::{ImageKind, WorkKind},
    providers::ratings::Rating,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchQuery {
    pub title: String,
    pub year: Option<i32>,
    pub kind: WorkKind,
    /// Hints from the scanner (e.g., parsed folder path) to disambiguate matches.
    pub hints: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct MetadataMatch {
    #[graphql(skip)]
    pub external_id: ExternalId,
    /// What was searched for, which the id is read with.
    #[graphql(skip)]
    pub kind: WorkKind,
    pub title: String,
    pub year: Option<i32>,
    /// Confidence in [0.0, 1.0]. Below ~0.6 the scanner flags for manual review.
    pub confidence: f32,
    /// Provider id that produced this match (e.g. "tmdb", "tvdb", or a
    /// plugin id for WASM providers).
    pub provider: String,
}

#[async_graphql::ComplexObject]
impl MetadataMatch {
    /// The provider's id for the match, which `identifyWork` takes back.
    async fn external_id(&self, ctx: &async_graphql::Context<'_>) -> ExternalIdView {
        ExternalIdView::of(ctx, &self.external_id, IdSubject::Work(self.kind))
    }
}

/// How a provider is credited wherever its data or artwork shows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attribution {
    pub text: String,
    pub url: Option<String>,
    /// An SVG document, or PNG, JPEG, WebP or GIF bytes.
    pub logo: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetadataImage {
    pub kind: ImageKind,
    pub url: String,
    pub language: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetadataPerson {
    pub name: String,
    pub role: Option<String>,
    pub character: Option<String>,
    /// The provider's ids for the person, which its image hook answers with
    /// their photo and its `fetch-person` with their details.
    pub external_ids: Vec<ExternalId>,
    /// What the provider said of them in the same answer.
    #[serde(default)]
    pub details: PersonDetails,
}

/// What a provider knows of a person themselves, kept with them so it shows
/// after the provider is gone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonDetails {
    pub biography: Option<String>,
    /// ISO 8601: `YYYY`, `YYYY-MM` or `YYYY-MM-DD`.
    pub born: Option<String>,
    pub died: Option<String>,
    pub birthplace: Option<String>,
}

impl PersonDetails {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetadataPayload {
    pub external_ids: Vec<ExternalId>,
    pub title: String,
    pub sort_title: Option<String>,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub release_date: Option<String>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub runtime_ms: Option<i64>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub people: Vec<MetadataPerson>,
    pub images: Vec<MetadataImage>,
    /// The parental certificate ("PG-13").
    pub rating: Option<String>,
    /// The provider's own ratings, one per source.
    pub ratings: Vec<Rating>,
    /// ISO 639-1 code of the original language, when known.
    pub original_language: Option<String>,
    /// ISO 3166-1 alpha-2 codes of the countries of origin.
    pub origin_countries: Vec<String>,
    /// Thematic keywords ("heist", "time travel").
    pub keywords: Vec<String>,
    /// Production budget in US dollars, when known.
    pub budget_usd: Option<u64>,
    /// For a book or an audiobook.
    pub book: Option<BookDetails>,
    /// For a music album: its release type, kept only where the album's
    /// files don't tag one.
    pub album_type: Option<crate::AlbumType>,
}

/// One series a book belongs to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BookSeries {
    pub name: String,
    /// Its place in the series as the provider writes it ("3", "2.5").
    pub position: Option<String>,
    pub external_ids: Vec<ExternalId>,
}

/// One chapter of a recording, as a provider times it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterMark {
    pub title: String,
    pub start_ms: i64,
    pub length_ms: i64,
}

/// What a book's or an audiobook's payload carries beyond a film's. People
/// carry contributors with their `role`; `release_date` is the edition's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BookDetails {
    pub subtitle: Option<String>,
    pub series: Vec<BookSeries>,
    pub publisher: Option<String>,
    pub imprint: Option<String>,
    /// ISO 639-1.
    pub language: Option<String>,
    pub original_publication_date: Option<String>,
    pub edition_title: Option<String>,
    pub page_count: Option<u32>,
    pub abridged: Option<bool>,
    pub dramatized: bool,
    /// Timed for a recording [`Self::chapters_runtime_ms`] long.
    pub chapters: Vec<ChapterMark>,
    pub chapters_runtime_ms: Option<i64>,
    /// The publisher's sound before the first chapter's content and after
    /// the last, which a trimmed recording lacks.
    pub chapters_lead_in_ms: Option<i64>,
    pub chapters_lead_out_ms: Option<i64>,
}

#[async_trait]
pub trait MetadataProvider: Send + Sync {
    /// Stable identifier for this provider ("tmdb", "tvdb", "musicbrainz", ...).
    fn id(&self) -> &str;

    /// Which work kinds this provider can produce metadata for.
    fn supports(&self, kind: WorkKind) -> bool;

    /// How to credit this provider. Default asks for no credit.
    fn attribution(&self) -> Option<Attribution> {
        None
    }

    async fn search(&self, query: &SearchQuery) -> PluginResult<Vec<MetadataMatch>>;

    async fn fetch(&self, external_id: &ExternalId) -> PluginResult<MetadataPayload>;

    /// Optional: fetch metadata for the children of a work (seasons for a series,
    /// episodes for a season). Default returns empty so providers can opt out.
    async fn fetch_children(
        &self,
        _parent: &ExternalId,
        _parent_work: WorkId,
    ) -> PluginResult<Vec<MetadataPayload>> {
        Ok(Vec::new())
    }

    /// Optional: what the provider knows of a person it credited, by one of
    /// their ids. Default knows nobody.
    async fn fetch_person(&self, _id: &ExternalId) -> PluginResult<MetadataPerson> {
        Err(crate::PluginError::NotFound)
    }
}
