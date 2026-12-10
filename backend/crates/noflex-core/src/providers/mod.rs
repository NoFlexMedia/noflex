// SPDX-License-Identifier: AGPL-3.0-only
//
// Domain provider traits use owned, serializable arguments. When a trait
// has a guest counterpart, the canonical WIT (`noflex-plugin-wit`) defines
// its wire contract. Event subscriptions and other runtime dispatch
// surfaces are defined by the host and WIT, not by these traits.
//
// Stability contract: every trait here is semver-stable. Method
// additions must be defaulted. Breaking changes ship as `FooProvider2` with
// a two-minor-version deprecation window for the old version.

pub mod auth;
pub mod embedder;
pub mod external_auth;
pub mod image;
pub mod metadata;
pub mod ratings;
pub mod resolver;
pub mod search;
pub mod subtitle;
pub mod user_link;

pub use auth::{AuthCredentials, AuthProvider, AuthVerdict};
pub use embedder::{EmbedRequest, EmbedResult, Embedder};
pub use external_auth::{ExternalAuthProvider, VerifiedIdentity};
pub use image::{ImageCandidate, ImageProvider};
pub use metadata::{
    BookDetails, BookSeries, ChapterMark, MetadataMatch, MetadataPayload, MetadataPerson,
    MetadataProvider, PersonDetails, SearchQuery, TextSource,
};
pub use ratings::{Rating, RatingsProvider, is_source_slug, rating_display, rating_source_info};
pub use resolver::{ItemResolver, ResolvedItem};
pub use search::{SearchHit, SearchProvider};
pub use subtitle::{SubtitleFile, SubtitleMatch, SubtitleProvider, SubtitleQuery};
pub use user_link::{LinkChallenge, UserLinkProvider, UserSecret};
