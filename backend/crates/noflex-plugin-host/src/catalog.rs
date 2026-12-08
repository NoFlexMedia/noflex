// SPDX-License-Identifier: AGPL-3.0-only
//
// Titles outside the library, through the `discovery` plugins: lists to
// browse, filtered slices of the catalogue and the choices a filter offers,
// a title's details and seasons, a person's credits. Providers are
// asked in the administrator's order and the first that answers wins, so a
// page never mixes providers. Images stay behind each provider's handles;
// what a client fetches is a URL the server signs over (plugin, handle).

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use noflex_core::{ExternalId, WorkKind};

use crate::{
    HookKind, LoadedPlugin, MetadataService, PluginId, ProviderError,
    image_tone::{self, ImageTone},
    integration_hooks::{DiscoveryAnswer, DiscoveryOp, disc},
    plugin_types,
    registry::{from_wit_ids, to_wit_id, to_wit_kind},
    segment_providers::provider_error,
};

/// A list to browse.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BrowseList {
    Trending {
        weekly: bool,
    },
    Popular,
    Upcoming,
    NowShowing,
    TopRated,
    Recommended(ExternalId),
    Similar(ExternalId),
    PersonCredits(ExternalId),
    Collection(ExternalId),
    Search(String),
    /// The titles a filter lets through.
    Filtered(TitleFilter),
}

/// How a filtered browse orders its titles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SortKey {
    #[default]
    Popularity,
    Rating,
    /// A film's release, a series' first air date.
    ReleaseDate,
    Title,
}

/// A slice of the catalogue; see the WIT's `title-filter`. Ids are the
/// provider's, from [`Catalog::choices`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct TitleFilter {
    pub genres: Vec<String>,
    /// Every genre rather than any one.
    pub all_genres: bool,
    pub studios: Vec<String>,
    /// Series only.
    pub networks: Vec<String>,
    pub keywords: Vec<String>,
    pub streaming_services: Vec<String>,
    /// ISO 8601 dates, inclusive.
    pub released_from: Option<String>,
    pub released_to: Option<String>,
    /// Tenths of a point out of 10, so the filter can key a cache.
    pub min_rating_tenths: Option<u8>,
    pub min_votes: Option<u32>,
    /// Minutes, inclusive.
    pub min_runtime: Option<u32>,
    pub max_runtime: Option<u32>,
    /// ISO 639-1.
    pub original_language: Option<String>,
    pub sort: SortKey,
    pub ascending: bool,
}

/// Ids per list a filter keeps: a shared link can't make one request
/// carry thousands.
const MAX_FILTER_IDS: usize = 24;

impl TitleFilter {
    /// The same filter with each list sorted, deduplicated and capped, so
    /// equal filters share a cache entry whatever order they were built in.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        for ids in [
            &mut self.genres,
            &mut self.studios,
            &mut self.networks,
            &mut self.keywords,
            &mut self.streaming_services,
        ] {
            ids.retain(|id| !id.trim().is_empty());
            ids.sort();
            ids.dedup();
            ids.truncate(MAX_FILTER_IDS);
        }
        self
    }
}

/// What a filter can name; see the WIT's `facet`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Facet {
    Genre,
    Studio,
    Network,
    Keyword,
    StreamingService,
    Language,
    Region,
}

/// Which of a facet's choices to list.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ChoiceQuery {
    /// What the provider offers before anything is typed.
    Featured,
    /// Those whose name matches.
    Search(String),
    /// These ids, to name a shared filter's parts.
    Ids(Vec<String>),
}

/// Something a filter can name.
#[derive(Debug, Clone)]
pub struct CatalogChoice {
    pub id: String,
    pub name: String,
    /// A logo, or for a genre a backdrop from a title in it.
    pub image: Option<ImageRef>,
}

/// An image a provider holds, named by its handle.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ImageRef {
    pub provider: String,
    pub handle: String,
}

#[derive(Debug, Clone)]
pub struct CatalogItem {
    pub provider: String,
    pub kind: WorkKind,
    pub external_ids: Vec<ExternalId>,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub release_date: Option<String>,
    pub overview: Option<String>,
    pub poster: Option<ImageRef>,
    pub backdrop: Option<ImageRef>,
    pub popularity: Option<f32>,
    pub rating: Option<f32>,
    pub genres: Vec<String>,
    pub original_language: Option<String>,
    pub credit: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CatalogPage {
    pub items: Vec<CatalogItem>,
    pub page: u32,
    pub total_pages: u32,
    /// How many titles the whole list holds, when the provider says.
    pub total_results: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct CatalogPerson {
    pub name: String,
    pub role: Option<String>,
    pub external_ids: Vec<ExternalId>,
    pub photo: Option<ImageRef>,
}

#[derive(Debug, Clone)]
pub struct CatalogEpisode {
    pub season: u32,
    pub episode: u32,
    pub title: String,
    pub air_date: Option<String>,
    pub runtime_ms: Option<i64>,
    pub overview: Option<String>,
    pub still: Option<ImageRef>,
    pub external_ids: Vec<ExternalId>,
}

#[derive(Debug, Clone)]
pub struct CatalogSeason {
    pub number: u32,
    pub title: String,
    pub air_date: Option<String>,
    /// Every episode listed, aired or not; `0` when it isn't known.
    pub episode_count: u32,
    /// How many have aired, when known: counted from `episodes`' air dates
    /// when they're listed, else the provider's own count.
    pub aired: Option<u32>,
    pub poster: Option<ImageRef>,
    pub overview: Option<String>,
    pub episodes: Vec<CatalogEpisode>,
}

#[derive(Debug, Clone)]
pub struct CatalogCollection {
    pub id: ExternalId,
    pub name: String,
    pub overview: Option<String>,
    pub poster: Option<ImageRef>,
    pub backdrop: Option<ImageRef>,
    pub parts: Vec<CatalogItem>,
}

#[derive(Debug, Clone)]
pub struct CatalogDetails {
    pub item: CatalogItem,
    pub tagline: Option<String>,
    pub runtime_ms: Option<i64>,
    pub status: Option<String>,
    pub certification: Option<String>,
    pub studios: Vec<String>,
    pub cast: Vec<CatalogPerson>,
    pub crew: Vec<CatalogPerson>,
    pub seasons: Vec<CatalogSeason>,
    pub collection: Option<CatalogCollection>,
    pub next_air_date: Option<String>,
    pub anime: bool,
    pub trailer_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CatalogPersonDetails {
    pub person: CatalogPerson,
    pub biography: Option<String>,
    pub birthday: Option<String>,
    pub deathday: Option<String>,
    pub place_of_birth: Option<String>,
    pub known_for: Option<String>,
}

/// Why the catalogue couldn't answer.
#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("no discovery provider is set up")]
    NoProviders,
    #[error("not found")]
    NotFound,
    /// Every provider failed; the first failure.
    #[error("{provider}: {error}")]
    Provider {
        provider: String,
        error: ProviderError,
    },
}

/// How long a list stays fresh in the host's cache: lists change daily at
/// most, and every viewer opening Discover asks for the same ones.
const LIST_TTL: Duration = Duration::from_secs(30 * 60);
/// Genres, languages, regions and a region's services change a few times a
/// year; a studio's name or logo hardly ever.
const CHOICES_TTL: Duration = Duration::from_secs(6 * 3600);
const MAX_CACHED: usize = 512;
/// A handle names one image, so its tone holds for as long as it's kept.
const TONE_TTL: Duration = Duration::from_secs(24 * 3600);
/// Logos measured and kept; a featured page shows a few dozen.
const MAX_TONES: usize = 1024;
/// The largest preview kept beside its tone, so the client's fetch that
/// follows doesn't ask the provider again. A card-sized logo is a few KiB.
const MAX_KEPT_BYTES: usize = 96 << 10;
/// How long a caller waits for a tone. Measuring carries on after, so a
/// later ask finds it.
const TONE_WAIT: Duration = Duration::from_secs(4);
/// The most choices kept of one answer: every language a provider knows
/// is under 200.
const MAX_CHOICES: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ListKey {
    kind: WorkKind,
    list: BrowseList,
    page: u32,
    language: Option<String>,
    region: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ChoicesKey {
    kind: WorkKind,
    facet: Facet,
    query: ChoiceQuery,
    language: Option<String>,
    region: Option<String>,
}

/// Answers kept for `ttl`, dropped wholesale past `cap` entries.
struct TtlMap<K, V> {
    ttl: Duration,
    cap: usize,
    entries: Mutex<HashMap<K, (Instant, V)>>,
}

impl<K: std::hash::Hash + Eq, V: Clone> TtlMap<K, V> {
    fn new(ttl: Duration) -> Self {
        Self::capped(ttl, MAX_CACHED)
    }

    fn capped(ttl: Duration, cap: usize) -> Self {
        Self {
            ttl,
            cap,
            entries: Mutex::default(),
        }
    }

    fn get(&self, key: &K) -> Option<V> {
        lock(&self.entries)
            .get(key)
            .filter(|(at, _)| at.elapsed() < self.ttl)
            .map(|(_, value)| value.clone())
    }

    fn put(&self, key: K, value: V) {
        let mut entries = lock(&self.entries);
        if entries.len() >= self.cap {
            entries.retain(|_, (at, _)| at.elapsed() < self.ttl);
            if entries.len() >= self.cap {
                entries.clear();
            }
        }
        entries.insert(key, (Instant::now(), value));
    }
}

/// A preview that was measured: its tone, and its bytes when small.
#[derive(Clone)]
struct Measured {
    tone: Option<ImageTone>,
    preview: Option<(String, Arc<[u8]>)>,
}

/// Titles outside the library.
pub struct Catalog {
    metadata: Arc<MetadataService>,
    lists: TtlMap<ListKey, CatalogPage>,
    choices: TtlMap<ChoicesKey, Vec<CatalogChoice>>,
    measured: TtlMap<ImageRef, Measured>,
}

impl Catalog {
    pub fn new(metadata: Arc<MetadataService>) -> Self {
        Self {
            metadata,
            lists: TtlMap::new(LIST_TTL),
            choices: TtlMap::new(CHOICES_TTL),
            measured: TtlMap::capped(TONE_TTL, MAX_TONES),
        }
    }

    /// Whether any discovery provider is loaded.
    pub fn any(&self) -> bool {
        self.metadata.has_exporters(HookKind::Discovery)
    }

    async fn providers(&self, kind: WorkKind) -> Vec<PluginId> {
        let mut out = Vec::new();
        for id in self
            .metadata
            .candidates(HookKind::Discovery, kind, None)
            .await
        {
            if self
                .metadata
                .registry()
                .get_plugin(&id)
                .is_some_and(|p| p.exports(HookKind::Discovery))
            {
                out.push(id);
            }
        }
        out
    }

    /// Ask the providers for `kind` in order; the first answer wins.
    /// `pinned` asks only that provider (an id it issued).
    async fn ask(
        &self,
        kind: WorkKind,
        pinned: Option<&str>,
        op: impl Fn() -> DiscoveryOp,
    ) -> Result<(String, DiscoveryAnswer), CatalogError> {
        let providers = match pinned {
            Some(id) => vec![PluginId(id.to_string())],
            None => self.providers(kind).await,
        };
        if providers.is_empty() {
            return Err(CatalogError::NoProviders);
        }
        let mut first_failure = None;
        let mut not_found = false;
        for id in providers {
            let Some(plugin) = self.metadata.registry().get_plugin(&id) else {
                continue;
            };
            let error = match plugin.call_discovery(op()).await {
                Ok(Ok(answer)) => return Ok((id.0, answer)),
                Ok(Err(e)) => provider_error(e),
                Err(e) => ProviderError::from(e),
            };
            if error == ProviderError::NotFound {
                not_found = true;
            } else {
                tracing::debug!(plugin = %id, %error, "discovery failed");
                first_failure.get_or_insert(CatalogError::Provider {
                    provider: id.0,
                    error,
                });
            }
        }
        Err(match (first_failure, not_found) {
            (_, true) | (None, false) => CatalogError::NotFound,
            (Some(failure), false) => failure,
        })
    }

    /// One page (1-based) of a list of `kind` titles. `region` (ISO
    /// 3166-1) is where upcoming and in-cinema films and streaming services
    /// are counted.
    pub async fn browse(
        &self,
        kind: WorkKind,
        list: BrowseList,
        page: u32,
        language: Option<String>,
        region: Option<String>,
    ) -> Result<CatalogPage, CatalogError> {
        let list = match list {
            BrowseList::Filtered(filter) => BrowseList::Filtered(filter.normalized()),
            list => list,
        };
        let key = ListKey {
            kind,
            list: list.clone(),
            page,
            language: language.clone(),
            region: region.clone(),
        };
        let cacheable = !matches!(list, BrowseList::Search(_));
        if cacheable && let Some(page) = self.lists.get(&key) {
            return Ok(page);
        }
        let request = to_wit_request(&list);
        let (provider, answer) = self
            .ask(kind, None, || DiscoveryOp::Browse {
                kind: to_wit_kind(kind),
                request: Box::new(request.clone()),
                page: page.max(1),
                language: language.clone(),
                region: region.clone(),
            })
            .await?;
        let DiscoveryAnswer::Page(answer) = answer else {
            return Err(CatalogError::NotFound);
        };
        let page = CatalogPage {
            items: answer
                .items
                .into_iter()
                .map(|i| item(&provider, i))
                .filter(|i| i.kind == kind)
                .collect(),
            page: answer.page,
            total_pages: answer.total_pages,
            total_results: answer.total_results,
        };
        if cacheable {
            self.lists.put(key, page.clone());
        }
        Ok(page)
    }

    /// What a filter of `kind` titles can name for `facet`, best known
    /// first. Searches aren't kept; the rest are, for hours.
    pub async fn choices(
        &self,
        kind: WorkKind,
        facet: Facet,
        query: ChoiceQuery,
        language: Option<String>,
        region: Option<String>,
    ) -> Result<Vec<CatalogChoice>, CatalogError> {
        let query = match query {
            ChoiceQuery::Ids(mut ids) => {
                ids.retain(|id| !id.trim().is_empty());
                ids.sort();
                ids.dedup();
                ids.truncate(MAX_FILTER_IDS);
                if ids.is_empty() {
                    return Ok(Vec::new());
                }
                ChoiceQuery::Ids(ids)
            }
            ChoiceQuery::Search(text) if text.trim().is_empty() => return Ok(Vec::new()),
            query => query,
        };
        let key = ChoicesKey {
            kind,
            facet,
            query: query.clone(),
            language: language.clone(),
            region: region.clone(),
        };
        let cacheable = !matches!(query, ChoiceQuery::Search(_));
        if cacheable && let Some(choices) = self.choices.get(&key) {
            return Ok(choices);
        }
        let wit_query = match &query {
            ChoiceQuery::Featured => disc::ChoiceQuery::Featured,
            ChoiceQuery::Search(text) => disc::ChoiceQuery::Search(text.clone()),
            ChoiceQuery::Ids(ids) => disc::ChoiceQuery::Ids(ids.clone()),
        };
        let (provider, answer) = self
            .ask(kind, None, || DiscoveryOp::Choices {
                kind: to_wit_kind(kind),
                facet: to_wit_facet(facet),
                query: wit_query.clone(),
                language: language.clone(),
                region: region.clone(),
            })
            .await?;
        let DiscoveryAnswer::Choices(answer) = answer else {
            return Err(CatalogError::NotFound);
        };
        let mut seen = std::collections::HashSet::new();
        let choices: Vec<CatalogChoice> = answer
            .into_iter()
            .filter(|c| !c.id.trim().is_empty() && !c.name.trim().is_empty())
            .filter(|c| seen.insert(c.id.clone()))
            .take(MAX_CHOICES)
            .map(|c| CatalogChoice {
                image: image(&provider, c.image),
                id: c.id,
                name: c.name,
            })
            .collect();
        if cacheable {
            self.choices.put(key, choices.clone());
        }
        Ok(choices)
    }

    /// Everything a provider knows of the title `id` names.
    pub async fn details(
        &self,
        kind: WorkKind,
        id: &ExternalId,
        language: Option<String>,
    ) -> Result<CatalogDetails, CatalogError> {
        let wit_id = to_wit_id(id);
        let (provider, answer) = self
            .ask(kind, None, || DiscoveryOp::Details {
                kind: to_wit_kind(kind),
                id: wit_id.clone(),
                language: language.clone(),
            })
            .await?;
        let DiscoveryAnswer::Details(d) = answer else {
            return Err(CatalogError::NotFound);
        };
        let d = *d;
        Ok(CatalogDetails {
            item: item(&provider, d.item),
            tagline: d.tagline,
            runtime_ms: d.runtime_ms,
            status: d.status,
            certification: d.certification,
            studios: d.studios,
            cast: d.cast.into_iter().map(|p| person(&provider, p)).collect(),
            crew: d.crew.into_iter().map(|p| person(&provider, p)).collect(),
            seasons: d
                .seasons
                .into_iter()
                .map(|s| season(&provider, s))
                .collect(),
            collection: d.collection.and_then(|c| {
                Some(CatalogCollection {
                    id: crate::registry::from_wit_id(c.id)?,
                    name: c.name,
                    overview: c.overview,
                    poster: image(&provider, c.poster),
                    backdrop: image(&provider, c.backdrop),
                    parts: c.parts.into_iter().map(|i| item(&provider, i)).collect(),
                })
            }),
            next_air_date: d.next_air_date,
            anime: d.anime,
            trailer_url: d.trailer_url.filter(|url| url.starts_with("https://")),
        })
    }

    /// [`Self::details`] by the first of `ids` some provider knows, and
    /// that id: a title is asked about by every id it carries, so it's
    /// found whichever providers are loaded.
    pub async fn details_by_any(
        &self,
        kind: WorkKind,
        ids: &[ExternalId],
        language: Option<String>,
    ) -> Result<(ExternalId, CatalogDetails), CatalogError> {
        let mut failure = None;
        for id in ids {
            match self.details(kind, id, language.clone()).await {
                Ok(details) => return Ok((id.clone(), details)),
                Err(CatalogError::NotFound) => {}
                Err(CatalogError::NoProviders) => return Err(CatalogError::NoProviders),
                Err(error) => {
                    failure.get_or_insert(error);
                }
            }
        }
        Err(failure.unwrap_or(CatalogError::NotFound))
    }

    /// One season of the series `series` names, with its episodes.
    pub async fn season(
        &self,
        series: &ExternalId,
        number: u32,
        language: Option<String>,
    ) -> Result<CatalogSeason, CatalogError> {
        let wit_id = to_wit_id(series);
        let (provider, answer) = self
            .ask(WorkKind::Series, None, || DiscoveryOp::Season {
                series: wit_id.clone(),
                number,
                language: language.clone(),
            })
            .await?;
        match answer {
            DiscoveryAnswer::Season(s) => Ok(season(&provider, s)),
            _ => Err(CatalogError::NotFound),
        }
    }

    /// Who the person `id` names is.
    pub async fn person(
        &self,
        id: &ExternalId,
        language: Option<String>,
    ) -> Result<CatalogPersonDetails, CatalogError> {
        let wit_id = to_wit_id(id);
        let (provider, answer) = self
            .ask(WorkKind::Movie, None, || DiscoveryOp::Person {
                id: wit_id.clone(),
                language: language.clone(),
            })
            .await?;
        match answer {
            DiscoveryAnswer::Person(p) => Ok(CatalogPersonDetails {
                person: person(&provider, p.person),
                biography: p.biography,
                birthday: p.birthday,
                deathday: p.deathday,
                place_of_birth: p.place_of_birth,
                known_for: p.known_for,
            }),
            _ => Err(CatalogError::NotFound),
        }
    }

    /// The bytes of an image a provider named, small for a card when
    /// `preview`. Only a loaded discovery provider's images are served: a
    /// preview kept when its tone was measured, or what it answers.
    pub async fn image(
        &self,
        image: &ImageRef,
        preview: bool,
    ) -> Result<(String, Vec<u8>), CatalogError> {
        let plugin = self.image_provider(image)?;
        if preview && let Some((mime, bytes)) = self.measured.get(image).and_then(|m| m.preview) {
            return Ok((mime, bytes.to_vec()));
        }
        Self::fetch_from(&plugin, image, preview).await
    }

    /// Whether `image`'s marks are light or dark, measured from its
    /// preview's pixels the first time it's asked and kept with it. None
    /// when it can't be read, or isn't measured within a few seconds (it
    /// is kept when it is).
    pub async fn image_tone(self: &Arc<Self>, image: &ImageRef) -> Option<ImageTone> {
        if let Some(measured) = self.measured.get(image) {
            return measured.tone;
        }
        let catalog = Arc::clone(self);
        let image = image.clone();
        let measuring = tokio::spawn(async move { catalog.measure(image).await });
        tokio::time::timeout(TONE_WAIT, measuring)
            .await
            .ok()?
            .ok()
            .flatten()
    }

    async fn measure(&self, image: ImageRef) -> Option<ImageTone> {
        let fetched = match self.image_provider(&image) {
            Ok(plugin) => Self::fetch_from(&plugin, &image, true).await,
            Err(error) => Err(error),
        };
        let (mime, bytes) = match fetched {
            Ok(fetched) => fetched,
            Err(error) => {
                // Not kept: a provider that's down now may answer later.
                tracing::debug!(provider = %image.provider, %error, "image to measure failed");
                return None;
            }
        };
        let bytes: Arc<[u8]> = bytes.into();
        let tone = tokio::task::spawn_blocking({
            let bytes = Arc::clone(&bytes);
            move || image_tone::measure(&bytes)
        })
        .await
        .ok()
        .flatten();
        let preview =
            (mime.starts_with("image/") && bytes.len() <= MAX_KEPT_BYTES).then_some((mime, bytes));
        self.measured.put(image, Measured { tone, preview });
        tone
    }

    fn image_provider(&self, image: &ImageRef) -> Result<Arc<LoadedPlugin>, CatalogError> {
        self.metadata
            .registry()
            .get_plugin(&PluginId(image.provider.clone()))
            .filter(|p| p.exports(HookKind::Discovery) && p.exports(HookKind::Image))
            .ok_or(CatalogError::NotFound)
    }

    async fn fetch_from(
        plugin: &LoadedPlugin,
        image: &ImageRef,
        preview: bool,
    ) -> Result<(String, Vec<u8>), CatalogError> {
        match plugin
            .call_fetch_candidate(image.handle.clone(), preview)
            .await
        {
            Ok(Ok((meta, bytes))) => Ok((meta.mime, bytes)),
            Ok(Err(e)) => Err(CatalogError::Provider {
                provider: image.provider.clone(),
                error: image_error(e),
            }),
            Err(e) => Err(CatalogError::Provider {
                provider: image.provider.clone(),
                error: ProviderError::from(e),
            }),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn to_wit_request(list: &BrowseList) -> disc::BrowseRequest {
    use disc::BrowseRequest as R;
    match list {
        BrowseList::Trending { weekly } => R::Trending(if *weekly {
            disc::TrendWindow::Week
        } else {
            disc::TrendWindow::Day
        }),
        BrowseList::Popular => R::Popular,
        BrowseList::Upcoming => R::Upcoming,
        BrowseList::NowShowing => R::NowShowing,
        BrowseList::TopRated => R::TopRated,
        BrowseList::Recommended(id) => R::Recommended(to_wit_id(id)),
        BrowseList::Similar(id) => R::Similar(to_wit_id(id)),
        BrowseList::PersonCredits(id) => R::PersonCredits(to_wit_id(id)),
        BrowseList::Collection(id) => R::Collection(to_wit_id(id)),
        BrowseList::Search(q) => R::Search(q.clone()),
        BrowseList::Filtered(f) => R::Filtered(disc::TitleFilter {
            genres: f.genres.clone(),
            genre_match: if f.all_genres {
                disc::MatchMode::All
            } else {
                disc::MatchMode::Any
            },
            studios: f.studios.clone(),
            networks: f.networks.clone(),
            keywords: f.keywords.clone(),
            streaming_services: f.streaming_services.clone(),
            released_from: f.released_from.clone(),
            released_to: f.released_to.clone(),
            min_rating: f.min_rating_tenths.map(|t| f32::from(t) / 10.0),
            min_votes: f.min_votes,
            min_runtime: f.min_runtime,
            max_runtime: f.max_runtime,
            original_language: f.original_language.clone(),
            sort: match f.sort {
                SortKey::Popularity => disc::SortKey::Popularity,
                SortKey::Rating => disc::SortKey::Rating,
                SortKey::ReleaseDate => disc::SortKey::ReleaseDate,
                SortKey::Title => disc::SortKey::Title,
            },
            ascending: f.ascending,
        }),
    }
}

fn to_wit_facet(facet: Facet) -> disc::Facet {
    match facet {
        Facet::Genre => disc::Facet::Genre,
        Facet::Studio => disc::Facet::Studio,
        Facet::Network => disc::Facet::Network,
        Facet::Keyword => disc::Facet::Keyword,
        Facet::StreamingService => disc::Facet::StreamingService,
        Facet::Language => disc::Facet::Language,
        Facet::Region => disc::Facet::Region,
    }
}

fn image(provider: &str, handle: Option<String>) -> Option<ImageRef> {
    handle
        .filter(|h| !h.is_empty() && h.len() <= 512)
        .map(|handle| ImageRef {
            provider: provider.to_string(),
            handle,
        })
}

fn item(provider: &str, i: disc::DiscoverItem) -> CatalogItem {
    CatalogItem {
        provider: provider.to_string(),
        kind: from_wit_work_kind(i.kind),
        external_ids: from_wit_ids(i.external_ids),
        title: i.title,
        original_title: i.original_title,
        year: i.year,
        release_date: i.release_date,
        overview: i.overview,
        poster: image(provider, i.poster),
        backdrop: image(provider, i.backdrop),
        popularity: i.popularity,
        rating: i.rating.filter(|r| (0.0..=10.0).contains(r)),
        genres: i.genres,
        original_language: i.original_language,
        credit: i.credit,
    }
}

fn person(provider: &str, p: disc::DiscoverPerson) -> CatalogPerson {
    CatalogPerson {
        name: p.name,
        role: p.role,
        external_ids: from_wit_ids(p.external_ids),
        photo: image(provider, p.photo),
    }
}

fn season(provider: &str, s: disc::DiscoverSeason) -> CatalogSeason {
    let aired = if s.episodes.is_empty() {
        s.aired_count
    } else {
        let today = time::OffsetDateTime::now_utc().date();
        let aired = s
            .episodes
            .iter()
            .filter(|e| e.air_date.as_deref().is_some_and(|d| aired_by(d, today)))
            .count();
        Some(u32::try_from(aired).unwrap_or(u32::MAX))
    };
    CatalogSeason {
        number: s.number,
        title: s.title,
        air_date: s.air_date,
        episode_count: s.episode_count,
        aired,
        poster: image(provider, s.poster),
        overview: s.overview,
        episodes: s
            .episodes
            .into_iter()
            .map(|e| CatalogEpisode {
                season: e.season,
                episode: e.episode,
                title: e.title,
                air_date: e.air_date,
                runtime_ms: e.runtime_ms,
                overview: e.overview,
                still: image(provider, e.still),
                external_ids: from_wit_ids(e.external_ids),
            })
            .collect(),
    }
}

/// Whether an air date (`YYYY-MM-DD`, perhaps with a time after it) is
/// `today` or before.
fn aired_by(date: &str, today: time::Date) -> bool {
    time::Date::parse(
        date.get(..10).unwrap_or(date),
        &time::macros::format_description!("[year]-[month]-[day]"),
    )
    .is_ok_and(|d| d <= today)
}

fn from_wit_work_kind(kind: plugin_types::WorkKind) -> WorkKind {
    use plugin_types::WorkKind as W;
    match kind {
        W::Movie => WorkKind::Movie,
        W::Series => WorkKind::Series,
        W::Season => WorkKind::Season,
        W::Episode => WorkKind::Episode,
        W::Album => WorkKind::Album,
        W::Track => WorkKind::Track,
        W::Artist => WorkKind::Artist,
        W::AudioBook => WorkKind::AudioBook,
        W::Photo => WorkKind::Photo,
        W::Book => WorkKind::Book,
    }
}

fn image_error(
    error: crate::bindings::metadata_and_image::noflex::plugin::types::PluginError,
) -> ProviderError {
    use crate::bindings::metadata_and_image::noflex::plugin::types::PluginError as E;
    match error {
        E::RateLimited(retry_after_secs) => ProviderError::RateLimited { retry_after_secs },
        E::Unavailable(m) => ProviderError::Unavailable(m),
        E::NotFound => ProviderError::NotFound,
        E::BadInput(m) | E::Internal(m) | E::Trapped(m) | E::CapabilityDenied(m) => {
            ProviderError::Failed(m)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_filters_share_a_cache_key_whatever_their_order() {
        let built = |genres: &[&str], studios: &[&str]| {
            TitleFilter {
                genres: genres.iter().map(|g| (*g).to_string()).collect(),
                studios: studios.iter().map(|s| (*s).to_string()).collect(),
                ..TitleFilter::default()
            }
            .normalized()
        };
        assert_eq!(
            built(&["878", "28", "28"], &["420", " "]),
            built(&["28", "878"], &["420"])
        );
        let many: Vec<String> = (0..100).map(|n| n.to_string()).collect();
        let capped = TitleFilter {
            keywords: many,
            ..TitleFilter::default()
        }
        .normalized();
        assert_eq!(capped.keywords.len(), MAX_FILTER_IDS);
    }

    #[test]
    fn a_filter_reaches_the_plugin_as_it_was_asked() {
        let filter = TitleFilter {
            genres: vec!["18".into()],
            all_genres: true,
            min_rating_tenths: Some(75),
            sort: SortKey::ReleaseDate,
            ascending: true,
            ..TitleFilter::default()
        };
        let disc::BrowseRequest::Filtered(wit) = to_wit_request(&BrowseList::Filtered(filter))
        else {
            panic!("not a filtered browse");
        };
        assert_eq!(wit.genres, ["18"]);
        assert!(matches!(wit.genre_match, disc::MatchMode::All));
        assert_eq!(wit.min_rating, Some(7.5));
        assert!(matches!(wit.sort, disc::SortKey::ReleaseDate));
        assert!(wit.ascending);
    }
}
