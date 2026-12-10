// SPDX-License-Identifier: AGPL-3.0-only
//
// Test-fixture plugin: a whole catalogue in an invented id namespace,
// `examplecat`, that no core code knows, so the host's requests, watchlists,
// matching and markers can be shown to need no particular provider. It
// answers only ids in its own namespace; anything else is `not-found`, as a
// real provider's would be.
//
// - Search: a film titled T matches `film/<t>`, a series `show/<t>` (T
//   lower-cased, spaces as hyphens), at 0.95; a season or episode matches
//   `show/<t>/s/<n>[/e/<m>]` at 1.0 through `parent-external-id:examplecat:…`.
// - Fetch: titles `Film <t>`, `Show <t>`, `Episode <m>`; each credits Ada
//   Example as `person/ada`, and rates itself 8.0/10 as `examplecat`.
// - Discovery: `show/<t>` has seasons 1 (three episodes, all aired) and 2
//   (three, the last airing in 2999); `show/unlisted` isn't known.
//   `show/long` instead has specials (one episode), season 1 (seven, all
//   aired) and season 2, whose episodes aren't counted yet. Details count
//   each season's aired episodes, but for specials and season 2 of
//   `show/long`, and list none; a season lists them with air dates. Posters
//   are handles `poster:<value>`. Every image is a 1x1 PNG.
// - Segments: an intro from 10 s to 40 s for anything carrying one of its
//   ids, or whose series does.

#![cfg(target_arch = "wasm32")]

wit_bindgen::generate!({
    inline: r#"
        package noflex:examplecat;

        world examplecat {
            include noflex:plugin/catalog-plugin@0.1.0;
            export noflex:plugin/segments@0.1.0;
        }
    "#,
    path: "../../../../noflex-plugin-wit/wit",
    world: "noflex:examplecat/examplecat",
    generate_all,
});

#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

use exports::noflex::plugin::{background, discovery as disc, image, metadata, segments};
use noflex::plugin::types::{
    ExternalId, ImageKind, MetadataImage, MetadataPerson, PluginError, Rating, WorkKind,
};

const NAMESPACE: &str = "examplecat";

/// A valid 1x1 RGBA PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

struct Fixture;

fn id(value: impl Into<String>) -> ExternalId {
    ExternalId {
        namespace: NAMESPACE.into(),
        value: value.into(),
    }
}

/// `id`'s value when it's one of this catalogue's.
fn ours(id: &ExternalId) -> Result<&str, PluginError> {
    (id.namespace == NAMESPACE)
        .then_some(id.value.as_str())
        .ok_or(PluginError::NotFound)
}

fn slug(title: &str) -> String {
    title.trim().to_lowercase().replace(' ', "-")
}

fn hint<'a>(hints: &'a [String], prefix: &str) -> Option<&'a str> {
    hints.iter().find_map(|h| h.strip_prefix(prefix))
}

fn ada() -> MetadataPerson {
    MetadataPerson {
        name: "Ada Example".into(),
        role: Some("Director".into()),
        character: None,
        external_ids: vec![id("person/ada")],
        biography: None,
        born: None,
        died: None,
        birthplace: None,
    }
}

fn png_stream() -> wit_bindgen::StreamReader<u8> {
    let (mut writer, reader) = wit_stream::new::<u8>();
    // The host reads only after the export returns, so write from a task.
    wit_bindgen::spawn_local(async move {
        writer.write_all(PNG.to_vec()).await;
    });
    reader
}

fn png(kind: ImageKind) -> (image::ImageMeta, wit_bindgen::StreamReader<u8>) {
    (
        image::ImageMeta {
            kind,
            language: None,
            mime: "image/png".into(),
            width: Some(1),
            height: Some(1),
        },
        png_stream(),
    )
}

impl metadata::Guest for Fixture {
    fn attribution() -> Option<metadata::ProviderAttribution> {
        Some(metadata::ProviderAttribution {
            text: "Data from the example catalogue.".into(),
            url: None,
            logo: None,
        })
    }

    fn supports(kind: WorkKind) -> bool {
        matches!(
            kind,
            WorkKind::Movie | WorkKind::Series | WorkKind::Season | WorkKind::Episode
        )
    }

    async fn search(
        query: metadata::SearchQuery,
    ) -> Result<Vec<metadata::MetadataMatch>, PluginError> {
        let matched = |value: String, confidence| metadata::MetadataMatch {
            external_id: id(value),
            title: query.title.clone(),
            year: None,
            confidence,
        };
        Ok(match query.kind {
            WorkKind::Movie => vec![matched(format!("film/{}", slug(&query.title)), 0.95)],
            WorkKind::Series => vec![matched(format!("show/{}", slug(&query.title)), 0.95)],
            WorkKind::Season | WorkKind::Episode => {
                let prefix = format!("parent-external-id:{NAMESPACE}:");
                let (Some(series), Some(season)) =
                    (hint(&query.hints, &prefix), hint(&query.hints, "season:"))
                else {
                    return Ok(Vec::new());
                };
                let value = match hint(&query.hints, "episode:") {
                    Some(episode) => format!("{series}/s/{season}/e/{episode}"),
                    None => format!("{series}/s/{season}"),
                };
                vec![matched(value, 1.0)]
            }
            _ => Vec::new(),
        })
    }

    async fn fetch(external: ExternalId) -> Result<metadata::MetadataPayload, PluginError> {
        let value = ours(&external)?.to_string();
        let title = match value.split('/').collect::<Vec<_>>()[..] {
            ["film", t] => format!("Film {t}"),
            ["show", t] => format!("Show {t}"),
            [_, _, "s", n] => format!("Season {n}"),
            [_, _, "s", _, "e", m] => format!("Episode {m}"),
            _ => return Err(PluginError::NotFound),
        };
        Ok(metadata::MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids: vec![external],
            title,
            sort_title: None,
            original_title: None,
            year: Some(2020),
            release_date: None,
            overview: Some("From the example catalogue.".into()),
            tagline: None,
            runtime_ms: None,
            genres: vec!["Drama".into()],
            studios: Vec::new(),
            people: vec![ada()],
            images: vec![MetadataImage {
                kind: ImageKind::Primary,
                url: format!("poster:{value}"),
                language: None,
                width: Some(1),
                height: Some(1),
            }],
            rating: None,
            ratings: vec![Rating {
                source: NAMESPACE.into(),
                value: 8.0,
                scale: 10.0,
                votes: None,
            }],
            original_language: None,
            origin_countries: Vec::new(),
            keywords: Vec::new(),
            budget_usd: None,
            book: None,
        })
    }

    async fn fetch_children(
        _parent: ExternalId,
        _parent_work: metadata::WorkId,
    ) -> Result<Vec<metadata::MetadataPayload>, PluginError> {
        Ok(Vec::new())
    }

    async fn fetch_person(person: ExternalId) -> Result<MetadataPerson, PluginError> {
        if ours(&person)? != "person/ada" {
            return Err(PluginError::NotFound);
        }
        Ok(MetadataPerson {
            biography: Some("Ada directs examples.".into()),
            born: Some("1970-01-02".into()),
            birthplace: Some("Exampleton".into()),
            ..ada()
        })
    }
}

impl image::Guest for Fixture {
    async fn fetch(
        external: ExternalId,
        kind: ImageKind,
        _language: Option<String>,
    ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
        ours(&external)?;
        Ok(png(kind))
    }

    async fn list_candidates(
        _id: ExternalId,
        _kind: ImageKind,
    ) -> Result<Vec<image::ImageCandidate>, PluginError> {
        Ok(Vec::new())
    }

    async fn fetch_candidate(
        handle: String,
        _preview: bool,
    ) -> Result<(image::ImageMeta, wit_bindgen::StreamReader<u8>), PluginError> {
        if !handle.starts_with("poster:") {
            return Err(PluginError::NotFound);
        }
        Ok(png(ImageKind::Primary))
    }
}

fn item(kind: WorkKind, value: &str) -> disc::DiscoverItem {
    let name = value.rsplit('/').next().unwrap_or(value);
    disc::DiscoverItem {
        kind,
        external_ids: vec![id(value)],
        title: match kind {
            WorkKind::Series => format!("Show {name}"),
            _ => format!("Film {name}"),
        },
        original_title: None,
        year: Some(2020),
        release_date: Some("2020-01-01".into()),
        overview: None,
        poster: Some(format!("poster:{value}")),
        backdrop: None,
        popularity: None,
        rating: Some(8.0),
        genres: Vec::new(),
        original_language: Some("en".into()),
        credit: None,
    }
}

/// The seasons `value` lists.
fn seasons(value: &str) -> &'static [u32] {
    match value {
        "show/long" => &[0, 1, 2],
        _ => &[1, 2],
    }
}

/// How many episodes season `number` of `value` has.
fn length(value: &str, number: u32) -> u32 {
    match (value, number) {
        ("show/long", 0) => 1,
        ("show/long", 1) => 7,
        ("show/long", _) => 0,
        _ => 3,
    }
}

/// How many of season `number` of `value`'s episodes have aired, as details
/// count them.
fn aired(value: &str, number: u32) -> Option<u32> {
    match (value, number) {
        (_, 0) | ("show/long", 2) => None,
        (_, 2) => Some(length(value, 2) - 1),
        _ => Some(length(value, number)),
    }
}

/// Season `number`'s episodes: season 1 has aired whole, season 2's last
/// episode airs in 2999.
fn episodes(value: &str, number: u32) -> Vec<disc::DiscoverEpisode> {
    let length = length(value, number);
    (1..=length)
        .map(|episode| disc::DiscoverEpisode {
            season: number,
            episode,
            title: format!("Episode {episode}"),
            air_date: Some(if number == 2 && episode == length {
                "2999-01-01".to_string()
            } else {
                format!("202{number}-01-{episode:02}")
            }),
            runtime_ms: None,
            overview: None,
            still: None,
            external_ids: Vec::new(),
        })
        .collect()
}

fn season(value: &str, number: u32, with_episodes: bool) -> disc::DiscoverSeason {
    disc::DiscoverSeason {
        number,
        title: format!("Season {number}"),
        air_date: None,
        episode_count: length(value, number),
        aired_count: if with_episodes {
            None
        } else {
            aired(value, number)
        },
        poster: None,
        overview: None,
        episodes: if with_episodes {
            episodes(value, number)
        } else {
            Vec::new()
        },
    }
}

fn person() -> disc::DiscoverPerson {
    disc::DiscoverPerson {
        name: "Ada Example".into(),
        role: Some("Director".into()),
        external_ids: vec![id("person/ada")],
        photo: Some("poster:person/ada".into()),
    }
}

impl disc::Guest for Fixture {
    fn supports(kind: WorkKind) -> bool {
        matches!(kind, WorkKind::Movie | WorkKind::Series)
    }

    async fn browse(
        kind: WorkKind,
        request: disc::BrowseRequest,
        page: u32,
        _language: Option<String>,
        _region: Option<String>,
    ) -> Result<disc::DiscoverPage, PluginError> {
        if let disc::BrowseRequest::Recommended(of)
        | disc::BrowseRequest::Similar(of)
        | disc::BrowseRequest::PersonCredits(of)
        | disc::BrowseRequest::Collection(of) = &request
        {
            ours(of)?;
        }
        let value = match kind {
            WorkKind::Series => "show/orbit",
            _ => "film/orbit",
        };
        Ok(disc::DiscoverPage {
            items: vec![item(kind, value)],
            page,
            total_pages: 1,
            total_results: Some(1),
        })
    }

    async fn choices(
        _kind: WorkKind,
        _facet: disc::Facet,
        _query: disc::ChoiceQuery,
        _language: Option<String>,
        _region: Option<String>,
    ) -> Result<Vec<disc::Choice>, PluginError> {
        Ok(Vec::new())
    }

    async fn details(
        kind: WorkKind,
        external: ExternalId,
        _language: Option<String>,
    ) -> Result<disc::DiscoverDetails, PluginError> {
        let value = ours(&external)?;
        if value == "show/unlisted" {
            return Err(PluginError::NotFound);
        }
        let series = kind == WorkKind::Series;
        Ok(disc::DiscoverDetails {
            item: item(kind, value),
            tagline: None,
            runtime_ms: None,
            status: None,
            certification: None,
            studios: Vec::new(),
            cast: Vec::new(),
            crew: vec![person()],
            seasons: if series {
                seasons(value)
                    .iter()
                    .map(|n| season(value, *n, false))
                    .collect()
            } else {
                Vec::new()
            },
            collection: None,
            next_air_date: None,
            anime: false,
            trailer_url: None,
        })
    }

    async fn season(
        series: ExternalId,
        number: u32,
        _language: Option<String>,
    ) -> Result<disc::DiscoverSeason, PluginError> {
        let value = ours(&series)?;
        if value == "show/unlisted" || !seasons(value).contains(&number) {
            return Err(PluginError::NotFound);
        }
        Ok(season(value, number, true))
    }

    async fn person(
        who: ExternalId,
        _language: Option<String>,
    ) -> Result<disc::DiscoverPersonDetails, PluginError> {
        ours(&who)?;
        Ok(disc::DiscoverPersonDetails {
            person: person(),
            biography: Some("Ada directs examples.".into()),
            birthday: Some("1970-01-02".into()),
            deathday: None,
            place_of_birth: Some("Exampleton".into()),
            known_for: Some("Directing".into()),
        })
    }
}

impl segments::Guest for Fixture {
    async fn fetch(query: segments::SegmentQuery) -> Result<segments::SegmentsAnswer, PluginError> {
        let known = query
            .external_ids
            .iter()
            .chain(&query.series_external_ids)
            .any(|i| i.namespace == NAMESPACE);
        if !known {
            return Err(PluginError::NotFound);
        }
        Ok(segments::SegmentsAnswer {
            segments: vec![segments::RemoteSegment {
                kind: segments::SegmentKind::Intro,
                start_ms: Some(10_000),
                end_ms: Some(40_000),
                confidence: Some(1.0),
            }],
            absent: Vec::new(),
            matched_duration_ms: None,
        })
    }
}

impl background::Guest for Fixture {
    async fn run_task(
        _task: String,
        _cursor: Option<String>,
        _payload: Option<String>,
    ) -> Result<background::TaskOutcome, PluginError> {
        Err(PluginError::BadInput("fixture: no background tasks".into()))
    }
}

export!(Fixture);
