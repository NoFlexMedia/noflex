// SPDX-License-Identifier: AGPL-3.0-only
//
// MusicBrainz metadata — first-party WASM plugin: artists, albums and
// tracks, and audiobooks (release groups typed Audiobook or Audio drama),
// whose readers, series and, from one release, chapters it knows. Request
// building and parsing live in `api`, `audiobook` and `book`, testable
// off-target; this module is the WIT glue.

// The guest glue is wasm-only, so a host build (the tests) leaves parts of
// the parsers unused.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

mod api;
mod art;
mod audiobook;
mod book;

#[cfg(target_arch = "wasm32")]
mod guest {
    // The canonical `metadata-plugin` world plus WASI 0.3's monotonic clock,
    // whose async `wait-until` lets the pacer sleep without blocking the
    // instance's other calls.
    wit_bindgen::generate!({
        inline: r#"
            package noflex:musicbrainz;

            world musicbrainz {
                include noflex:plugin/metadata-image-plugin@0.1.0;
                import wasi:clocks/monotonic-clock@0.3.0;
            }
        "#,
        path: "../../crates/noflex-plugin-wit/wit",
        world: "noflex:musicbrainz/musicbrainz",
        generate_all,
    });

    #[unsafe(link_section = "noflex:manifest")]
    #[used]
    static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
        *include_bytes!("manifest.toml");

    use std::time::Duration;

    use exports::noflex::plugin::{background, image, metadata};
    use noflex::plugin::{
        host_net,
        types::{BookDetails, BookSeries, ChapterMark, MetadataPerson, PluginError, Rating},
    };
    use noflex_plugin_sdk::{Shared, cache::TtlCache, pace::Pacer};

    use crate::{
        api::{self, EntityKind, IdKind},
        art, audiobook,
        book::{self, Hints},
    };

    const TIMEOUT_MS: u32 = 15_000;

    /// MusicBrainz allows 1 request/s; queue at most 10s of requests so
    /// a waiting call stays well inside the host's call deadline.
    static PACER: Shared<Pacer> = Shared::new(|| Pacer::new(1_000_000_000, 10_000_000_000));
    /// The release a search found an audiobook's group by (its ASIN or
    /// ISBN), for the fetch that follows: its tracks are the chapters.
    static CHOSEN: Shared<TtlCache<String, String>> =
        Shared::new(|| TtlCache::new(256, Duration::from_secs(3600)));
    /// A title this close to the file's makes an ASIN or ISBN match sure.
    const SURE: f32 = 0.97;

    /// Wait for this request's send slot, or answer `rate-limited` when the
    /// queue is already too long.
    async fn paced() -> Result<(), metadata::PluginError> {
        let now = wasi::clocks::monotonic_clock::now();
        let slot = PACER
            .with(|pacer| pacer.reserve(now))
            .map_err(metadata::PluginError::RateLimited)?;
        if slot > now {
            wasi::clocks::monotonic_clock::wait_until(slot).await;
        }
        Ok(())
    }

    struct MusicBrainz;

    fn entity_kind(kind: metadata::WorkKind) -> Option<EntityKind> {
        match kind {
            metadata::WorkKind::Artist => Some(EntityKind::Artist),
            metadata::WorkKind::Album => Some(EntityKind::Album),
            metadata::WorkKind::Track => Some(EntityKind::Track),
            _ => None,
        }
    }

    fn external_id(kind: IdKind, value: String) -> metadata::ExternalId {
        metadata::ExternalId {
            namespace: kind.namespace().into(),
            value,
        }
    }

    /// The entity `id` names; `not-found` for another provider's namespace,
    /// so the host moves on to the next provider.
    fn kind_from_external_id(
        id: &metadata::ExternalId,
    ) -> Result<EntityKind, metadata::PluginError> {
        match IdKind::from_namespace(&id.namespace) {
            Some(IdKind::Artist) => Ok(EntityKind::Artist),
            Some(IdKind::ReleaseGroup) => Ok(EntityKind::Album),
            Some(IdKind::Recording) => Ok(EntityKind::Track),
            None => Err(metadata::PluginError::NotFound),
        }
    }

    fn request(url: String) -> host_net::HttpRequest {
        host_net::HttpRequest {
            method: "GET".into(),
            url,
            headers: api::headers(),
            body: None,
            timeout_ms: Some(TIMEOUT_MS),
        }
    }

    async fn get(url: String) -> Result<Vec<u8>, metadata::PluginError> {
        paced().await?;
        let response = host_net::request(request(url)).await.map_err(|error| {
            metadata::PluginError::Unavailable(format!("musicbrainz request failed: {error:?}"))
        })?;
        match response.status {
            200 => Ok(response.body),
            404 => Err(metadata::PluginError::NotFound),
            // MusicBrainz signals its rate limit with 503 (429 is accepted
            // too, should it ever switch).
            429 | 503 => {
                let retry_after = response
                    .headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))
                    .and_then(|(_, value)| value.parse().ok())
                    .unwrap_or(1);
                PACER.with(|pacer| {
                    pacer.back_off(wasi::clocks::monotonic_clock::now(), retry_after)
                });
                Err(metadata::PluginError::RateLimited(retry_after))
            }
            status => Err(metadata::PluginError::Unavailable(format!(
                "musicbrainz answered {status}"
            ))),
        }
    }

    impl metadata::Guest for MusicBrainz {
        fn attribution() -> Option<metadata::ProviderAttribution> {
            Some(metadata::ProviderAttribution {
                // The wording MetaBrainz's brand guidelines give as an example.
                text: "Powered with data from MusicBrainz".into(),
                url: Some("https://musicbrainz.org".into()),
                logo: Some(include_bytes!("../assets/musicbrainz-logo.svg").to_vec()),
            })
        }

        fn supports(kind: metadata::WorkKind) -> bool {
            entity_kind(kind).is_some() || kind == metadata::WorkKind::AudioBook
        }

        async fn search(
            query: metadata::SearchQuery,
        ) -> Result<Vec<metadata::MetadataMatch>, metadata::PluginError> {
            if query.kind == metadata::WorkKind::AudioBook {
                return search_audiobook(query).await;
            }
            let kind = entity_kind(query.kind).ok_or_else(|| {
                metadata::PluginError::BadInput("musicbrainz: unsupported work kind".into())
            })?;
            let body = get(api::search_url(kind, &query.title, query.year)).await?;
            api::parse_search(kind, &body)
                .map(|matches| {
                    matches
                        .into_iter()
                        .map(|item| metadata::MetadataMatch {
                            external_id: external_id(item.id_kind, item.id),
                            title: item.title,
                            year: item.year,
                            confidence: item.confidence,
                        })
                        .collect()
                })
                .map_err(metadata::PluginError::Internal)
        }

        async fn fetch(
            id: metadata::ExternalId,
        ) -> Result<metadata::MetadataPayload, metadata::PluginError> {
            if let Some((field, value)) = release_key(&id) {
                let found = release_search(field, &value)
                    .await?
                    .ok_or(metadata::PluginError::NotFound)?;
                return fetch_audiobook(&found.group, Some(found.release)).await;
            }
            let id = group_of_release(id).await?;
            let kind = kind_from_external_id(&id)?;
            let url = api::fetch_url(kind, &id.value).map_err(metadata::PluginError::BadInput)?;
            let body = get(url).await?;
            if kind == EntityKind::Album && audiobook::is_audiobook(&body) {
                let chosen = CHOSEN.with(|c| c.get(&id.value));
                return fetch_audiobook(&id.value, chosen).await;
            }
            let payload = api::parse_fetch(kind, &body).map_err(metadata::PluginError::Internal)?;
            Ok(metadata::MetadataPayload {
                album_type: payload.release_type.map(album_type),
                overview_source: None,
                external_ids: vec![external_id(payload.external_id_kind, payload.external_id)],
                title: payload.title,
                sort_title: payload.sort_title,
                original_title: None,
                year: payload.year,
                release_date: payload.release_date,
                overview: payload.overview,
                tagline: None,
                runtime_ms: payload.runtime_ms,
                genres: payload.genres,
                studios: Vec::new(),
                people: payload
                    .people
                    .into_iter()
                    .map(|person| MetadataPerson {
                        name: person.name,
                        role: person.role,
                        character: None,
                        external_ids: person
                            .id
                            .map(|id| external_id(IdKind::Artist, id))
                            .into_iter()
                            .collect(),
                        // A credit names the artist only; `fetch_person`
                        // looks up the rest.
                        biography: None,
                        born: None,
                        died: None,
                        birthplace: None,
                    })
                    .collect(),
                images: Vec::new(),
                rating: None,
                ratings: payload
                    .rating
                    .map(|score| Rating {
                        source: "musicbrainz".into(),
                        value: score.average,
                        scale: 5.0,
                        votes: Some(score.votes),
                    })
                    .into_iter()
                    .collect(),
                original_language: None,
                origin_countries: Vec::new(),
                keywords: Vec::new(),
                budget_usd: None,
                book: None,
            })
        }

        async fn fetch_children(
            _parent: metadata::ExternalId,
            _parent_work: metadata::WorkId,
        ) -> Result<Vec<metadata::MetadataPayload>, metadata::PluginError> {
            Ok(Vec::new())
        }

        async fn fetch_person(
            id: metadata::ExternalId,
        ) -> Result<MetadataPerson, metadata::PluginError> {
            if IdKind::from_namespace(&id.namespace) != Some(IdKind::Artist) {
                return Err(metadata::PluginError::NotFound);
            }
            // A malformed MBID can't name an artist MusicBrainz has.
            let url = api::fetch_url(EntityKind::Artist, &id.value)
                .map_err(|_| metadata::PluginError::NotFound)?;
            let person =
                api::parse_person(&get(url).await?).map_err(metadata::PluginError::Internal)?;
            Ok(MetadataPerson {
                name: person.name,
                role: None,
                character: None,
                external_ids: vec![external_id(IdKind::Artist, person.id)],
                // MusicBrainz keeps no biographies.
                biography: None,
                born: person.born,
                died: person.died,
                birthplace: person.birthplace,
            })
        }
    }

    /// A `musicbrainz-release` id as its release group's, the id albums are
    /// fetched by, remembering the release as the one an audiobook's
    /// chapters come from; any other id as it is.
    async fn group_of_release(
        id: metadata::ExternalId,
    ) -> Result<metadata::ExternalId, metadata::PluginError> {
        if id.namespace != audiobook::RELEASE_NAMESPACE {
            return Ok(id);
        }
        let url =
            api::release_group_of_url(&id.value).map_err(|_| metadata::PluginError::NotFound)?;
        let group = api::parse_release_group_of(&get(url).await?)
            .map_err(metadata::PluginError::Internal)?
            .ok_or(metadata::PluginError::NotFound)?;
        CHOSEN.with(|c| c.put(group.clone(), id.value.clone()));
        Ok(external_id(IdKind::ReleaseGroup, group))
    }

    fn album_type(release: api::ReleaseType) -> metadata::AlbumType {
        use api::ReleaseType as R;
        match release {
            R::Album => metadata::AlbumType::Album,
            R::Ep => metadata::AlbumType::Ep,
            R::Single => metadata::AlbumType::Single,
            R::Compilation => metadata::AlbumType::Compilation,
            R::Live => metadata::AlbumType::Live,
            R::Soundtrack => metadata::AlbumType::Soundtrack,
            R::Remix => metadata::AlbumType::Remix,
            R::Other => metadata::AlbumType::Other,
        }
    }

    /// The release search an `asin` or `isbn` id asks for; `None` for
    /// another namespace.
    fn release_key(id: &metadata::ExternalId) -> Option<(&'static str, String)> {
        match id.namespace.as_str() {
            "asin" => {
                let asin = id.value.trim().to_ascii_uppercase();
                (asin.len() == 10 && asin.bytes().all(|b| b.is_ascii_alphanumeric()))
                    .then_some(("asin", asin))
            }
            "isbn" => book::isbn13(&id.value).map(|isbn| ("barcode", isbn)),
            _ => None,
        }
    }

    /// The audiobook release carrying an ASIN or ISBN, remembered as the
    /// one its group's chapters come from.
    async fn release_search(
        field: &str,
        value: &str,
    ) -> Result<Option<audiobook::FoundRelease>, metadata::PluginError> {
        let body = get(audiobook::release_search_url(field, value)).await?;
        let found =
            audiobook::parse_release_search(&body).map_err(metadata::PluginError::Internal)?;
        if let Some(found) = &found {
            CHOSEN.with(|c| c.put(found.group.clone(), found.release.clone()));
        }
        Ok(found)
    }

    /// Audiobooks by the file's ASIN or ISBN, a release carries them
    /// exactly; else by title, author and reader.
    async fn search_audiobook(
        query: metadata::SearchQuery,
    ) -> Result<Vec<metadata::MetadataMatch>, metadata::PluginError> {
        let hints = Hints::parse(&query.hints);
        let keys = [
            hints.asin.clone().map(|a| ("asin", a)),
            hints.isbn.clone().map(|i| ("barcode", i)),
        ];
        for (field, value) in keys.into_iter().flatten() {
            if let Some(found) = release_search(field, &value).await? {
                let title = book::title_similarity(&query.title, &found.title);
                return Ok(vec![metadata::MetadataMatch {
                    external_id: external_id(IdKind::ReleaseGroup, found.group),
                    title: found.title,
                    year: None,
                    confidence: if title >= book::TITLE_MATCH {
                        SURE
                    } else {
                        book::UNCONFIRMED_CAP.min(title)
                    },
                }]);
            }
        }
        if query.title.trim().is_empty() {
            return Ok(Vec::new());
        }
        let body = get(audiobook::search_url(&query.title)).await?;
        Ok(audiobook::parse_search(&body, &query.title, &hints)
            .map_err(metadata::PluginError::Internal)?
            .into_iter()
            .map(|found| metadata::MetadataMatch {
                external_id: external_id(IdKind::ReleaseGroup, found.id),
                title: found.title,
                year: found.year,
                confidence: found.confidence,
            })
            .collect())
    }

    /// An audiobook's payload from its group and the release `chosen` (or
    /// the group's only one) for its chapters and edition.
    async fn fetch_audiobook(
        group_id: &str,
        chosen: Option<String>,
    ) -> Result<metadata::MetadataPayload, metadata::PluginError> {
        let group = audiobook::parse_group(&get(audiobook::group_url(group_id)).await?)
            .map_err(metadata::PluginError::Internal)?;
        let release_id = chosen.or_else(|| group.only_release().map(str::to_string));
        let release = match release_id {
            // The book is known without its release; only the chapters and
            // edition details wait.
            Some(id) => match get(audiobook::release_url(&id)).await {
                Ok(body) => audiobook::parse_release(&body).ok(),
                Err(metadata::PluginError::RateLimited(secs)) => {
                    return Err(metadata::PluginError::RateLimited(secs));
                }
                Err(_) => None,
            },
            None => None,
        };
        Ok(audiobook_to_wit(audiobook::payload(
            &group,
            release.as_ref(),
        )))
    }

    fn person(p: audiobook::Person, role: &str) -> MetadataPerson {
        MetadataPerson {
            name: p.name,
            role: Some(role.into()),
            character: None,
            external_ids: p
                .id
                .map(|id| external_id(IdKind::Artist, id))
                .into_iter()
                .collect(),
            biography: None,
            born: None,
            died: None,
            birthplace: None,
        }
    }

    fn audiobook_to_wit(p: audiobook::Payload) -> metadata::MetadataPayload {
        let mut external_ids = vec![external_id(IdKind::ReleaseGroup, p.group)];
        let edition = [
            p.release.map(|v| (audiobook::RELEASE_NAMESPACE, v)),
            p.asin.map(|v| ("asin", v)),
            p.isbn.map(|v| ("isbn", v)),
        ];
        for (namespace, value) in edition.into_iter().flatten() {
            external_ids.push(metadata::ExternalId {
                namespace: namespace.into(),
                value,
            });
        }
        let people = p
            .authors
            .into_iter()
            .map(|a| person(a, "Author"))
            .chain(p.narrators.into_iter().map(|n| person(n, "Narrator")))
            .collect();
        metadata::MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids,
            title: p.title,
            sort_title: None,
            original_title: None,
            // MusicBrainz dates the recording, not the book.
            year: None,
            release_date: p.release_date,
            overview: None,
            tagline: None,
            runtime_ms: p.chapters_runtime_ms,
            genres: p.genres,
            studios: Vec::new(),
            people,
            images: Vec::new(),
            rating: None,
            ratings: p
                .rating
                .map(|(value, votes)| Rating {
                    source: "musicbrainz".into(),
                    value,
                    scale: 5.0,
                    votes: Some(votes),
                })
                .into_iter()
                .collect(),
            original_language: None,
            origin_countries: Vec::new(),
            keywords: Vec::new(),
            budget_usd: None,
            book: Some(BookDetails {
                subtitle: None,
                series: p
                    .series
                    .into_iter()
                    .map(|s| BookSeries {
                        name: s.name,
                        position: s.position,
                        external_ids: vec![metadata::ExternalId {
                            namespace: audiobook::SERIES_NAMESPACE.into(),
                            value: s.id,
                        }],
                    })
                    .collect(),
                publisher: p.publisher,
                imprint: None,
                language: p.language,
                original_publication_date: None,
                edition_title: None,
                page_count: None,
                abridged: None,
                dramatized: p.dramatized,
                chapters: p
                    .chapters
                    .into_iter()
                    .map(|c| ChapterMark {
                        title: c.title,
                        start_ms: c.start_ms,
                        length_ms: c.length_ms,
                    })
                    .collect(),
                chapters_runtime_ms: p.chapters_runtime_ms,
                chapters_lead_in_ms: None,
                chapters_lead_out_ms: None,
            }),
        }
    }

    /// The most redirects an artwork download follows: the archive and
    /// Commons each send one to their file host.
    const MAX_REDIRECTS: usize = 4;
    /// How wide a portrait is asked for.
    const PORTRAIT_WIDTH: u32 = 1000;

    /// `url`'s bytes and content type, following redirects, which the host
    /// leaves to the plugin so every hop meets the allowlist.
    async fn download(mut url: String) -> Result<(Vec<u8>, Option<String>), PluginError> {
        for _ in 0..=MAX_REDIRECTS {
            let response = host_net::request(host_net::HttpRequest {
                method: "GET".into(),
                url: url.clone(),
                headers: api::headers(),
                body: None,
                timeout_ms: Some(TIMEOUT_MS),
            })
            .await
            .map_err(|e| PluginError::Unavailable(format!("artwork request failed: {e:?}")))?;
            let header = |name: &str| {
                response
                    .headers
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.clone())
            };
            match response.status {
                200 => return Ok((response.body, header("content-type"))),
                301 | 302 | 303 | 307 | 308 => {
                    url = header("location").ok_or_else(|| {
                        PluginError::Unavailable("a redirect went nowhere".into())
                    })?;
                }
                404 => return Err(PluginError::NotFound),
                status => {
                    return Err(PluginError::Unavailable(format!(
                        "artwork host answered {status}"
                    )));
                }
            }
        }
        Err(PluginError::Unavailable("too many redirects".into()))
    }

    fn stream_of(bytes: Vec<u8>) -> wit_bindgen::StreamReader<u8> {
        let (mut writer, reader) = wit_stream::new::<u8>();
        // The host reads only after the export returns the read end, so an
        // inline (backpressured) write would deadlock.
        wit_bindgen::spawn_local(async move {
            writer.write_all(bytes).await;
        });
        reader
    }

    /// Where the `kind` image of the record `id` names is, if anywhere: an
    /// album's front cover, or an artist's portrait.
    async fn artwork_url(
        id: &image::ExternalId,
        kind: image::ImageKind,
    ) -> Result<String, PluginError> {
        if kind != image::ImageKind::Primary {
            return Err(PluginError::NotFound);
        }
        match id.namespace.as_str() {
            "musicbrainz-release-group" | "musicbrainz-release" => {
                let entity = id.namespace.trim_start_matches("musicbrainz-");
                let (listing, _) = download(art::cover_listing_url(entity, &id.value)).await?;
                art::front_cover(&listing)
                    .map_err(PluginError::Unavailable)?
                    .ok_or(PluginError::NotFound)
            }
            "musicbrainz-artist" => {
                let links = get(art::artist_links_url(&id.value)).await?;
                let q = art::wikidata_item(&links)
                    .map_err(PluginError::Unavailable)?
                    .ok_or(PluginError::NotFound)?;
                let (entity, _) = download(art::wikidata_url(&q)).await?;
                let file = art::commons_file(&entity, &q)
                    .map_err(PluginError::Unavailable)?
                    .ok_or(PluginError::NotFound)?;
                Ok(art::commons_url(&file, PORTRAIT_WIDTH))
            }
            _ => Err(PluginError::NotFound),
        }
    }

    impl image::Guest for MusicBrainz {
        async fn fetch(
            id: image::ExternalId,
            kind: image::ImageKind,
            _language: Option<String>,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), image::PluginError> {
            let url = artwork_url(&id, kind).await?;
            let (bytes, content_type) = download(url.clone()).await?;
            let meta = image::ImageMeta {
                kind,
                language: None,
                mime: art::mime(content_type.as_deref(), &url),
                width: None,
                height: None,
            };
            Ok((meta, stream_of(bytes)))
        }

        async fn list_candidates(
            id: image::ExternalId,
            kind: image::ImageKind,
        ) -> Result<Vec<image::ImageCandidate>, image::PluginError> {
            match artwork_url(&id, kind).await {
                Ok(url) => Ok(vec![image::ImageCandidate {
                    handle: url,
                    kind,
                    language: None,
                    width: None,
                    height: None,
                    score: None,
                }]),
                Err(PluginError::NotFound) => Ok(Vec::new()),
                Err(e) => Err(e),
            }
        }

        async fn fetch_candidate(
            handle: String,
            _preview: bool,
        ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), image::PluginError> {
            // A handle is the URL `list-candidates` found, on a host the
            // allowlist admits; the host refuses any other.
            let (bytes, content_type) = download(handle.clone()).await?;
            let meta = image::ImageMeta {
                kind: image::ImageKind::Primary,
                language: None,
                mime: art::mime(content_type.as_deref(), &handle),
                width: None,
                height: None,
            };
            Ok((meta, stream_of(bytes)))
        }
    }

    impl background::Guest for MusicBrainz {
        async fn run_task(
            task: String,
            cursor: Option<String>,
            payload: Option<String>,
        ) -> Result<background::TaskOutcome, background::PluginError> {
            let _ = (cursor, payload);
            Err(background::PluginError::BadInput(format!(
                "musicbrainz: unknown background task `{task}`"
            )))
        }
    }

    export!(MusicBrainz);
}
