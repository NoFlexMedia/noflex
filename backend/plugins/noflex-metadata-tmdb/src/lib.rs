// SPDX-License-Identifier: AGPL-3.0-only
//
// TMDb metadata, image and discovery provider — first-party WASM plugin.
//
// All egress goes through `host-net` to the manifest's two hosts: the v3
// API for search/details/image listings and the image CDN for bytes. The
// API key is NoFlex's shared one unless an operator sets the `api_key`
// secret (a v4 read token or a v3 key), i.e. `tmdb.toml` in a secret tier.
// Request building and parsing live in `api` so they are testable
// off-target; this module is only the WIT glue. External-id conventions
// are documented at the top of `api.rs`.
//
// Season and episode matches need no request: the host's search hints
// name the parent series' TMDb id and the season/episode numbers, from
// which the child's id follows; `fetch` then fails for numbers TMDb does
// not have.
//
// Credited people carry `person/{id}` ids, which `image::fetch` answers
// with their photo: from the credit's own profile path when a recent
// fetch saw one, else from the person's photo listing. `fetch_person`
// answers them, or an IMDb `nm…` id, with the person's biography and dates.
//
// Discovery browses TMDb's lists, its `/discover` filters, a title's
// details and a person for viewers, keeping list pages an hour, a filter's
// choices a day and the rest six hours, and coalescing identical
// concurrent requests. Its images are handles (`discover`) that
// `image::fetch_candidate` serves, so clients never reach TMDb.

mod api;
mod discover;

#[cfg(target_arch = "wasm32")]
mod guest {
    // The canonical `catalog-plugin` world plus WASI 0.3's
    // monotonic clock, whose async `wait-until` lets the pacer sleep
    // without blocking the instance's other calls.
    wit_bindgen::generate!({
        inline: r#"
            package noflex:tmdb;

            world tmdb {
                include noflex:plugin/catalog-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:tmdb/tmdb",
        generate_all,
    });

    /// Embedded plugin manifest, preserved as a custom section in the
    /// final component so the host can read it without a post-build step.
    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use std::{collections::HashSet, future::Future, time::Duration};

    use exports::noflex::plugin::{background, discovery, image, metadata};
    use noflex::plugin::{
        host_net, host_secrets,
        types::{
            ExternalId, ImageKind, MetadataImage, MetadataPerson, PluginError, Rating, WorkKind,
        },
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache, matching, pace::Pacer};

    use crate::{
        api::{self, ArtKind, CandidateHandle, FindSource, IdKind, Images, SearchKind, TmdbId},
        discover::{self, Art, Choice, Kind, List, Lookup, Window},
    };

    const TIMEOUT_MS: u32 = 15_000;
    const IMAGE_TIMEOUT_MS: u32 = 60_000;
    const SECRET_KEY: &str = "api_key";
    /// Top search results whose alternative titles are fetched when none
    /// matches confidently: TMDb ranks the likely film near the top.
    const ALTERNATIVE_TITLE_LOOKUPS: usize = 3;

    /// ~40 requests/s against TMDb's ~50; queue at most 10s so a
    /// waiting call stays inside the host's call deadline.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(25_000_000, 10_000_000_000));
    /// Read once: every secret read is audit-logged host-side.
    static API_KEY: Shared<Option<String>> = Shared::new(|| None);
    /// Ten minutes covers the host fetching each kind of one record.
    static LISTINGS: Shared<TtlCache<String, Images>> =
        Shared::new(|| TtlCache::new(64, Duration::from_secs(600)));
    /// Series → every episode with its title, for finding the one a file
    /// names. Ten minutes covers the host working through a series.
    static EPISODES: Shared<TtlCache<u64, Vec<api::ListedEpisode>>> =
        Shared::new(|| TtlCache::new(64, Duration::from_secs(600)));
    /// Person id → photo path from the credits a fetch just parsed, so
    /// the host's photo requests that follow need no listing request.
    static PROFILES: Shared<TtlCache<u64, String>> =
        Shared::new(|| TtlCache::new(1024, Duration::from_secs(3600)));

    /// Lists change through the day; an hour keeps a household's browsing
    /// to a request per page.
    const LIST_TTL: Duration = Duration::from_secs(3600);
    /// A title's details, a season or a person rarely change within a day.
    const DETAILS_TTL: Duration = Duration::from_secs(6 * 3600);
    static PAGES: Shared<TtlCache<String, discover::Page>> =
        Shared::new(|| TtlCache::new(128, LIST_TTL));
    /// A person's credits of one kind, which TMDb answers whole.
    static CREDITS: Shared<TtlCache<String, Vec<discover::Item>>> =
        Shared::new(|| TtlCache::new(16, LIST_TTL));
    static DETAILS: Shared<TtlCache<String, discover::Details>> =
        Shared::new(|| TtlCache::new(64, DETAILS_TTL));
    static COLLECTIONS: Shared<TtlCache<String, discover::Collection>> =
        Shared::new(|| TtlCache::new(32, DETAILS_TTL));
    static SEASONS: Shared<TtlCache<String, discover::Season>> =
        Shared::new(|| TtlCache::new(64, DETAILS_TTL));
    static PEOPLE: Shared<TtlCache<String, discover::PersonDetails>> =
        Shared::new(|| TtlCache::new(64, DETAILS_TTL));
    /// Genres, services, languages and regions change a few times a year;
    /// a company's or keyword's name hardly ever.
    const CHOICES_TTL: Duration = Duration::from_secs(24 * 3600);
    static CHOICES: Shared<TtlCache<String, Vec<Choice>>> =
        Shared::new(|| TtlCache::new(64, CHOICES_TTL));
    /// One company, keyword or network a shared filter named, by URL.
    static NAMES: Shared<TtlCache<String, Option<Choice>>> =
        Shared::new(|| TtlCache::new(256, CHOICES_TTL));
    /// Discovery requests some call is making now, by URL.
    static IN_FLIGHT: Shared<HashSet<String>> = Shared::new(HashSet::new);
    /// How often a call waiting on another's identical request checks back.
    const POLL_NS: u64 = 50_000_000;

    fn now() -> u64 {
        wasi::clocks::monotonic_clock::now()
    }

    async fn paced() -> Result<(), PluginError> {
        let now = now();
        let slot = PACER
            .with(|pacer| pacer.reserve(now))
            .map_err(PluginError::RateLimited)?;
        if slot > now {
            wasi::clocks::monotonic_clock::wait_until(slot).await;
        }
        Ok(())
    }

    async fn api_key() -> Result<String, PluginError> {
        if let Some(key) = API_KEY.with(|k| k.clone()) {
            return Ok(key);
        }
        let secret = match host_secrets::read(SECRET_KEY.into()).await {
            Ok(value) => Some(value),
            // The host's answer when no tier sets it, which is the usual case.
            Err(PluginError::Unavailable(_)) => None,
            Err(e) => {
                return Err(PluginError::Unavailable(format!(
                    "tmdb: secret `{SECRET_KEY}` unreadable: {e:?}"
                )));
            }
        };
        let key = api::key_to_use(secret.as_deref()).to_string();
        API_KEY.with(|k| *k = Some(key.clone()));
        Ok(key)
    }

    fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
        headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Every episode of the series, specials included.
    async fn listing_of(series: u64) -> Result<Vec<api::ListedEpisode>, PluginError> {
        if let Some(listing) = EPISODES.with(|c| c.get(&series)) {
            return Ok(listing);
        }
        let body = get_api(api::seasons_url(series)).await?;
        let seasons = api::parse_season_numbers(&body).map_err(PluginError::Internal)?;
        let mut listing = Vec::new();
        for chunk in seasons.chunks(api::SEASONS_PER_LISTING) {
            let body = get_api(api::listing_url(series, chunk)).await?;
            listing.extend(api::parse_listing(&body).map_err(PluginError::Internal)?);
        }
        EPISODES.with(|c| c.put(series, listing.clone()));
        Ok(listing)
    }

    async fn get_api(url: String) -> Result<Vec<u8>, PluginError> {
        let key = api_key().await?;
        paced().await?;
        let (url, headers) = api::authorize(&url, &key);
        let response = host_net::request(host_net::HttpRequest {
            method: "GET".into(),
            url,
            headers,
            body: None,
            timeout_ms: Some(TIMEOUT_MS),
        })
        .await
        .map_err(|e| PluginError::Unavailable(format!("tmdb request failed: {e:?}")))?;
        match response.status {
            200 => Ok(response.body),
            // A rotated key needs a fresh read.
            401 => {
                API_KEY.with(|k| *k = None);
                Err(PluginError::Unavailable("tmdb rejected the API key".into()))
            }
            404 => Err(PluginError::NotFound),
            429 => {
                let retry_after = header(&response.headers, "retry-after")
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(1);
                PACER.with(|pacer| pacer.back_off(now(), retry_after));
                Err(PluginError::RateLimited(retry_after))
            }
            status => Err(PluginError::Unavailable(format!("tmdb answered {status}"))),
        }
    }

    /// Image CDN bytes plus the response content type. The CDN needs no
    /// key and is not rate-limited like the API.
    async fn download(url: String) -> Result<(Vec<u8>, Option<String>), PluginError> {
        let response = host_net::request(host_net::HttpRequest {
            method: "GET".into(),
            url,
            headers: vec![("user-agent".into(), api::USER_AGENT.into())],
            body: None,
            timeout_ms: Some(IMAGE_TIMEOUT_MS),
        })
        .await
        .map_err(|e| PluginError::Unavailable(format!("tmdb image request failed: {e:?}")))?;
        match response.status {
            200 => {
                let mime = header(&response.headers, "content-type").map(str::to_string);
                Ok((response.body, mime))
            }
            404 => Err(PluginError::NotFound),
            status => Err(PluginError::Unavailable(format!(
                "tmdb image CDN answered {status}"
            ))),
        }
    }

    const TMDB: &str = "tmdb";
    const IMDB: &str = "imdb";
    const TVDB: &str = "tvdb";

    fn tmdb_id(value: String) -> ExternalId {
        ExternalId {
            namespace: TMDB.into(),
            value,
        }
    }

    /// The TMDb record behind `id`: TMDb ids parse directly, IMDb and TVDB
    /// ids resolve through `/find`. Any other namespace is `not-found`, so
    /// the host moves on to the next provider.
    async fn resolve(id: &ExternalId) -> Result<TmdbId, PluginError> {
        let (source, value) = match id.namespace.as_str() {
            TMDB => {
                return TmdbId::parse(&id.value).map_err(PluginError::BadInput);
            }
            IMDB => (FindSource::Imdb, id.value.as_str()),
            TVDB => (
                FindSource::Tvdb,
                api::tvdb_record_number(&id.value).ok_or(PluginError::NotFound)?,
            ),
            _ => return Err(PluginError::NotFound),
        };
        let body = get_api(api::find_url(source, value)).await?;
        api::parse_find(&body, source == FindSource::Tvdb)
            .map_err(PluginError::Internal)?
            .ok_or(PluginError::NotFound)
    }

    fn wit_kind(kind: ArtKind) -> ImageKind {
        match kind {
            ArtKind::Primary => ImageKind::Primary,
            ArtKind::Backdrop => ImageKind::Backdrop,
            ArtKind::Logo => ImageKind::Logo,
            ArtKind::Thumb => ImageKind::Thumb,
        }
    }

    fn art_kind(kind: ImageKind) -> Option<ArtKind> {
        Some(match kind {
            ImageKind::Primary => ArtKind::Primary,
            ImageKind::Backdrop => ArtKind::Backdrop,
            ImageKind::Logo => ArtKind::Logo,
            ImageKind::Thumb => ArtKind::Thumb,
            _ => return None,
        })
    }

    fn remember_profiles(payload: &api::Payload) {
        PROFILES.with(|cache| {
            for person in &payload.people {
                if let (Some(id), Some(path)) = (person.id, &person.profile) {
                    cache.put(id, path.clone());
                }
            }
        });
    }

    /// The photo of TMDb person `id` as a CDN file path.
    async fn profile_path(id: u64) -> Result<String, PluginError> {
        if let Some(path) = PROFILES.with(|c| c.get(&id)) {
            return Ok(path);
        }
        let body = get_api(api::person_images_url(id)).await?;
        let images = api::parse_images(&body).map_err(PluginError::Internal)?;
        let path = api::best_profile(&images).ok_or(PluginError::NotFound)?;
        PROFILES.with(|c| c.put(id, path.clone()));
        Ok(path)
    }

    /// `bytes` as the read end of a stream the host can drain.
    fn stream_of(bytes: Vec<u8>) -> wit_bindgen::StreamReader<u8> {
        let (mut writer, reader) = wit_stream::new::<u8>();
        // The host reads only after the export returns the read end, so an
        // inline (backpressured) write would deadlock.
        wit_bindgen::spawn_local(async move {
            writer.write_all(bytes).await;
        });
        reader
    }

    /// The image listing of `tmdb` narrowed to `language` (all languages
    /// when `None`), from the cache or a request.
    async fn listing(tmdb: TmdbId, language: Option<&str>) -> Result<Images, PluginError> {
        let key = listing_key(tmdb, language);
        if let Some(images) = LISTINGS.with(|c| c.get(&key)) {
            return Ok(images);
        }
        let body = get_api(api::images_url(tmdb, language)).await?;
        let images = api::parse_images(&body).map_err(PluginError::Internal)?;
        LISTINGS.with(|c| c.put(key, images.clone()));
        Ok(images)
    }

    fn to_wit(payload: api::Payload) -> metadata::MetadataPayload {
        metadata::MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids: payload
                .ids
                .into_iter()
                .map(|(kind, value)| ExternalId {
                    namespace: kind.namespace().into(),
                    value,
                })
                .collect(),
            title: payload.title,
            sort_title: None,
            original_title: payload.original_title,
            year: payload.year,
            release_date: payload.release_date,
            overview: payload.overview,
            tagline: payload.tagline,
            runtime_ms: payload.runtime_ms,
            genres: payload.genres,
            studios: payload.studios,
            people: payload
                .people
                .into_iter()
                .map(|p| MetadataPerson {
                    name: p.name,
                    role: p.role,
                    character: p.character,
                    external_ids: p
                        .id
                        .map(|id| tmdb_id(format!("person/{id}")))
                        .into_iter()
                        .collect(),
                    // Credits carry none of these; `fetch_person` does.
                    biography: None,
                    born: None,
                    died: None,
                    birthplace: None,
                })
                .collect(),
            images: payload
                .images
                .into_iter()
                .map(|a| MetadataImage {
                    kind: wit_kind(a.kind),
                    url: a.url,
                    language: a.language,
                    width: a.width,
                    height: a.height,
                })
                .collect(),
            rating: payload.rating,
            ratings: payload
                .score
                .map(|score| Rating {
                    source: "tmdb".into(),
                    value: score.average,
                    scale: 10.0,
                    votes: score.votes,
                })
                .into_iter()
                .collect(),
            original_language: payload.original_language,
            origin_countries: payload.origin_countries,
            keywords: payload.keywords,
            budget_usd: payload.budget_usd,
            book: None,
        }
    }

    /// Takes a URL out of [`IN_FLIGHT`] however its call ends, a cancelled
    /// one included.
    struct Flight(String);

    impl Drop for Flight {
        fn drop(&mut self) {
            IN_FLIGHT.with(|set| set.remove(&self.0));
        }
    }

    /// `key`'s value from `cache`, or from `fetch` once however many calls
    /// ask at the same time: the rest wait for the first and read what it
    /// cached. A failure isn't cached, so a waiter then tries itself.
    async fn coalesced<T: Clone>(
        key: String,
        cache: &'static Shared<TtlCache<String, T>>,
        fetch: impl Future<Output = Result<T, PluginError>>,
    ) -> Result<T, PluginError> {
        let _flight = loop {
            if let Some(value) = cache.with(|c| c.get(&key)) {
                return Ok(value);
            }
            if IN_FLIGHT.with(|set| set.insert(key.clone())) {
                break Flight(key.clone());
            }
            wasi::clocks::monotonic_clock::wait_for(POLL_NS).await;
        };
        let value = fetch.await?;
        cache.with(|c| c.put(key, value.clone()));
        Ok(value)
    }

    fn discover_kind(kind: WorkKind) -> Result<Kind, PluginError> {
        match kind {
            WorkKind::Movie => Ok(Kind::Movie),
            WorkKind::Series => Ok(Kind::Series),
            _ => Err(PluginError::BadInput(
                "tmdb: discovery lists only films and series".into(),
            )),
        }
    }

    /// The TMDb number of the `kind` title `id` names, resolving IMDb and
    /// TVDB ids through `/find`.
    async fn title_id(kind: Kind, id: &ExternalId) -> Result<u64, PluginError> {
        match (kind, resolve(id).await?) {
            (Kind::Movie, TmdbId::Movie(n)) | (Kind::Series, TmdbId::Series(n)) => Ok(n),
            _ => Err(PluginError::BadInput(format!(
                "tmdb: {} doesn't name a {}",
                id.value,
                if kind == Kind::Movie {
                    "film"
                } else {
                    "series"
                }
            ))),
        }
    }

    fn tmdb_number(
        id: &ExternalId,
        parse: fn(&str) -> Option<u64>,
        what: &str,
    ) -> Result<u64, PluginError> {
        (id.namespace == TMDB)
            .then(|| parse(&id.value))
            .flatten()
            .ok_or_else(|| PluginError::BadInput(format!("tmdb: not a TMDb {what} id")))
    }

    async fn collection(
        id: u64,
        language: Option<&str>,
    ) -> Result<discover::Collection, PluginError> {
        let url = discover::collection_url(id, language);
        coalesced(url.clone(), &COLLECTIONS, async {
            let body = get_api(url).await?;
            discover::parse_collection(&body).map_err(PluginError::Internal)
        })
        .await
    }

    fn wit_ids(ids: Vec<(IdKind, String)>) -> Vec<ExternalId> {
        ids.into_iter()
            .map(|(kind, value)| ExternalId {
                namespace: kind.namespace().into(),
                value,
            })
            .collect()
    }

    fn wit_item(item: discover::Item) -> discovery::DiscoverItem {
        discovery::DiscoverItem {
            kind: if item.series {
                WorkKind::Series
            } else {
                WorkKind::Movie
            },
            external_ids: wit_ids(item.ids),
            title: item.title,
            original_title: item.original_title,
            year: item.year,
            release_date: item.release_date,
            overview: item.overview,
            poster: item.poster,
            backdrop: item.backdrop,
            popularity: item.popularity,
            rating: item.rating,
            genres: item.genres,
            original_language: item.original_language,
            credit: item.credit,
        }
    }

    fn wit_page(page: discover::Page) -> discovery::DiscoverPage {
        discovery::DiscoverPage {
            items: page.items.into_iter().map(wit_item).collect(),
            page: page.page,
            total_pages: page.total_pages,
            total_results: page.total_results,
        }
    }

    fn wit_choice(choice: Choice) -> discovery::Choice {
        discovery::Choice {
            id: choice.id,
            name: choice.name,
            image: choice.image,
        }
    }

    fn wit_filter(f: discovery::TitleFilter) -> discover::Filter {
        discover::Filter {
            genres: f.genres,
            all_genres: f.genre_match == discovery::MatchMode::All,
            studios: f.studios,
            networks: f.networks,
            keywords: f.keywords,
            services: f.streaming_services,
            released_from: f.released_from,
            released_to: f.released_to,
            min_rating: f.min_rating,
            min_votes: f.min_votes,
            min_runtime: f.min_runtime,
            max_runtime: f.max_runtime,
            original_language: f.original_language,
            sort: match f.sort {
                discovery::SortKey::Popularity => discover::Sort::Popularity,
                discovery::SortKey::Rating => discover::Sort::Rating,
                discovery::SortKey::ReleaseDate => discover::Sort::ReleaseDate,
                discovery::SortKey::Title => discover::Sort::Title,
            },
            ascending: f.ascending,
        }
    }

    /// A list TMDb answers whole, from the cache or `url`.
    async fn choice_list(
        url: String,
        parse: impl FnOnce(&[u8]) -> Result<Vec<Choice>, String>,
    ) -> Result<Vec<Choice>, PluginError> {
        coalesced(url.clone(), &CHOICES, async {
            let body = get_api(url).await?;
            parse(&body).map_err(PluginError::Internal)
        })
        .await
    }

    /// One page of `list`, from the cache or a request.
    async fn page_of(
        kind: Kind,
        list: &List,
        page: u32,
        language: Option<&str>,
        region: Option<&str>,
    ) -> Result<discover::Page, PluginError> {
        let Some(url) = discover::list_url(kind, list, page, language, region) else {
            return Ok(discover::Page::default());
        };
        let upcoming = *list == List::Upcoming;
        coalesced(url.clone(), &PAGES, async {
            let body = get_api(url).await?;
            discover::parse_page(kind, &body, upcoming).map_err(PluginError::Internal)
        })
        .await
    }

    /// A kind's genres, each with a backdrop from a popular title in it: the
    /// most popular titles cover most genres in two requests, and a genre
    /// they miss asks for its own.
    async fn genres(kind: Kind, language: Option<&str>) -> Result<Vec<Choice>, PluginError> {
        let names = discover::genres_url(kind, language);
        let key = format!("{names}#art");
        coalesced(key, &CHOICES, async {
            let mut genres = choice_list(names, discover::parse_genres).await?;
            let popular = List::Filtered(Box::default());
            let mut titles = Vec::new();
            for page in 1..=2 {
                titles.extend(page_of(kind, &popular, page, None, None).await?.items);
            }
            for genre in discover::genre_backdrops(&mut genres, &titles) {
                // Art is a nicety: a genre without it still browses.
                let url = discover::genre_titles_url(kind, genre);
                let Ok(page) = coalesced(url.clone(), &PAGES, async {
                    let body = get_api(url).await?;
                    discover::parse_page(kind, &body, false).map_err(PluginError::Internal)
                })
                .await
                else {
                    continue;
                };
                discover::genre_backdrops(&mut genres, &page.items);
            }
            Ok(genres)
        })
        .await
    }

    /// The companies, keywords or networks `ids` name, in their order;
    /// ids TMDb doesn't know are left out.
    async fn named(what: Lookup, ids: Vec<String>) -> Result<Vec<Choice>, PluginError> {
        let curated = match what {
            Lookup::Network => discover::curated(discover::NETWORKS),
            Lookup::Company => discover::curated(discover::STUDIOS),
            Lookup::Keyword => Vec::new(),
        };
        let mut out = Vec::new();
        for id in ids {
            if let Some(known) = curated.iter().find(|c| c.id == id) {
                out.push(known.clone());
                continue;
            }
            let Some(url) = discover::named_url(what, &id) else {
                continue;
            };
            let found = coalesced(url.clone(), &NAMES, async {
                match get_api(url).await {
                    Ok(body) => discover::parse_named(&body).map_err(PluginError::Internal),
                    Err(PluginError::NotFound) => Ok(None),
                    Err(e) => Err(e),
                }
            })
            .await?;
            out.extend(found);
        }
        Ok(out)
    }

    fn wit_person(person: discover::Person) -> discovery::DiscoverPerson {
        discovery::DiscoverPerson {
            name: person.name,
            role: person.role,
            external_ids: person
                .id
                .map(|id| tmdb_id(format!("person/{id}")))
                .into_iter()
                .collect(),
            photo: person.photo,
        }
    }

    fn wit_season(season: discover::Season) -> discovery::DiscoverSeason {
        discovery::DiscoverSeason {
            number: season.number,
            title: season.title,
            air_date: season.air_date,
            episode_count: season.episode_count,
            aired_count: season.aired_count,
            poster: season.poster,
            overview: season.overview,
            episodes: season
                .episodes
                .into_iter()
                .map(|e| discovery::DiscoverEpisode {
                    season: e.season,
                    episode: e.episode,
                    title: e.title,
                    air_date: e.air_date,
                    runtime_ms: e.runtime_ms,
                    overview: e.overview,
                    still: e.still,
                    external_ids: wit_ids(e.ids),
                })
                .collect(),
        }
    }

    fn wit_collection(collection: discover::Collection) -> discovery::DiscoverCollection {
        discovery::DiscoverCollection {
            id: tmdb_id(format!("collection/{}", collection.id)),
            name: collection.name,
            overview: collection.overview,
            poster: collection.poster,
            backdrop: collection.backdrop,
            parts: collection.parts.into_iter().map(wit_item).collect(),
        }
    }

    /// Discovery's people are likely the next photos the host asks for.
    fn remember_people<'a>(people: impl IntoIterator<Item = &'a discover::Person>) {
        PROFILES.with(|cache| {
            for person in people {
                if let (Some(id), Some(path)) = (person.id, &person.profile) {
                    cache.put(id, path.clone());
                }
            }
        });
    }

    fn listing_key(id: TmdbId, language: Option<&str>) -> String {
        format!("{}|{}", id.path(), language.unwrap_or("*"))
    }

    struct Tmdb;

    impl metadata::Guest for Tmdb {
        fn attribution() -> Option<metadata::ProviderAttribution> {
            Some(metadata::ProviderAttribution {
                // TMDB's required clause, word for word, with "product" for its
                // bracket. Their terms also ask that the logo is not recoloured
                // or reshaped.
                text: "This product uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB."
                    .into(),
                url: Some("https://www.themoviedb.org".into()),
                logo: Some(include_bytes!("../assets/tmdb-logo.svg").to_vec()),
            })
        }

        fn supports(kind: metadata::WorkKind) -> bool {
            matches!(
                kind,
                metadata::WorkKind::Movie
                    | metadata::WorkKind::Series
                    | metadata::WorkKind::Season
                    | metadata::WorkKind::Episode,
            )
        }

        async fn search(
            query: metadata::SearchQuery,
        ) -> Result<Vec<metadata::MetadataMatch>, metadata::PluginError> {
            let kind = match query.kind {
                metadata::WorkKind::Movie => SearchKind::Movie,
                metadata::WorkKind::Series => SearchKind::Series,
                metadata::WorkKind::Season | metadata::WorkKind::Episode => {
                    let episode = query.kind == metadata::WorkKind::Episode;
                    let Some(id) = api::child_from_hints(&query.hints, episode) else {
                        return Ok(Vec::new());
                    };
                    let (id, title, confidence) = match id {
                        TmdbId::Episode {
                            series,
                            season,
                            episode,
                        } => {
                            let listing = listing_of(series).await?;
                            let listed: Vec<_> = listing
                                .iter()
                                .map(|e| matching::ListedEpisode {
                                    season: e.season,
                                    episode: e.episode,
                                    title: &e.title,
                                })
                                .collect();
                            let Some((found, confidence)) =
                                matching::episode_in(season, episode, &query.title, &listed)
                            else {
                                return Ok(Vec::new());
                            };
                            let id = TmdbId::Episode {
                                series,
                                season: found.season,
                                episode: found.episode,
                            };
                            (id, found.title.to_string(), confidence)
                        }
                        id => (id, query.title.clone(), 1.0),
                    };
                    return Ok(vec![metadata::MetadataMatch {
                        external_id: ExternalId {
                            namespace: "tmdb".into(),
                            value: id.path(),
                        },
                        title,
                        year: query.year,
                        confidence,
                    }]);
                }
                _ => {
                    return Err(PluginError::BadInput("tmdb: unsupported work kind".into()));
                }
            };
            let mut hits = Vec::new();
            for (title, year) in matching::search_attempts(&query.title, query.year) {
                let body = get_api(api::search_url(kind, title, year)).await?;
                hits = api::parse_search_hits(kind, &body).map_err(PluginError::Internal)?;
                if !hits.is_empty() {
                    break;
                }
            }
            let mut matches = api::rank_hits(&hits, &query.title, query.year);
            // The file may name a top result as it's known elsewhere ("Harry
            // Potter and the Sorcerer's Stone"), which TMDb searched but
            // doesn't list.
            if matches
                .first()
                .is_none_or(|m| m.confidence < matching::CONFIDENT)
            {
                for hit in hits.iter_mut().take(ALTERNATIVE_TITLE_LOOKUPS) {
                    let Some(url) = api::alternative_titles_url(hit.id) else {
                        continue;
                    };
                    let body = get_api(url).await?;
                    hit.aliases
                        .extend(api::parse_alternative_titles(&body).unwrap_or_default());
                }
                matches = api::rank_hits(&hits, &query.title, query.year);
            }
            Ok(matches
                .into_iter()
                .map(|m| metadata::MetadataMatch {
                    external_id: tmdb_id(m.id.path()),
                    title: m.title,
                    year: m.year,
                    confidence: m.confidence,
                })
                .collect())
        }

        async fn fetch(
            id: metadata::ExternalId,
        ) -> Result<metadata::MetadataPayload, metadata::PluginError> {
            let tmdb = resolve(&id).await?;
            let body = get_api(api::details_url(tmdb)).await?;
            let payload = api::parse_details(tmdb, &body).map_err(PluginError::Internal)?;
            // The details response already carries the English listing.
            if let Ok(images) = api::parse_images_appended(&body) {
                LISTINGS.with(|c| c.put(listing_key(tmdb, Some("en")), images));
            }
            remember_profiles(&payload);
            Ok(to_wit(payload))
        }

        async fn fetch_children(
            parent: metadata::ExternalId,
            _parent_work: metadata::WorkId,
        ) -> Result<Vec<metadata::MetadataPayload>, metadata::PluginError> {
            let tmdb = resolve(&parent).await?;
            if !matches!(tmdb, TmdbId::Series(_) | TmdbId::Season { .. }) {
                return Ok(Vec::new());
            }
            let body = get_api(api::details_url(tmdb)).await?;
            let children = api::parse_children(tmdb, &body).map_err(PluginError::Internal)?;
            children.iter().for_each(remember_profiles);
            Ok(children.into_iter().map(to_wit).collect())
        }

        async fn fetch_person(
            id: metadata::ExternalId,
        ) -> Result<MetadataPerson, metadata::PluginError> {
            let number = match id.namespace.as_str() {
                TMDB => api::person_id(&id.value).ok_or(PluginError::NotFound)?,
                IMDB if id.value.trim().starts_with("nm") => {
                    let body = get_api(api::find_url(FindSource::Imdb, &id.value)).await?;
                    api::parse_find_person(&body)
                        .map_err(PluginError::Internal)?
                        .ok_or(PluginError::NotFound)?
                }
                _ => return Err(PluginError::NotFound),
            };
            // Discovery's person page asks for the same record, so the two
            // share a cache entry.
            let url = discover::person_url(number, None);
            let details = coalesced(url.clone(), &PEOPLE, async {
                let body = get_api(url).await?;
                discover::parse_person(&body).map_err(PluginError::Internal)
            })
            .await?;
            remember_people([&details.person]);
            let mut external_ids = vec![tmdb_id(format!("person/{number}"))];
            external_ids.extend(details.imdb.map(|imdb| ExternalId {
                namespace: IMDB.into(),
                value: imdb,
            }));
            Ok(MetadataPerson {
                name: details.person.name,
                role: None,
                character: None,
                external_ids,
                biography: details.biography,
                born: details.birthday,
                died: details.deathday,
                birthplace: details.place_of_birth,
            })
        }
    }

    impl image::Guest for Tmdb {
        async fn fetch(
            id: image::ExternalId,
            kind: image::ImageKind,
            language: Option<String>,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), image::PluginError> {
            if id.namespace == TMDB
                && let Some(person) = api::person_id(&id.value)
            {
                if kind != ImageKind::Primary {
                    return Err(PluginError::NotFound);
                }
                let path = profile_path(person).await?;
                let url = api::image_url(api::PROFILE_SIZE, &path);
                let (bytes, content_type) = download(url.clone()).await?;
                let meta = image::ImageMeta {
                    kind,
                    language: None,
                    mime: api::image_mime(content_type.as_deref(), &url),
                    width: None,
                    height: None,
                };
                return Ok((meta, stream_of(bytes)));
            }
            let art = art_kind(kind).ok_or(PluginError::NotFound)?;
            let tmdb = resolve(&id).await?;
            if !api::kinds_for(tmdb).contains(&art) {
                return Err(PluginError::NotFound);
            }
            let lang = language.as_deref().and_then(api::primary_language);
            let chosen = match lang.as_deref() {
                // With no language asked, text-free art wins, and the English
                // listing `fetch` kept has all of it: a text-free pick from
                // that is the full listing's pick, with no request.
                None => LISTINGS
                    .with(|c| c.get(&listing_key(tmdb, Some("en"))))
                    .and_then(|images| api::choose(&images, tmdb, art, None))
                    .filter(|chosen| chosen.language.is_none()),
                Some(_) => None,
            };
            let chosen = match chosen {
                Some(chosen) => chosen,
                None => {
                    let images = listing(tmdb, lang.as_deref()).await?;
                    api::choose(&images, tmdb, art, lang.as_deref()).ok_or(PluginError::NotFound)?
                }
            };
            let (bytes, content_type) = download(chosen.url.clone()).await?;
            let meta = image::ImageMeta {
                kind,
                language: chosen.language,
                mime: api::image_mime(content_type.as_deref(), &chosen.url),
                width: chosen.width,
                height: chosen.height,
            };
            Ok((meta, stream_of(bytes)))
        }

        async fn list_candidates(
            id: image::ExternalId,
            kind: image::ImageKind,
        ) -> Result<Vec<image::ImageCandidate>, image::PluginError> {
            let Some(art) = art_kind(kind) else {
                return Ok(Vec::new());
            };
            let tmdb = resolve(&id).await?;
            if !api::kinds_for(tmdb).contains(&art) {
                return Ok(Vec::new());
            }
            let images = listing(tmdb, None).await?;
            Ok(api::candidates(&images, tmdb, art)
                .into_iter()
                .map(|c| image::ImageCandidate {
                    handle: c.handle,
                    kind,
                    language: c.language,
                    width: c.width,
                    height: c.height,
                    score: Some(c.score),
                })
                .collect())
        }

        async fn fetch_candidate(
            handle: String,
            preview: bool,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), image::PluginError> {
            // An artwork candidate's handle is JSON; discovery's is `kind:/path`.
            let (url, kind, language, size) = if handle.starts_with('{') {
                let handle = CandidateHandle::decode(&handle).map_err(PluginError::BadInput)?;
                (
                    handle.url(preview),
                    wit_kind(handle.kind),
                    handle.language,
                    (handle.width, handle.height),
                )
            } else {
                let handle = discover::Handle::decode(&handle).map_err(PluginError::BadInput)?;
                let kind = match handle.art {
                    Art::Poster | Art::Photo => ImageKind::Primary,
                    Art::Backdrop => ImageKind::Backdrop,
                    Art::Still => ImageKind::Thumb,
                    Art::Logo | Art::Icon => ImageKind::Logo,
                };
                (handle.url(preview), kind, None, (None, None))
            };
            let (bytes, content_type) = download(url.clone()).await?;
            // A preview's size is the CDN's to choose; only the original's is known.
            let (width, height) = if preview { (None, None) } else { size };
            let meta = image::ImageMeta {
                kind,
                language,
                mime: api::image_mime(content_type.as_deref(), &url),
                width,
                height,
            };
            Ok((meta, stream_of(bytes)))
        }
    }

    impl discovery::Guest for Tmdb {
        fn supports(kind: WorkKind) -> bool {
            matches!(kind, WorkKind::Movie | WorkKind::Series)
        }

        async fn browse(
            kind: WorkKind,
            request: discovery::BrowseRequest,
            page: u32,
            language: Option<String>,
            region: Option<String>,
        ) -> Result<discovery::DiscoverPage, PluginError> {
            use discovery::BrowseRequest as B;
            let kind = discover_kind(kind)?;
            let language = discover::language(language.as_deref());
            let language = language.as_deref();
            let region = discover::region(region.as_deref());
            let list = match request {
                B::Trending(discovery::TrendWindow::Day) => List::Trending(Window::Day),
                B::Trending(discovery::TrendWindow::Week) => List::Trending(Window::Week),
                B::Popular => List::Popular,
                B::Upcoming => List::Upcoming,
                B::NowShowing => List::NowShowing,
                B::TopRated => List::TopRated,
                B::Recommended(id) => List::Recommended(title_id(kind, &id).await?),
                B::Similar(id) => List::Similar(title_id(kind, &id).await?),
                B::Search(text) => List::Search(text),
                B::Filtered(filter) => List::Filtered(Box::new(wit_filter(filter))),
                B::PersonCredits(id) => {
                    let person = tmdb_number(&id, api::person_id, "person")?;
                    let url = discover::person_credits_url(person, language);
                    let key = format!("{url}#{kind:?}");
                    let items = coalesced(key, &CREDITS, async {
                        let body = get_api(url).await?;
                        discover::parse_person_credits(kind, &body).map_err(PluginError::Internal)
                    })
                    .await?;
                    return Ok(wit_page(discover::paginate(&items, page)));
                }
                B::Collection(id) => {
                    if kind != Kind::Movie {
                        return Err(PluginError::BadInput("tmdb: collections hold films".into()));
                    }
                    let id = tmdb_number(&id, discover::collection_id, "collection")?;
                    let parts = collection(id, language).await?.parts;
                    return Ok(wit_page(discover::paginate(&parts, page)));
                }
            };
            let page = page_of(kind, &list, page, language, region.as_deref()).await?;
            Ok(wit_page(discover::Page {
                page: page.page.max(1),
                ..page
            }))
        }

        async fn choices(
            kind: WorkKind,
            facet: discovery::Facet,
            query: discovery::ChoiceQuery,
            language: Option<String>,
            region: Option<String>,
        ) -> Result<Vec<discovery::Choice>, PluginError> {
            use discovery::{ChoiceQuery as Q, Facet as F};
            let kind = discover_kind(kind)?;
            let language = discover::language(language.as_deref());
            let language = language.as_deref();
            let region = discover::region(region.as_deref()).unwrap_or_else(|| "US".into());
            // Facets TMDb lists whole are narrowed here; the rest it
            // searches or looks up one by one.
            let whole = match facet {
                F::Genre => Some(genres(kind, language).await?),
                F::Language => {
                    Some(choice_list(discover::languages_url(), discover::parse_languages).await?)
                }
                F::Region => Some(
                    choice_list(discover::regions_url(language), discover::parse_regions).await?,
                ),
                F::StreamingService => {
                    let url = discover::services_url(kind, &region, language);
                    Some(choice_list(url, |body| discover::parse_services(body, &region)).await?)
                }
                F::Studio | F::Network | F::Keyword => None,
            };
            let choices = match (whole, facet, query) {
                (Some(all), _, Q::Featured) => all,
                (Some(all), _, Q::Search(text)) => discover::matching(all, &text),
                (Some(all), _, Q::Ids(ids)) => {
                    all.into_iter().filter(|c| ids.contains(&c.id)).collect()
                }
                (None, F::Studio, Q::Featured) => discover::curated(discover::STUDIOS),
                (None, F::Network, Q::Featured) => discover::curated(discover::NETWORKS),
                (None, F::Network, Q::Search(text)) => {
                    discover::matching(discover::curated(discover::NETWORKS), &text)
                }
                (None, F::Studio | F::Keyword, Q::Search(text)) => {
                    let what = if facet == F::Studio {
                        Lookup::Company
                    } else {
                        Lookup::Keyword
                    };
                    match discover::search_names_url(what, &text) {
                        Some(url) => choice_list(url, discover::parse_named_search).await?,
                        None => Vec::new(),
                    }
                }
                (None, F::Studio, Q::Ids(ids)) => named(Lookup::Company, ids).await?,
                (None, F::Network, Q::Ids(ids)) => named(Lookup::Network, ids).await?,
                (None, F::Keyword, Q::Ids(ids)) => named(Lookup::Keyword, ids).await?,
                (None, _, _) => Vec::new(),
            };
            Ok(choices.into_iter().map(wit_choice).collect())
        }

        async fn details(
            kind: WorkKind,
            id: ExternalId,
            language: Option<String>,
        ) -> Result<discovery::DiscoverDetails, PluginError> {
            let kind = discover_kind(kind)?;
            let language = discover::language(language.as_deref());
            let language = language.as_deref();
            let number = title_id(kind, &id).await?;
            let url = discover::details_url(kind, number, language);
            let mut details = coalesced(url.clone(), &DETAILS, async {
                let body = get_api(url).await?;
                discover::parse_details(kind, &body).map_err(PluginError::Internal)
            })
            .await?;
            // The parts are the collection's own request; without them the
            // details still name it.
            if let Some(named) = &details.collection
                && let Ok(whole) = collection(named.id, language).await
            {
                details.collection = Some(whole);
            }
            remember_people(details.cast.iter().chain(&details.crew));
            Ok(discovery::DiscoverDetails {
                item: wit_item(details.item),
                tagline: details.tagline,
                runtime_ms: details.runtime_ms,
                status: details.status,
                certification: details.certification,
                studios: details.studios,
                cast: details.cast.into_iter().map(wit_person).collect(),
                crew: details.crew.into_iter().map(wit_person).collect(),
                seasons: details.seasons.into_iter().map(wit_season).collect(),
                collection: details.collection.map(wit_collection),
                next_air_date: details.next_air_date,
                anime: details.anime,
                trailer_url: details.trailer_url,
            })
        }

        async fn season(
            series: ExternalId,
            number: u32,
            language: Option<String>,
        ) -> Result<discovery::DiscoverSeason, PluginError> {
            let language = discover::language(language.as_deref());
            let id = title_id(Kind::Series, &series).await?;
            let url = discover::season_url(id, number, language.as_deref());
            let season = coalesced(url.clone(), &SEASONS, async {
                let body = get_api(url).await?;
                discover::parse_season(id, &body).map_err(PluginError::Internal)
            })
            .await?;
            Ok(wit_season(season))
        }

        async fn person(
            id: ExternalId,
            language: Option<String>,
        ) -> Result<discovery::DiscoverPersonDetails, PluginError> {
            let language = discover::language(language.as_deref());
            let number = tmdb_number(&id, api::person_id, "person")?;
            let url = discover::person_url(number, language.as_deref());
            let details = coalesced(url.clone(), &PEOPLE, async {
                let body = get_api(url).await?;
                discover::parse_person(&body).map_err(PluginError::Internal)
            })
            .await?;
            remember_people([&details.person]);
            let mut person = wit_person(details.person);
            if let Some(imdb) = details.imdb {
                person.external_ids.push(ExternalId {
                    namespace: IMDB.into(),
                    value: imdb,
                });
            }
            Ok(discovery::DiscoverPersonDetails {
                person,
                biography: details.biography,
                birthday: details.birthday,
                deathday: details.deathday,
                place_of_birth: details.place_of_birth,
                known_for: details.known_for,
            })
        }
    }

    // -------- Background hook (stub — this plugin registers no [[tasks]]) --------

    impl background::Guest for Tmdb {
        async fn run_task(
            task: String,
            cursor: Option<String>,
            payload: Option<String>,
        ) -> Result<background::TaskOutcome, background::PluginError> {
            let _ = (cursor, payload);
            Err(background::PluginError::BadInput(format!(
                "tmdb: unknown background task `{task}`"
            )))
        }
    }

    export!(Tmdb);
}
