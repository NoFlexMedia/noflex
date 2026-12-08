// SPDX-License-Identifier: AGPL-3.0-only
//
// Titles outside the library, for viewers an administrator lets discover:
// lists, filtered browsing and the choices a filter offers, a title's
// details and seasons, a person's credits. Every title says
// whether the library holds it (for the caller), whether it's requested, and
// whether it's on the caller's watchlist, so clients mark them the same way.

use std::{collections::HashMap, hash::Hash, sync::Arc};

use async_graphql::{
    Context, Enum, InputObject, Object, SimpleObject,
    dataloader::{DataLoader, Loader},
};
use noflex_core::{ExternalId, ExternalIdView, IdSubject, UserId, Vocabulary, WorkKind};
use noflex_plugin_host::{
    catalog::{
        BrowseList, CatalogChoice, CatalogCollection, CatalogDetails, CatalogEpisode, CatalogError,
        CatalogItem, CatalogPerson, CatalogPersonDetails, CatalogSeason, ChoiceQuery, Facet,
        ImageRef, SortKey, TitleFilter,
    },
    image_tone::ImageTone as Tone,
    requests::{
        RequestService,
        lifecycle::{self, identity},
        policy,
    },
};
use noflex_storage::{RequestUser, Storage, domain::Work, requests::TitleMatch};

use crate::{
    access,
    error::{gql_err, internal},
    requests::{MediaRequestView, caller, image_url, service},
};

/// What signed discovery image URLs are for, so no other token opens one.
pub(crate) const IMAGE_PURPOSE: &str = "discover-image";

/// A list to browse.
#[derive(Enum, Clone, Copy, PartialEq, Eq)]
pub enum DiscoverList {
    TrendingToday,
    TrendingThisWeek,
    Popular,
    /// Not yet released, soonest first.
    Upcoming,
    /// In cinemas, or airing now.
    NowShowing,
    TopRated,
    /// Recommended for viewers of `id`.
    Recommended,
    /// Like `id`.
    Similar,
    /// Everything the person `id` is credited on.
    PersonCredits,
    /// The parts of the collection `id`.
    Collection,
    /// Titles matching `query`.
    Search,
    /// The titles `filter` lets through.
    Filtered,
}

/// How a filtered list is ordered.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiscoverSort {
    #[default]
    Popularity,
    Rating,
    /// A film's release, a series' first air date.
    ReleaseDate,
    Title,
}

/// Whether a title must carry every genre a filter names, or any one.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiscoverMatch {
    #[default]
    Any,
    All,
}

/// What a filter can name.
#[derive(Enum, Clone, Copy, PartialEq, Eq)]
pub enum DiscoverFacet {
    Genre,
    /// Production companies.
    Studio,
    /// Where a series airs or premieres.
    Network,
    Keyword,
    /// Where titles stream in the server's discovery region.
    StreamingService,
    /// ISO 639-1 original languages.
    Language,
    /// ISO 3166-1 regions the provider knows releases and streaming for.
    Region,
}

impl From<DiscoverFacet> for Facet {
    fn from(facet: DiscoverFacet) -> Self {
        match facet {
            DiscoverFacet::Genre => Self::Genre,
            DiscoverFacet::Studio => Self::Studio,
            DiscoverFacet::Network => Self::Network,
            DiscoverFacet::Keyword => Self::Keyword,
            DiscoverFacet::StreamingService => Self::StreamingService,
            DiscoverFacet::Language => Self::Language,
            DiscoverFacet::Region => Self::Region,
        }
    }
}

/// How much of a title the library holds for the caller.
#[derive(Enum, Clone, Copy, PartialEq, Eq)]
pub enum LibraryAvailability {
    None,
    Partial,
    Full,
}

impl From<lifecycle::Availability> for LibraryAvailability {
    fn from(availability: lifecycle::Availability) -> Self {
        match availability {
            lifecycle::Availability::None => Self::None,
            lifecycle::Availability::Partial => Self::Partial,
            lifecycle::Availability::Full => Self::Full,
        }
    }
}

fn catalog_error(e: CatalogError) -> async_graphql::Error {
    match e {
        CatalogError::NoProviders => async_graphql::Error::new("No discovery provider is set up"),
        CatalogError::NotFound => async_graphql::Error::new("Not found"),
        CatalogError::Provider { provider, error } => {
            tracing::warn!(%provider, %error, "discovery failed");
            async_graphql::Error::new("The discovery provider couldn’t answer; try again later")
        }
    }
}

/// The caller may browse titles outside the library.
async fn require_discovery(ctx: &Context<'_>) -> async_graphql::Result<()> {
    let user = caller(ctx).await?;
    let policy = service(ctx)?.policy_for(&user).await.map_err(gql_err)?;
    if policy.discover {
        Ok(())
    } else {
        Err(async_graphql::Error::new("Discovery is turned off for you"))
    }
}

/// The library's top-level work of `kind` carrying any of `ids`, if the
/// caller can see it.
pub(crate) async fn library_work(
    ctx: &Context<'_>,
    kind: WorkKind,
    ids: &[ExternalId],
) -> async_graphql::Result<Option<Work>> {
    let Ok(service) = service(ctx) else {
        return Ok(None);
    };
    let Some(id) = service.library_work(kind, ids).await else {
        return Ok(None);
    };
    let storage = ctx.data::<Arc<dyn Storage>>()?;
    let user = access::request_user(ctx)?;
    match storage.get_work(id).await.map_err(gql_err)? {
        Some(work) => access::visible_work(storage, user, work).await,
        None => Ok(None),
    }
}

/// The open request for a title the caller made or can see, if any.
pub(crate) async fn open_request(
    ctx: &Context<'_>,
    kind: WorkKind,
    ids: &[ExternalId],
) -> async_graphql::Result<Option<MediaRequestView>> {
    let ids = identity(noflex_core::external_id::vocabulary(ctx), ids);
    if ids.is_empty() {
        return Ok(None);
    }
    let storage = ctx.data::<Arc<dyn Storage>>()?;
    let user = access::request_user(ctx)?;
    let open = storage
        .open_media_requests(kind, &ids)
        .await
        .map_err(gql_err)?;
    for request in open {
        let mine = request.requested_by == Some(user.user_id)
            || storage
                .request_watchers(request.id)
                .await
                .map_err(gql_err)?
                .contains(&user.user_id);
        if user.is_admin || mine {
            return Ok(Some(MediaRequestView(request)));
        }
    }
    Ok(None)
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct DiscoverWorkKey(UserId, TitleMatch);

#[derive(Clone, PartialEq, Eq, Hash)]
struct DiscoverRequestKey(RequestUser, TitleMatch);

#[derive(Clone, PartialEq, Eq, Hash)]
struct DiscoverWatchlistKey(UserId, TitleMatch);

/// Batches selected title fields independently, without caching viewer state.
pub(crate) struct DiscoverLoader {
    storage: Arc<dyn Storage>,
}

impl DiscoverLoader {
    /// Install with [`DataLoader::new`] so reads aren't cached across requests.
    pub(crate) fn new(storage: Arc<dyn Storage>) -> Self {
        Self { storage }
    }
}

fn group_titles<'a, U: Eq + Hash>(
    keys: impl IntoIterator<Item = (U, &'a TitleMatch)>,
) -> HashMap<U, Vec<TitleMatch>> {
    let mut by_user: HashMap<_, Vec<_>> = HashMap::new();
    for (user, title) in keys {
        by_user.entry(user).or_default().push(title.clone());
    }
    by_user
}

impl Loader<DiscoverWorkKey> for DiscoverLoader {
    type Value = Work;
    type Error = async_graphql::Error;

    async fn load(
        &self,
        keys: &[DiscoverWorkKey],
    ) -> Result<HashMap<DiscoverWorkKey, Self::Value>, Self::Error> {
        let mut out = HashMap::new();
        for (user, titles) in group_titles(keys.iter().map(|key| (key.0, &key.1))) {
            let works = self
                .storage
                .visible_library_works_for_titles(user, &titles)
                .await
                .map_err(internal)?;
            out.extend(
                titles.into_iter().zip(works).filter_map(|(title, work)| {
                    work.map(|work| (DiscoverWorkKey(user, title), work))
                }),
            );
        }
        Ok(out)
    }
}

impl Loader<DiscoverRequestKey> for DiscoverLoader {
    type Value = MediaRequestView;
    type Error = async_graphql::Error;

    async fn load(
        &self,
        keys: &[DiscoverRequestKey],
    ) -> Result<HashMap<DiscoverRequestKey, Self::Value>, Self::Error> {
        let mut out = HashMap::new();
        for (user, titles) in group_titles(keys.iter().map(|key| (key.0, &key.1))) {
            let requests = self
                .storage
                .first_visible_open_requests_for_titles(user, &titles)
                .await
                .map_err(internal)?;
            out.extend(
                titles
                    .into_iter()
                    .zip(requests)
                    .filter_map(|(title, request)| {
                        request.map(|request| {
                            (DiscoverRequestKey(user, title), MediaRequestView(request))
                        })
                    }),
            );
        }
        Ok(out)
    }
}

impl Loader<DiscoverWatchlistKey> for DiscoverLoader {
    type Value = bool;
    type Error = async_graphql::Error;

    async fn load(
        &self,
        keys: &[DiscoverWatchlistKey],
    ) -> Result<HashMap<DiscoverWatchlistKey, Self::Value>, Self::Error> {
        let mut out = HashMap::new();
        for (user, titles) in group_titles(keys.iter().map(|key| (key.0, &key.1))) {
            let watchlisted = self
                .storage
                .watchlisted_titles(user, &titles)
                .await
                .map_err(internal)?;
            out.extend(
                titles
                    .into_iter()
                    .zip(watchlisted)
                    .map(|(title, yes)| (DiscoverWatchlistKey(user, title), yes)),
            );
        }
        Ok(out)
    }
}

/// A title outside the library, or in it.
pub struct DiscoverItem(pub CatalogItem);

impl DiscoverItem {
    fn title_match(&self, vocabulary: Option<&dyn Vocabulary>) -> TitleMatch {
        TitleMatch {
            kind: self.0.kind,
            ids: identity(vocabulary, &self.0.external_ids),
        }
    }
}

#[Object]
impl DiscoverItem {
    /// `MOVIE` or `SERIES`.
    async fn kind(&self) -> WorkKind {
        self.0.kind
    }
    /// The plugin that described it.
    async fn provider(&self) -> &str {
        &self.0.provider
    }
    /// Every id the provider knows it by, which `discoverTitle`,
    /// `requestMedia` and `addToWatchlist` take back.
    async fn external_ids(&self, ctx: &Context<'_>) -> Vec<ExternalIdView> {
        ExternalIdView::list(ctx, &self.0.external_ids, IdSubject::Work(self.0.kind))
    }
    async fn title(&self) -> &str {
        &self.0.title
    }
    async fn original_title(&self) -> Option<&str> {
        self.0.original_title.as_deref()
    }
    async fn year(&self) -> Option<i32> {
        self.0.year
    }
    async fn release_date(&self) -> Option<&str> {
        self.0.release_date.as_deref()
    }
    async fn overview(&self) -> Option<&str> {
        self.0.overview.as_deref()
    }
    async fn poster_url(&self, ctx: &Context<'_>) -> Option<String> {
        image_url(ctx, self.0.poster.as_ref())
    }
    async fn backdrop_url(&self, ctx: &Context<'_>) -> Option<String> {
        image_url(ctx, self.0.backdrop.as_ref())
    }
    /// Out of 10.
    async fn rating(&self) -> Option<f32> {
        self.0.rating
    }
    async fn genres(&self) -> &[String] {
        &self.0.genres
    }
    async fn original_language(&self) -> Option<&str> {
        self.0.original_language.as_deref()
    }
    /// For a person's credits: their role or character.
    async fn credit(&self) -> Option<&str> {
        self.0.credit.as_deref()
    }
    /// The library's work for it, when the caller can see one.
    async fn work(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Work>> {
        let Ok(service) = service(ctx) else {
            return Ok(None);
        };
        let title = TitleMatch {
            kind: self.0.kind,
            ids: service.title_identity(&self.0.external_ids),
        };
        if title.ids.is_empty() {
            return Ok(None);
        }
        let user = access::user(ctx)?;
        ctx.data::<DataLoader<DiscoverLoader>>()?
            .load_one(DiscoverWorkKey(user, title))
            .await
    }
    /// The open request for it the caller can see, if any.
    async fn request(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<MediaRequestView>> {
        let title = self.title_match(noflex_core::external_id::vocabulary(ctx));
        if title.ids.is_empty() {
            return Ok(None);
        }
        let user = access::request_user(ctx)?;
        ctx.data::<DataLoader<DiscoverLoader>>()?
            .load_one(DiscoverRequestKey(user, title))
            .await
    }
    /// Whether it's on the caller's watchlist.
    async fn on_watchlist(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        let title = self.title_match(noflex_core::external_id::vocabulary(ctx));
        if title.ids.is_empty() {
            return Ok(false);
        }
        let user = access::user(ctx)?;
        Ok(ctx
            .data::<DataLoader<DiscoverLoader>>()?
            .load_one(DiscoverWatchlistKey(user, title))
            .await?
            .unwrap_or(false))
    }
}

#[derive(SimpleObject)]
pub struct DiscoverPage {
    pub items: Vec<DiscoverItem>,
    pub page: u32,
    pub total_pages: u32,
    /// How many titles the whole list holds, when the provider says.
    pub total_results: Option<u32>,
}

impl From<noflex_plugin_host::catalog::CatalogPage> for DiscoverPage {
    fn from(page: noflex_plugin_host::catalog::CatalogPage) -> Self {
        Self {
            items: page.items.into_iter().map(DiscoverItem).collect(),
            page: page.page,
            total_pages: page.total_pages,
            total_results: page.total_results,
        }
    }
}

/// Something a filter can name: a genre, a studio, a streaming service, ...
pub struct DiscoverChoice(CatalogChoice);

#[Object]
impl DiscoverChoice {
    /// What `DiscoverFilterInput` takes. Not an `id`: the same value names
    /// different things across facets (genre 35, service 35), and clients'
    /// caches merge objects by their `id`.
    async fn value(&self) -> &str {
        &self.0.id
    }
    async fn name(&self) -> &str {
        &self.0.name
    }
    /// A studio's, network's or streaming service's logo in its own
    /// colours, or a backdrop from a title in a genre.
    async fn image(&self, ctx: &Context<'_>) -> Option<DiscoverImage> {
        let image = self.0.image.clone()?;
        Some(DiscoverImage {
            url: image_url(ctx, Some(&image))?,
            image,
        })
    }
}

/// An image a discovery provider holds, served through the server.
pub struct DiscoverImage {
    url: String,
    image: ImageRef,
}

#[Object]
impl DiscoverImage {
    /// A card-sized rendition; add `?size=full` for the original.
    async fn url(&self) -> &str {
        &self.url
    }
    /// How light the image's marks are, which says what tile a logo shows
    /// on. The server measures it from the image's own pixels the first
    /// time it's asked, so asking costs a fetch then; select it only for
    /// logos. Null when it couldn't be measured in time: draw a mid tile.
    async fn tone(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<ImageTone>> {
        let tone = service(ctx)?.catalog().image_tone(&self.image).await;
        Ok(tone.map(ImageTone::from))
    }
}

/// How light an image's marks are.
#[derive(Enum, Clone, Copy, PartialEq, Eq)]
pub enum ImageTone {
    /// Light marks: draw it on a dark tile.
    Light,
    /// Dark or colourful marks: draw it on a light tile.
    Dark,
    /// Light and dark both meet its edge: draw it on a mid tone.
    Mixed,
}

impl From<Tone> for ImageTone {
    fn from(tone: Tone) -> Self {
        match tone {
            Tone::Light => Self::Light,
            Tone::Dark => Self::Dark,
            Tone::Mixed => Self::Mixed,
        }
    }
}

pub struct DiscoverPerson(CatalogPerson);

#[Object]
impl DiscoverPerson {
    async fn name(&self) -> &str {
        &self.0.name
    }
    /// The character played, or the job.
    async fn role(&self) -> Option<&str> {
        self.0.role.as_deref()
    }
    async fn external_ids(&self, ctx: &Context<'_>) -> Vec<ExternalIdView> {
        ExternalIdView::list(ctx, &self.0.external_ids, IdSubject::Person)
    }
    async fn photo_url(&self, ctx: &Context<'_>) -> Option<String> {
        image_url(ctx, self.0.photo.as_ref())
    }
}

pub struct DiscoverEpisode {
    episode: CatalogEpisode,
    in_library: bool,
}

#[Object]
impl DiscoverEpisode {
    async fn season(&self) -> u32 {
        self.episode.season
    }
    async fn episode(&self) -> u32 {
        self.episode.episode
    }
    async fn title(&self) -> &str {
        &self.episode.title
    }
    async fn air_date(&self) -> Option<&str> {
        self.episode.air_date.as_deref()
    }
    async fn runtime_ms(&self) -> Option<i64> {
        self.episode.runtime_ms
    }
    async fn overview(&self) -> Option<&str> {
        self.episode.overview.as_deref()
    }
    async fn still_url(&self, ctx: &Context<'_>) -> Option<String> {
        image_url(ctx, self.episode.still.as_ref())
    }
    /// Whether the library holds it.
    async fn in_library(&self) -> bool {
        self.in_library
    }
}

pub struct DiscoverSeason {
    season: CatalogSeason,
    /// Episodes the library holds of it, by number.
    local: Vec<u32>,
    /// How many of its episodes have aired, when known.
    aired: Option<u32>,
}

impl DiscoverSeason {
    /// `season`, with the episodes the library holds of it and the aired
    /// count a request `stored` for it, which the provider's own leads.
    pub(crate) fn new(season: CatalogSeason, local: Vec<u32>, stored: Option<u32>) -> Self {
        let aired = season.aired.or(stored);
        Self {
            season,
            local,
            aired,
        }
    }
}

#[Object]
impl DiscoverSeason {
    /// `0` for specials.
    async fn number(&self) -> u32 {
        self.season.number
    }
    async fn title(&self) -> &str {
        &self.season.title
    }
    async fn air_date(&self) -> Option<&str> {
        self.season.air_date.as_deref()
    }
    /// Every episode listed, aired or not; `0` when it isn't known.
    async fn episode_count(&self) -> u32 {
        self.season.episode_count
    }
    /// How many of its episodes have aired, when known: what `availability`
    /// counts against, so `FULL` means every aired episode.
    async fn aired_episode_count(&self) -> Option<u32> {
        self.aired
    }
    async fn overview(&self) -> Option<&str> {
        self.season.overview.as_deref()
    }
    async fn poster_url(&self, ctx: &Context<'_>) -> Option<String> {
        image_url(ctx, self.season.poster.as_ref())
    }
    /// How many of its episodes the library holds.
    async fn episodes_in_library(&self) -> u32 {
        u32::try_from(self.local.len()).unwrap_or(u32::MAX)
    }
    /// How much of the season the library holds: `FULL` once every aired
    /// episode is here.
    async fn availability(&self) -> LibraryAvailability {
        let target = lifecycle::season_target(self.aired, None, self.season.episode_count);
        lifecycle::season_availability(self.local.len(), target).into()
    }
    /// Filled by `discoverSeason`; empty in `discoverTitle`.
    async fn episodes(&self) -> Vec<DiscoverEpisode> {
        self.season
            .episodes
            .iter()
            .cloned()
            .map(|episode| DiscoverEpisode {
                in_library: self.local.contains(&episode.episode),
                episode,
            })
            .collect()
    }
}

pub struct DiscoverCollection(CatalogCollection);

#[Object]
impl DiscoverCollection {
    async fn id(&self, ctx: &Context<'_>) -> ExternalIdView {
        ExternalIdView::of(ctx, &self.0.id, IdSubject::Collection)
    }
    async fn name(&self) -> &str {
        &self.0.name
    }
    async fn overview(&self) -> Option<&str> {
        self.0.overview.as_deref()
    }
    async fn poster_url(&self, ctx: &Context<'_>) -> Option<String> {
        image_url(ctx, self.0.poster.as_ref())
    }
    async fn backdrop_url(&self, ctx: &Context<'_>) -> Option<String> {
        image_url(ctx, self.0.backdrop.as_ref())
    }
    /// Every part in release order, each marked as in the library or not,
    /// which shows what's missing from a franchise.
    async fn parts(&self) -> Vec<DiscoverItem> {
        self.0.parts.iter().cloned().map(DiscoverItem).collect()
    }
}

pub struct DiscoverTitle {
    details: CatalogDetails,
    /// What the library is matched by: the ids the client named it by
    /// and the ones the provider knows it by.
    ids: Vec<ExternalId>,
    local: std::collections::BTreeMap<u32, std::collections::BTreeSet<u32>>,
    /// Aired counts an open request for it stored, by season.
    stored: std::collections::BTreeMap<u32, u32>,
}

#[Object]
impl DiscoverTitle {
    async fn item(&self) -> DiscoverItem {
        DiscoverItem(self.details.item.clone())
    }
    async fn tagline(&self) -> Option<&str> {
        self.details.tagline.as_deref()
    }
    async fn runtime_ms(&self) -> Option<i64> {
        self.details.runtime_ms
    }
    /// "Released", "Returning Series", "Ended", ...
    async fn status(&self) -> Option<&str> {
        self.details.status.as_deref()
    }
    async fn certification(&self) -> Option<&str> {
        self.details.certification.as_deref()
    }
    async fn studios(&self) -> &[String] {
        &self.details.studios
    }
    async fn cast(&self) -> Vec<DiscoverPerson> {
        self.details
            .cast
            .iter()
            .cloned()
            .map(DiscoverPerson)
            .collect()
    }
    async fn crew(&self) -> Vec<DiscoverPerson> {
        self.details
            .crew
            .iter()
            .cloned()
            .map(DiscoverPerson)
            .collect()
    }
    /// Each season, with how much of it the library holds.
    async fn seasons(&self) -> Vec<DiscoverSeason> {
        self.details
            .seasons
            .iter()
            .cloned()
            .map(|season| {
                let local = self
                    .local
                    .get(&season.number)
                    .map(|s| s.iter().copied().collect())
                    .unwrap_or_default();
                let stored = self.stored.get(&season.number).copied();
                DiscoverSeason::new(season, local, stored)
            })
            .collect()
    }
    async fn collection(&self) -> Option<DiscoverCollection> {
        self.details.collection.clone().map(DiscoverCollection)
    }
    async fn next_air_date(&self) -> Option<&str> {
        self.details.next_air_date.as_deref()
    }
    /// Anime, which requests route to anime configurations.
    async fn anime(&self) -> bool {
        self.details.anime
    }
    async fn trailer_url(&self) -> Option<&str> {
        self.details.trailer_url.as_deref()
    }
    /// How much of it the library holds for the caller: for a series,
    /// against the episodes that have aired.
    async fn availability(&self, ctx: &Context<'_>) -> async_graphql::Result<LibraryAvailability> {
        if library_work(ctx, self.details.item.kind, &self.ids)
            .await?
            .is_none()
        {
            return Ok(LibraryAvailability::None);
        }
        if self.details.item.kind == WorkKind::Movie {
            return Ok(LibraryAvailability::Full);
        }
        let targets = lifecycle::season_targets(&self.details.seasons, &self.stored);
        Ok(lifecycle::series_availability(&[], &self.local, &targets).into())
    }
}

pub struct DiscoverPersonView(CatalogPersonDetails);

#[Object(name = "DiscoverPersonDetails")]
impl DiscoverPersonView {
    async fn person(&self) -> DiscoverPerson {
        DiscoverPerson(self.0.person.clone())
    }
    async fn biography(&self) -> Option<&str> {
        self.0.biography.as_deref()
    }
    async fn birthday(&self) -> Option<&str> {
        self.0.birthday.as_deref()
    }
    async fn deathday(&self) -> Option<&str> {
        self.0.deathday.as_deref()
    }
    async fn place_of_birth(&self) -> Option<&str> {
        self.0.place_of_birth.as_deref()
    }
    async fn known_for(&self) -> Option<&str> {
        self.0.known_for.as_deref()
    }
}

/// The most ids one discovery lookup tries.
const MAX_IDS: usize = 16;

/// Where a list is aimed.
#[derive(InputObject, Default)]
struct DiscoverInput {
    /// For `RECOMMENDED`, `SIMILAR`, `PERSON_CREDITS` and `COLLECTION`:
    /// every id the client has for the title, person or collection, in any
    /// namespace. Each is tried in turn until a provider knows one.
    #[graphql(default)]
    ids: Vec<ExternalId>,
    /// For `SEARCH`.
    query: Option<String>,
    /// For `FILTERED`.
    filter: Option<DiscoverFilterInput>,
}

/// A slice of the catalogue. Ids come from `discoverChoices`; empty lists
/// and absent bounds don't narrow it. Studios, networks, keywords and
/// streaming services each match a title carrying any one of theirs.
#[derive(InputObject, Default)]
struct DiscoverFilterInput {
    #[graphql(default)]
    genres: Vec<String>,
    #[graphql(default)]
    genre_match: DiscoverMatch,
    #[graphql(default)]
    studios: Vec<String>,
    /// Series only.
    #[graphql(default)]
    networks: Vec<String>,
    #[graphql(default)]
    keywords: Vec<String>,
    /// Streaming in the server's discovery region.
    #[graphql(default)]
    streaming_services: Vec<String>,
    /// `YYYY-MM-DD`, inclusive: a film's first release, a series' first
    /// air date.
    released_from: Option<String>,
    released_to: Option<String>,
    /// Out of 10.
    min_rating: Option<f64>,
    min_votes: Option<u32>,
    /// Minutes, inclusive; a series' episode runtime.
    min_runtime: Option<u32>,
    max_runtime: Option<u32>,
    /// ISO 639-1.
    original_language: Option<String>,
    #[graphql(default)]
    sort: DiscoverSort,
    #[graphql(default)]
    ascending: bool,
}

/// `date` when it's a real `YYYY-MM-DD` day.
fn iso_date(date: Option<String>, what: &str) -> async_graphql::Result<Option<String>> {
    let Some(date) = date.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()) else {
        return Ok(None);
    };
    let mut parts = date.splitn(3, '-');
    let valid = date.len() == 10
        && (|| {
            let year: i32 = parts.next()?.parse().ok()?;
            let month: u8 = parts.next()?.parse().ok()?;
            let day: u8 = parts.next()?.parse().ok()?;
            time::Date::from_calendar_date(year, time::Month::try_from(month).ok()?, day).ok()
        })()
        .is_some();
    if valid {
        Ok(Some(date))
    } else {
        Err(async_graphql::Error::new(format!(
            "{what} isn’t a date like 2024-05-31"
        )))
    }
}

impl DiscoverFilterInput {
    fn into_filter(self) -> async_graphql::Result<TitleFilter> {
        let ids = |ids: Vec<String>| -> Vec<String> {
            ids.into_iter()
                .map(|id| id.trim().chars().take(64).collect())
                .collect()
        };
        let language = self
            .original_language
            .map(|l| l.trim().to_ascii_lowercase())
            .filter(|l| !l.is_empty());
        if language.as_deref().is_some_and(|l| {
            !(2..=3).contains(&l.len()) || !l.bytes().all(|b| b.is_ascii_lowercase())
        }) {
            return Err(async_graphql::Error::new(
                "A language is a two-letter code, like en",
            ));
        }
        let min_rating = match self.min_rating {
            Some(r) if !(0.0..=10.0).contains(&r) => {
                return Err(async_graphql::Error::new("A rating is out of 10"));
            }
            // Within 0..=10, so tenths fit a u8.
            Some(r) => Some((r * 10.0).round() as u8).filter(|t| *t > 0),
            None => None,
        };
        let (min_runtime, max_runtime) = (
            self.min_runtime.filter(|m| *m > 0).map(|m| m.min(1000)),
            self.max_runtime.map(|m| m.min(1000)),
        );
        if let (Some(min), Some(max)) = (min_runtime, max_runtime)
            && min > max
        {
            return Err(async_graphql::Error::new(
                "The shortest runtime is longer than the longest",
            ));
        }
        let released_from = iso_date(self.released_from, "The first release date")?;
        let released_to = iso_date(self.released_to, "The last release date")?;
        if let (Some(from), Some(to)) = (&released_from, &released_to)
            && from > to
        {
            return Err(async_graphql::Error::new(
                "The release dates end before they start",
            ));
        }
        Ok(TitleFilter {
            genres: ids(self.genres),
            all_genres: self.genre_match == DiscoverMatch::All,
            studios: ids(self.studios),
            networks: ids(self.networks),
            keywords: ids(self.keywords),
            streaming_services: ids(self.streaming_services),
            released_from,
            released_to,
            min_rating_tenths: min_rating,
            min_votes: self.min_votes.filter(|v| *v > 0),
            min_runtime,
            max_runtime,
            original_language: language,
            sort: match self.sort {
                DiscoverSort::Popularity => SortKey::Popularity,
                DiscoverSort::Rating => SortKey::Rating,
                DiscoverSort::ReleaseDate => SortKey::ReleaseDate,
                DiscoverSort::Title => SortKey::Title,
            },
            ascending: self.ascending,
        }
        .normalized())
    }
}

/// Where the server counts upcoming and in-cinema films and streaming services.
async fn region(service: &RequestService) -> async_graphql::Result<String> {
    let settings = service.settings().await.map_err(gql_err)?;
    Ok(policy::region_code(&settings.discovery_region)
        .unwrap_or_else(|| policy::DEFAULT_REGION.to_string()))
}

#[derive(Default)]
pub(crate) struct DiscoverQuery;

#[Object]
impl DiscoverQuery {
    /// One page (from 1) of a list of `kind` titles from the discovery
    /// providers. Needs discovery turned on for the caller.
    async fn discover(
        &self,
        ctx: &Context<'_>,
        kind: WorkKind,
        list: DiscoverList,
        #[graphql(default)] mut input: DiscoverInput,
        #[graphql(default = 1)] page: u32,
        language: Option<String>,
    ) -> async_graphql::Result<DiscoverPage> {
        require_discovery(ctx).await?;
        if !matches!(kind, WorkKind::Movie | WorkKind::Series) {
            return Err(async_graphql::Error::new(
                "only films and series can be discovered",
            ));
        }
        // A list aimed at an id names the variant to aim it with.
        let list: Result<BrowseList, fn(ExternalId) -> BrowseList> = match list {
            DiscoverList::TrendingToday => Ok(BrowseList::Trending { weekly: false }),
            DiscoverList::TrendingThisWeek => Ok(BrowseList::Trending { weekly: true }),
            DiscoverList::Popular => Ok(BrowseList::Popular),
            DiscoverList::Upcoming => Ok(BrowseList::Upcoming),
            DiscoverList::NowShowing => Ok(BrowseList::NowShowing),
            DiscoverList::TopRated => Ok(BrowseList::TopRated),
            DiscoverList::Recommended => Err(BrowseList::Recommended),
            DiscoverList::Similar => Err(BrowseList::Similar),
            DiscoverList::PersonCredits => Err(BrowseList::PersonCredits),
            DiscoverList::Collection => Err(BrowseList::Collection),
            DiscoverList::Search => {
                let query = input
                    .query
                    .clone()
                    .map(|q| q.trim().chars().take(200).collect::<String>())
                    .filter(|q| !q.is_empty())
                    .ok_or_else(|| async_graphql::Error::new("search needs a query"))?;
                Ok(BrowseList::Search(query))
            }
            DiscoverList::Filtered => Ok(BrowseList::Filtered(
                input.filter.take().unwrap_or_default().into_filter()?,
            )),
        };
        let service = service(ctx)?;
        let region = region(service).await?;
        let list = match list {
            Ok(list) => list,
            Err(by_id) => {
                let ids = ExternalId::normalize_all(input.ids.iter().take(MAX_IDS).cloned());
                if ids.is_empty() {
                    return Err(async_graphql::Error::new("this list needs an id"));
                }
                // A title or person is asked about by each id the client
                // has, so it's found whichever providers are loaded.
                let mut last = CatalogError::NotFound;
                for id in ids {
                    match service
                        .catalog()
                        .browse(
                            kind,
                            by_id(id),
                            page.clamp(1, 500),
                            language.clone(),
                            Some(region.clone()),
                        )
                        .await
                    {
                        Ok(page) => return Ok(page.into()),
                        Err(CatalogError::NotFound) => {}
                        Err(error) => last = error,
                    }
                }
                return Err(catalog_error(last));
            }
        };
        Ok(service
            .catalog()
            .browse(kind, list, page.clamp(1, 500), language, Some(region))
            .await
            .map_err(catalog_error)?
            .into())
    }

    /// What a filter of `kind` titles can name for `facet`, best known
    /// first: those matching `query` when given, else those `ids` name
    /// when given, else what the provider offers before anything is typed
    /// (every genre and language, the server region's streaming services,
    /// well-known studios and networks; no keywords). Needs discovery
    /// turned on for the caller.
    async fn discover_choices(
        &self,
        ctx: &Context<'_>,
        kind: WorkKind,
        facet: DiscoverFacet,
        query: Option<String>,
        ids: Option<Vec<String>>,
        language: Option<String>,
    ) -> async_graphql::Result<Vec<DiscoverChoice>> {
        require_discovery(ctx).await?;
        if !matches!(kind, WorkKind::Movie | WorkKind::Series) {
            return Err(async_graphql::Error::new(
                "only films and series can be discovered",
            ));
        }
        let query = match (query, ids) {
            (Some(text), _) => ChoiceQuery::Search(text.trim().chars().take(100).collect()),
            (None, Some(ids)) => ChoiceQuery::Ids(
                ids.into_iter()
                    .map(|id| id.trim().chars().take(64).collect())
                    .collect(),
            ),
            (None, None) => ChoiceQuery::Featured,
        };
        let service = service(ctx)?;
        let region = region(service).await?;
        let choices = service
            .catalog()
            .choices(kind, facet.into(), query, language, Some(region))
            .await
            .map_err(catalog_error)?;
        Ok(choices.into_iter().map(DiscoverChoice).collect())
    }

    /// Everything the discovery providers know of one title, by any of
    /// `ids` (every id the client has for it, in any namespace, each tried
    /// in turn), with how much of it the library holds for the caller.
    async fn discover_title(
        &self,
        ctx: &Context<'_>,
        kind: WorkKind,
        ids: Vec<ExternalId>,
        language: Option<String>,
    ) -> async_graphql::Result<DiscoverTitle> {
        require_discovery(ctx).await?;
        let service = service(ctx)?;
        let ids = ExternalId::normalize_all(ids.into_iter().take(MAX_IDS));
        // The library may know it by ids the client and provider don't.
        let ids = service.with_library_ids(kind, &ids).await;
        let (_, details) = service
            .catalog()
            .details_by_any(kind, &ids, language)
            .await
            .map_err(catalog_error)?;
        let ids = ExternalId::normalize_all(
            ids.into_iter()
                .chain(details.item.external_ids.iter().cloned()),
        );
        let local = match library_work(ctx, kind, &ids).await? {
            Some(work) if kind == WorkKind::Series => service.local_episodes(work.id).await,
            _ => Default::default(),
        };
        let stored = match kind {
            WorkKind::Series => service.stored_aired(&ids).await,
            _ => Default::default(),
        };
        Ok(DiscoverTitle {
            details,
            ids,
            local,
            stored,
        })
    }

    /// One season of a series, by any of the series' `ids`, with its
    /// episodes, each marked as in the library for the caller or not:
    /// what's missing, to request.
    async fn discover_season(
        &self,
        ctx: &Context<'_>,
        series: Vec<ExternalId>,
        number: u32,
        language: Option<String>,
    ) -> async_graphql::Result<DiscoverSeason> {
        require_discovery(ctx).await?;
        let service = service(ctx)?;
        let series = ExternalId::normalize_all(series.into_iter().take(MAX_IDS));
        // The library may know it by ids the client doesn't.
        let series = service.with_library_ids(WorkKind::Series, &series).await;
        let mut found = Err(CatalogError::NotFound);
        for id in &series {
            found = service.catalog().season(id, number, language.clone()).await;
            if !matches!(found, Err(CatalogError::NotFound)) {
                break;
            }
        }
        let season = found.map_err(catalog_error)?;
        let local = match library_work(ctx, WorkKind::Series, &series).await? {
            Some(work) => service
                .local_episodes(work.id)
                .await
                .remove(&number)
                .map(|s| s.into_iter().collect())
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let stored = service.stored_aired(&series).await.remove(&number);
        Ok(DiscoverSeason::new(season, local, stored))
    }

    /// Who a person is, by any of `ids` (each tried in turn);
    /// `discover(list: PERSON_CREDITS)` lists their work.
    async fn discover_person(
        &self,
        ctx: &Context<'_>,
        ids: Vec<ExternalId>,
        language: Option<String>,
    ) -> async_graphql::Result<DiscoverPersonView> {
        require_discovery(ctx).await?;
        let service = service(ctx)?;
        let mut found = Err(CatalogError::NotFound);
        for id in ExternalId::normalize_all(ids.into_iter().take(MAX_IDS)) {
            found = service.catalog().person(&id, language.clone()).await;
            if !matches!(found, Err(CatalogError::NotFound)) {
                break;
            }
        }
        found.map(DiscoverPersonView).map_err(catalog_error)
    }

    /// Whether the caller may browse outside the library and request, and
    /// whether any discovery provider is set up: what clients check before
    /// showing Discover.
    async fn discovery_status(&self, ctx: &Context<'_>) -> async_graphql::Result<DiscoveryStatus> {
        let user = caller(ctx).await?;
        let Ok(service) = service(ctx) else {
            return Ok(DiscoveryStatus {
                region: policy::DEFAULT_REGION.to_string(),
                ..DiscoveryStatus::default()
            });
        };
        let policy = service.policy_for(&user).await.map_err(gql_err)?;
        let providers = service.catalog().any();
        let connections = service.connections(false).await;
        let acquisition = !connections.is_empty();
        // 4K needs a connection that is, or fronts, a 4K server.
        let uhd = connections.iter().any(|c| {
            c.quality_4k
                || c.info.as_ref().is_ok_and(|i| {
                    i.capabilities.contains(
                        noflex_plugin_host::integration_hooks::acq::Capabilities::QUALITY_4K,
                    )
                })
        });
        Ok(DiscoveryStatus {
            region: region(service).await?,
            enabled: policy.discover && providers,
            can_request_movies: policy.request_movies && acquisition,
            can_request_series: policy.request_series && acquisition,
            can_request_uhd: policy.request_uhd && uhd,
            providers,
            acquisition,
        })
    }
}

/// What clients check before showing Discover and Request.
#[derive(SimpleObject, Default)]
pub struct DiscoveryStatus {
    /// Show Discover: the caller may browse and a provider is set up.
    pub enabled: bool,
    pub can_request_movies: bool,
    pub can_request_series: bool,
    pub can_request_uhd: bool,
    /// A discovery provider is loaded.
    pub providers: bool,
    /// An acquisition service connection is set up.
    pub acquisition: bool,
    /// Where discovery counts upcoming and in-cinema films and streaming services: an
    /// ISO 3166-1 alpha-2 code.
    pub region: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_takes_only_real_bounds() {
        let filter = DiscoverFilterInput {
            genres: vec![" 28 ".into(), "878".into(), "28".into()],
            genre_match: DiscoverMatch::All,
            released_from: Some("2024-02-29".into()),
            min_rating: Some(7.25),
            min_votes: Some(0),
            original_language: Some(" JA ".into()),
            sort: DiscoverSort::Rating,
            ..DiscoverFilterInput::default()
        }
        .into_filter()
        .unwrap();
        assert_eq!(filter.genres, ["28", "878"]);
        assert!(filter.all_genres);
        assert_eq!(filter.released_from.as_deref(), Some("2024-02-29"));
        assert_eq!(filter.min_rating_tenths, Some(73));
        assert_eq!(filter.min_votes, None, "no floor at all");
        assert_eq!(filter.original_language.as_deref(), Some("ja"));
        assert_eq!(filter.sort, SortKey::Rating);

        let refused = |input: DiscoverFilterInput| input.into_filter().is_err();
        assert!(refused(DiscoverFilterInput {
            released_from: Some("2023-02-29".into()),
            ..DiscoverFilterInput::default()
        }));
        assert!(refused(DiscoverFilterInput {
            released_to: Some("2024-1-01".into()),
            ..DiscoverFilterInput::default()
        }));
        assert!(refused(DiscoverFilterInput {
            released_from: Some("2024-05-01".into()),
            released_to: Some("2024-04-01".into()),
            ..DiscoverFilterInput::default()
        }));
        assert!(refused(DiscoverFilterInput {
            min_rating: Some(11.0),
            ..DiscoverFilterInput::default()
        }));
        assert!(refused(DiscoverFilterInput {
            min_runtime: Some(120),
            max_runtime: Some(90),
            ..DiscoverFilterInput::default()
        }));
        assert!(refused(DiscoverFilterInput {
            original_language: Some("en-US".into()),
            ..DiscoverFilterInput::default()
        }));
    }
}
