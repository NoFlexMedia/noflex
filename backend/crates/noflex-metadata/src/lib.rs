// SPDX-License-Identifier: AGPL-3.0-only
//
// Shared metadata helpers: the pure domain logic for applying a provider
// `MetadataPayload` to a `Work`. The providers themselves ship as `.wasm`
// plugins (see `backend/plugins/`); this crate is deliberately free of
// the plugin host and GraphQL so the apply rules stay testable in
// isolation.

pub mod fill;

use noflex_core::{
    ExternalId, MetadataStatus, WorkField,
    external_id::{ASIN, ISBN},
    providers::{MetadataPayload, PersonDetails, metadata::BookDetails},
};
use noflex_storage::domain::{
    CATEGORY_TAG_NAMESPACE, Chapter, ChaptersSource, Edition, EditionBook, PUBLISHER_TAG_NAMESPACE,
    SERIES_TAG_NAMESPACE, Work,
};

/// One tag the payload implies, in the unified taxonomy.
pub struct TagDraft {
    pub namespace: &'static str,
    pub display: String,
    /// Stored on the tag itself, so only what holds wherever it's used: a
    /// person's provider ids, under [`PERSON_IDS_KEY`].
    pub metadata: serde_json::Value,
    /// Stored on this work's assignment of the tag: a person's billing `order`
    /// and `credits`, each with a `role` and `character` when known. Empty
    /// otherwise.
    pub assignment: serde_json::Value,
}

pub use noflex_storage::domain::{
    PERSON_BIOGRAPHY_KEY, PERSON_BIRTHPLACE_KEY, PERSON_BORN_KEY, PERSON_DIED_KEY, PERSON_IDS_KEY,
};

/// `details` as a person tag's metadata keys, only those it has.
pub fn person_details_metadata(
    details: &PersonDetails,
) -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    for (key, value) in [
        (PERSON_BIOGRAPHY_KEY, &details.biography),
        (PERSON_BORN_KEY, &details.born),
        (PERSON_DIED_KEY, &details.died),
        (PERSON_BIRTHPLACE_KEY, &details.birthplace),
    ] {
        if let Some(value) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            out.insert(key.to_string(), value.into());
        }
    }
    out
}

/// What a person tag's `metadata` says of the person.
pub fn person_details(metadata: &serde_json::Value) -> PersonDetails {
    let text = |key: &str| {
        metadata
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    PersonDetails {
        biography: text(PERSON_BIOGRAPHY_KEY),
        born: text(PERSON_BORN_KEY),
        died: text(PERSON_DIED_KEY),
        birthplace: text(PERSON_BIRTHPLACE_KEY),
    }
}

pub struct ApplyReport {
    /// Fields actually overwritten (unlocked + payload had a value).
    pub changed: Vec<WorkField>,
    pub tags: Vec<TagDraft>,
}

/// Apply a provider payload to a work. Per-field locks always win: a
/// locked field is never overwritten and never produces tag drafts.
/// `None`/empty payload values never clear an existing value.
/// Escalates `metadata_status` Unconfirmed -> Confirmed; Confirmed and
/// UserEdited are left alone. Does not touch `updated_at` (caller's job).
pub fn apply_payload(work: &mut Work, payload: &MetadataPayload) -> ApplyReport {
    // Snapshot the locks up front: the closure would otherwise hold an
    // immutable borrow of `work` across the mutable writes below.
    let locks = work.locked_fields.clone();
    let locked = |field: WorkField| locks.contains(&field);
    let mut changed = Vec::new();

    if !locked(WorkField::Title) && !payload.title.trim().is_empty() {
        work.title = payload.title.clone();
        changed.push(WorkField::Title);
    }
    if !locked(WorkField::SortTitle)
        && let Some(sort_title) = &payload.sort_title
    {
        work.sort_title = sort_title.clone();
        changed.push(WorkField::SortTitle);
    }
    if !locked(WorkField::OriginalTitle)
        && let Some(original_title) = &payload.original_title
    {
        work.original_title = Some(original_title.clone());
        changed.push(WorkField::OriginalTitle);
    }
    // A book's payload dates its edition; the work is the book, first
    // published when its book details say.
    let release_date = match &payload.book {
        Some(book) => book.original_publication_date.as_ref(),
        None => payload.release_date.as_ref(),
    };
    let year = payload.year.or_else(|| {
        release_date
            .and_then(|date| date.get(..4))
            .and_then(|year| year.parse().ok())
    });
    if !locked(WorkField::Year)
        && let Some(year) = year
    {
        work.year = Some(year);
        changed.push(WorkField::Year);
    }
    if !locked(WorkField::ReleaseDate)
        && let Some(release_date) = release_date
    {
        work.release_date = Some(release_date.clone());
        changed.push(WorkField::ReleaseDate);
    }
    if !locked(WorkField::Overview)
        && let Some(overview) = &payload.overview
    {
        work.overview = Some(overview.clone());
        changed.push(WorkField::Overview);
    }
    if !locked(WorkField::Tagline)
        && let Some(tagline) = &payload.tagline
    {
        work.tagline = Some(tagline.clone());
        changed.push(WorkField::Tagline);
    }
    // Ratings are kept per source beside the work (the host stores the
    // payload's), and the store derives `community_rating` from them.

    // External ids are never lockable: always merged, never cleared.
    for id in &payload.external_ids {
        merge_external_id(work, id.clone());
    }

    let mut tags = Vec::new();
    if !locked(WorkField::Genres) {
        for genre in &payload.genres {
            push_draft(&mut tags, "genre", genre.clone(), serde_json::json!({}));
        }
        // These classify the work the way genres do, so their lock covers
        // them too.
        if is_anime(payload) {
            push_draft(
                &mut tags,
                CATEGORY_TAG_NAMESPACE,
                "Anime".to_string(),
                serde_json::json!({}),
            );
        }
        for keyword in &payload.keywords {
            push_draft(&mut tags, "keyword", keyword.clone(), serde_json::json!({}));
        }
        if let Some(budget) = payload.budget_usd {
            push_draft(
                &mut tags,
                "scale",
                budget_scale(budget).to_string(),
                serde_json::json!({}),
            );
        }
    }
    if !locked(WorkField::Studios) {
        for studio in &payload.studios {
            push_draft(&mut tags, "studio", studio.clone(), serde_json::json!({}));
        }
    }
    if !locked(WorkField::People) {
        for person in &payload.people {
            let mut credit = serde_json::Map::new();
            if let Some(role) = &person.role {
                credit.insert("role".into(), role.clone().into());
            }
            if let Some(character) = &person.character {
                credit.insert("character".into(), character.clone().into());
            }
            // Someone who directed and starred is listed twice, one tag either way.
            let existing = tags
                .iter_mut()
                .find(|draft| draft.namespace == "person" && draft.display == person.name);
            if let Some(draft) = existing {
                if let Some(credits) = draft.assignment["credits"].as_array_mut() {
                    credits.push(credit.into());
                }
                if let Some(merged) = merge_tag_metadata(&draft.metadata, &person_metadata(person))
                {
                    draft.metadata = merged;
                }
                continue;
            }
            let order = tags
                .iter()
                .filter(|draft| draft.namespace == "person")
                .count();
            tags.push(TagDraft {
                namespace: "person",
                display: person.name.clone(),
                metadata: person_metadata(person),
                assignment: serde_json::json!({ "order": order, "credits": [credit] }),
            });
        }
    }
    if let Some(book) = &payload.book {
        if !locked(WorkField::Series) {
            for series in &book.series {
                let assignment = match &series.position {
                    Some(position) => serde_json::json!({ "position": position }),
                    None => serde_json::json!({}),
                };
                push_draft(
                    &mut tags,
                    SERIES_TAG_NAMESPACE,
                    series.name.clone(),
                    serde_json::json!({}),
                );
                if let Some(draft) = tags
                    .iter_mut()
                    .find(|d| d.namespace == SERIES_TAG_NAMESPACE && d.display == series.name)
                {
                    draft.assignment = assignment;
                }
            }
        }
        // A publisher isn't a studio, but who made the work is one lock.
        if !locked(WorkField::Studios)
            && let Some(publisher) = &book.publisher
        {
            push_draft(
                &mut tags,
                PUBLISHER_TAG_NAMESPACE,
                publisher.clone(),
                serde_json::json!({}),
            );
        }
    }
    if !locked(WorkField::ParentalRating)
        && let Some(rating) = &payload.rating
        && !rating.trim().is_empty()
    {
        push_draft(&mut tags, "parental", rating.clone(), serde_json::json!({}));
    }

    if work.metadata_status == MetadataStatus::Unconfirmed {
        work.metadata_status = MetadataStatus::Confirmed;
    }

    ApplyReport { changed, tags }
}

/// What a book's payload says of the edition it describes: the printing or
/// recording, its identifiers among them. `None` for a payload that isn't a
/// book's.
pub fn edition_book(payload: &MetadataPayload) -> Option<EditionBook> {
    let book = payload.book.as_ref()?;
    let id = |namespace: &str| {
        payload
            .external_ids
            .iter()
            .filter(|id| id.is(namespace))
            .find_map(ExternalId::normalized)
            .map(|id| id.value)
    };
    Some(EditionBook {
        subtitle: book.subtitle.clone(),
        edition_title: book.edition_title.clone(),
        publisher: book.publisher.clone(),
        imprint: book.imprint.clone(),
        language: book.language.clone(),
        release_date: payload.release_date.clone(),
        page_count: book.page_count,
        abridged: book.abridged,
        dramatized: book.dramatized,
        isbn: id(ISBN),
        asin: id(ASIN),
        format: None,
    })
}

/// Which of a work's editions a book's payload describes: the only one, or
/// the one whose files carry the ISBN or ASIN it names. `None` when that
/// can't be told, rather than a guess.
pub fn matched_edition<'a>(
    editions: &'a [(Edition, Option<EditionBook>)],
    payload: &MetadataPayload,
) -> Option<&'a Edition> {
    if let [(only, _)] = editions {
        return Some(only);
    }
    let names = |namespace: &str, value: &Option<String>| {
        value.as_ref().is_some_and(|value| {
            payload
                .external_ids
                .iter()
                .filter_map(ExternalId::normalized)
                .any(|id| id.is(namespace) && &id.value == value)
        })
    };
    let mut found = editions.iter().filter(|(_, book)| {
        book.as_ref()
            .is_some_and(|book| names(ISBN, &book.isbn) || names(ASIN, &book.asin))
    });
    match (found.next(), found.next()) {
        (Some((edition, _)), None) => Some(edition),
        _ => None,
    }
}

/// How far a provider's chapter timing may be from a recording's runtime
/// and still be its: encoders pad and trim a second or so at either end.
pub const CHAPTER_RUNTIME_TOLERANCE_MS: i64 = 2_000;

/// A provider's chapters for `edition`, timed to its recording, when they
/// may replace what it has: never an administrator's, nor chapters its
/// files name for themselves; only those the files had none of, generic
/// ones ("Chapter 1", track numbers), one per part, or an earlier
/// provider's. `part_starts` are where each of its files begins, in play
/// order.
///
/// They fit when the provider timed them for a recording within
/// [`CHAPTER_RUNTIME_TOLERANCE_MS`] of this one; or, when that recording
/// carried the publisher's lead-in and lead-out and this one is that much
/// shorter, shifted back by the lead-in, those wholly inside it dropped and
/// the rest clipped to the runtime. `None` when they don't fit, or when the
/// provider didn't say what they were timed for.
pub fn provider_chapters(
    book: &BookDetails,
    edition: &Edition,
    part_starts: &[i64],
) -> Option<Vec<Chapter>> {
    let replaceable = match edition.chapters_source {
        ChaptersSource::Manual => false,
        ChaptersSource::Provider => true,
        ChaptersSource::File => {
            edition.chapters.is_empty()
                || edition
                    .chapters
                    .iter()
                    .all(|c| generic_chapter(c.title.as_deref()))
                || (part_starts.len() > 1
                    && edition
                        .chapters
                        .iter()
                        .map(|c| c.position_ms)
                        .eq(part_starts.iter().copied()))
        }
    };
    if !replaceable || book.chapters.is_empty() {
        return None;
    }
    let runtime = edition.runtime_ms?;
    let timed_for = book.chapters_runtime_ms?;
    let near = |ms: i64| (ms - runtime).abs() <= CHAPTER_RUNTIME_TOLERANCE_MS;
    let lead_in = book.chapters_lead_in_ms.unwrap_or(0).max(0);
    let lead_out = book.chapters_lead_out_ms.unwrap_or(0).max(0);
    let shift = if near(timed_for) {
        0
    } else if lead_in + lead_out > 0 && near(timed_for - lead_in - lead_out) {
        lead_in
    } else {
        return None;
    };
    let mut chapters: Vec<Chapter> = Vec::new();
    for mark in &book.chapters {
        let start = mark.start_ms - shift;
        let end = start + mark.length_ms.max(0);
        if end <= 0 && mark.length_ms > 0 {
            continue;
        }
        let start = start.max(0);
        if start >= runtime {
            continue;
        }
        // Two chapters clipped to the same start: the later is the one
        // that holds anything of this recording.
        if chapters.last().is_some_and(|c| c.position_ms == start) {
            chapters.pop();
        }
        chapters.push(Chapter {
            position_ms: start,
            title: Some(mark.title.trim().to_string()).filter(|t| !t.is_empty()),
        });
    }
    (!chapters.is_empty()).then_some(chapters)
}

/// A chapter title that says nothing but its place: none, a bare number,
/// or a numbered "Chapter", "Track", "Part", "Disc".
fn generic_chapter(title: Option<&str>) -> bool {
    let Some(title) = title.map(str::trim).filter(|t| !t.is_empty()) else {
        return true;
    };
    let lower = title.to_lowercase();
    let rest = [
        "chapter", "track", "part", "disc", "cd", "kapitel", "chapitre",
    ]
    .iter()
    .find_map(|word| lower.strip_prefix(word))
    .unwrap_or(&lower)
    .trim_start_matches([' ', '_', '-', '.', '#']);
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == ' ')
}

/// The provider ids a person tag's `metadata` keeps under
/// [`PERSON_IDS_KEY`]; those that don't parse are skipped, so one unknown
/// entry never loses the rest.
pub fn person_ids(metadata: &serde_json::Value) -> Vec<ExternalId> {
    metadata
        .get(PERSON_IDS_KEY)
        .and_then(serde_json::Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(|id| serde_json::from_value(id.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// A tag's stored `metadata` with a new draft's laid over it, as a later
/// payload describes the same tag: the draft's keys win, except that the
/// person ids of both are kept, as each provider knows the person by its
/// own. `None` when nothing would change.
pub fn merge_tag_metadata(
    existing: &serde_json::Value,
    incoming: &serde_json::Value,
) -> Option<serde_json::Value> {
    let serde_json::Value::Object(incoming) = incoming else {
        return None;
    };
    let mut merged = match existing {
        serde_json::Value::Object(existing) => existing.clone(),
        _ => serde_json::Map::new(),
    };
    for (key, value) in incoming {
        if key == PERSON_IDS_KEY {
            let mut ids = person_ids(existing);
            for id in person_ids(&serde_json::json!({ PERSON_IDS_KEY: value })) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            merged.insert(key.clone(), serde_json::json!(ids));
        } else {
            merged.insert(key.clone(), value.clone());
        }
    }
    let merged = serde_json::Value::Object(merged);
    (&merged != existing).then_some(merged)
}

/// Add `id` to the work's external ids, normalized, unless it's already
/// there or isn't an id. Returns `true` when it was added.
pub fn merge_external_id(work: &mut Work, id: ExternalId) -> bool {
    let Some(id) = id.normalized() else {
        return false;
    };
    if work.external_ids.contains(&id) {
        return false;
    }
    work.external_ids.push(id);
    true
}

/// A person draft's tag metadata: their ids and what the provider said of
/// them, only what it has.
fn person_metadata(person: &noflex_core::providers::MetadataPerson) -> serde_json::Value {
    let mut out = person_details_metadata(&person.details);
    if !person.external_ids.is_empty() {
        out.insert(
            PERSON_IDS_KEY.to_string(),
            serde_json::json!(ExternalId::normalize_all(person.external_ids.clone())),
        );
    }
    serde_json::Value::Object(out)
}

/// The production scale a budget in US dollars suggests. Nominal dollars, so
/// older films land a bucket low; this only has to group similar titles.
fn budget_scale(usd: u64) -> &'static str {
    match usd {
        0..5_000_000 => "Independent",
        5_000_000..40_000_000 => "Mid-budget",
        40_000_000..120_000_000 => "Big-budget",
        _ => "Blockbuster",
    }
}

/// Animation from Japan, by origin country or, when a provider gives none,
/// original language. Lives here rather than in providers so all of them
/// classify alike.
fn is_anime(payload: &MetadataPayload) -> bool {
    let animated = payload.genres.iter().any(|genre| {
        genre.eq_ignore_ascii_case("animation") || genre.eq_ignore_ascii_case("anime")
    });
    let japanese = if payload.origin_countries.is_empty() {
        payload
            .original_language
            .as_deref()
            .is_some_and(|language| language.eq_ignore_ascii_case("ja"))
    } else {
        payload
            .origin_countries
            .iter()
            .any(|country| country.eq_ignore_ascii_case("JP"))
    };
    animated && japanese
}

/// First draft per (namespace, display) wins — providers occasionally
/// repeat a name within one list.
fn push_draft(
    drafts: &mut Vec<TagDraft>,
    namespace: &'static str,
    display: String,
    metadata: serde_json::Value,
) {
    if drafts
        .iter()
        .any(|d| d.namespace == namespace && d.display == display)
    {
        return;
    }
    drafts.push(TagDraft {
        namespace,
        display,
        metadata,
        assignment: serde_json::json!({}),
    });
}

#[cfg(test)]
mod tests {
    use noflex_core::{LibraryId, WorkId, WorkKind, providers::metadata::MetadataPerson};
    use time::OffsetDateTime;

    use super::*;

    fn work() -> Work {
        let now = OffsetDateTime::now_utc();
        Work {
            id: WorkId::new(),
            kind: WorkKind::Movie,
            parent_id: None,
            library_id: LibraryId::new(),
            title: "fs-title".into(),
            sort_title: "fs-title".into(),
            year: None,
            release_date: None,
            overview: Some("existing overview".into()),
            tagline: None,
            original_title: None,
            community_rating: None,
            external_ids: vec![],
            index_number: None,
            index_end: None,
            parent_index: None,
            metadata_status: MetadataStatus::Unconfirmed,
            locked_fields: vec![],
            metadata_provider: None,
            scan_key: None,
            added_at: now,
            updated_at: now,
        }
    }

    fn empty_payload() -> MetadataPayload {
        MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids: vec![],
            title: "Provider Title".into(),
            sort_title: None,
            original_title: None,
            year: None,
            release_date: None,
            overview: None,
            tagline: None,
            runtime_ms: None,
            genres: vec![],
            studios: vec![],
            people: vec![],
            images: vec![],
            rating: None,
            ratings: vec![],
            original_language: None,
            origin_countries: vec![],
            keywords: vec![],
            budget_usd: None,
            book: None,
        }
    }

    #[test]
    fn keywords_and_budget_become_tags_under_the_genre_lock() {
        let mut payload = empty_payload();
        payload.keywords = vec!["heist".into()];
        payload.budget_usd = Some(150_000_000);
        let mut unlocked = work();
        let tags = apply_payload(&mut unlocked, &payload).tags;
        assert!(
            tags.iter()
                .any(|t| t.namespace == "keyword" && t.display == "heist")
        );
        assert!(
            tags.iter()
                .any(|t| t.namespace == "scale" && t.display == "Blockbuster")
        );

        let mut locked = work();
        locked.locked_fields = vec![WorkField::Genres];
        assert!(apply_payload(&mut locked, &payload).tags.is_empty());
    }

    #[test]
    fn anime_is_japanese_animation() {
        let category_tags = |genres: &[&str], language: Option<&str>, countries: &[&str]| {
            let mut payload = empty_payload();
            payload.genres = genres.iter().map(|g| g.to_string()).collect();
            payload.original_language = language.map(str::to_string);
            payload.origin_countries = countries.iter().map(|c| c.to_string()).collect();
            let mut work = work();
            apply_payload(&mut work, &payload)
                .tags
                .iter()
                .filter(|tag| tag.namespace == CATEGORY_TAG_NAMESPACE)
                .count()
        };
        assert_eq!(category_tags(&["Animation"], Some("ja"), &["JP"]), 1);
        assert_eq!(category_tags(&["Animation"], Some("ja"), &[]), 1);
        assert_eq!(
            category_tags(&["Animation"], Some("en"), &["US"]),
            0,
            "Western animation"
        );
        assert_eq!(
            category_tags(&["Drama"], Some("ja"), &["JP"]),
            0,
            "Japanese live action"
        );
        assert_eq!(
            category_tags(&["Animation"], Some("ja"), &["US"]),
            0,
            "a stated country wins over the language"
        );
    }

    #[test]
    fn locked_title_survives_while_overview_applies() {
        let mut work = work();
        work.locked_fields = vec![WorkField::Title];
        let mut payload = empty_payload();
        payload.overview = Some("provider overview".into());

        let report = apply_payload(&mut work, &payload);

        assert_eq!(work.title, "fs-title");
        assert_eq!(work.overview.as_deref(), Some("provider overview"));
        assert_eq!(report.changed, vec![WorkField::Overview]);
    }

    #[test]
    fn none_overview_does_not_clear_existing() {
        let mut work = work();
        let report = apply_payload(&mut work, &empty_payload());
        assert_eq!(work.overview.as_deref(), Some("existing overview"));
        assert!(report.changed.contains(&WorkField::Title));
        assert!(!report.changed.contains(&WorkField::Overview));
    }

    #[test]
    fn status_escalates_only_up_the_ladder() {
        let mut work = work();
        apply_payload(&mut work, &empty_payload());
        assert_eq!(work.metadata_status, MetadataStatus::Confirmed);

        // Confirmed stays Confirmed on a later refresh.
        apply_payload(&mut work, &empty_payload());
        assert_eq!(work.metadata_status, MetadataStatus::Confirmed);

        // UserEdited is sticky.
        work.metadata_status = MetadataStatus::UserEdited;
        apply_payload(&mut work, &empty_payload());
        assert_eq!(work.metadata_status, MetadataStatus::UserEdited);
    }

    #[test]
    fn external_ids_merge_without_duplicates() {
        let mut work = work();
        work.external_ids = vec![
            ExternalId::new("imdb", "tt0000001"),
            ExternalId::new("examplecat", "42"),
        ];
        let mut payload = empty_payload();
        payload.external_ids = vec![
            // Same namespace + value: dropped.
            ExternalId::new("examplecat", "42"),
            // Same value, different namespace: kept.
            ExternalId::new("othercat", "42"),
            // The same standard id however it's written: dropped.
            ExternalId::new("IMDB", "TT0000001"),
            // Not an id at all: dropped.
            ExternalId::new("Not One", "1"),
        ];
        apply_payload(&mut work, &payload);
        let pairs: Vec<_> = work
            .external_ids
            .iter()
            .map(|e| (e.namespace.as_str(), e.value.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("imdb", "tt0000001"),
                ("examplecat", "42"),
                ("othercat", "42"),
            ]
        );

        let new = ExternalId::new("anidb", "7");
        assert!(merge_external_id(&mut work, new.clone()));
        assert!(!merge_external_id(&mut work, new));
    }

    #[test]
    fn tag_drafts_respect_locks_and_carry_only_present_person_keys() {
        let mut work = work();
        work.locked_fields = vec![WorkField::People, WorkField::ParentalRating];
        let mut payload = empty_payload();
        payload.genres = vec!["Drama".into(), "Drama".into()];
        payload.studios = vec!["A24".into()];
        payload.rating = Some("R".into());
        payload.people = vec![
            MetadataPerson {
                name: "Director One".into(),
                role: Some("Director".into()),
                character: None,
                external_ids: vec![],
                details: Default::default(),
            },
            MetadataPerson {
                name: "Actor Two".into(),
                role: Some("Actor".into()),
                character: Some("Protagonist".into()),
                external_ids: vec![],
                details: Default::default(),
            },
        ];

        let report = apply_payload(&mut work, &payload);

        // Locked gates produce no drafts at all.
        assert!(report.tags.iter().all(|t| t.namespace != "person"));
        assert!(report.tags.iter().all(|t| t.namespace != "parental"));
        // In-namespace display dedupe.
        let genres: Vec<_> = report
            .tags
            .iter()
            .filter(|t| t.namespace == "genre")
            .collect();
        assert_eq!(genres.len(), 1);
        assert_eq!(genres[0].display, "Drama");
        assert_eq!(genres[0].metadata, serde_json::json!({}));
        assert!(
            report
                .tags
                .iter()
                .any(|t| t.namespace == "studio" && t.display == "A24")
        );
    }

    #[test]
    fn a_later_payload_adds_its_person_ids_to_the_tags() {
        let tmdb = ExternalId::new("tmdb", "person/1");
        let tvdb = ExternalId::new("tvdb", "people/9");
        let stored = serde_json::json!({ PERSON_IDS_KEY: [tmdb] });
        let merged = merge_tag_metadata(&stored, &serde_json::json!({ PERSON_IDS_KEY: [tvdb] }))
            .expect("a new id changes the tag");
        assert_eq!(person_ids(&merged), vec![tmdb.clone(), tvdb]);
        assert_eq!(
            merge_tag_metadata(&merged, &serde_json::json!({ PERSON_IDS_KEY: [tmdb] })),
            None,
            "an id it has already changes nothing"
        );
        assert_eq!(merge_tag_metadata(&merged, &serde_json::json!({})), None);
        assert_eq!(
            merge_tag_metadata(&serde_json::json!({}), &stored),
            Some(stored),
            "a tag made before it knew any id learns them"
        );
    }

    #[test]
    fn people_keep_billing_order_and_every_part_on_the_assignment() {
        let mut work = work();
        let mut payload = empty_payload();
        payload.people = vec![
            MetadataPerson {
                name: "Director One".into(),
                role: Some("Director".into()),
                character: None,
                external_ids: vec![],
                details: Default::default(),
            },
            MetadataPerson {
                name: "Actor Two".into(),
                role: None,
                character: Some("Protagonist".into()),
                external_ids: vec![ExternalId::new("examplecat", "person/2")],
                details: PersonDetails {
                    biography: Some("Born on a stage.".into()),
                    born: Some("1970-01-02".into()),
                    ..Default::default()
                },
            },
            MetadataPerson {
                name: "Director One".into(),
                role: Some("Actor".into()),
                character: Some("Cameo".into()),
                external_ids: vec![],
                details: Default::default(),
            },
        ];

        let report = apply_payload(&mut work, &payload);

        assert_eq!(report.tags.len(), 2);
        assert_eq!(report.tags[0].metadata, serde_json::json!({}));
        assert_eq!(
            report.tags[0].assignment,
            serde_json::json!({
                "order": 0,
                "credits": [
                    { "role": "Director" },
                    { "role": "Actor", "character": "Cameo" },
                ],
            })
        );
        assert_eq!(
            report.tags[1].metadata,
            serde_json::json!({
                "external_ids": [{ "namespace": "examplecat", "value": "person/2" }],
                "biography": "Born on a stage.",
                "born": "1970-01-02",
            })
        );
        assert_eq!(
            report.tags[1].assignment,
            serde_json::json!({ "order": 1, "credits": [{ "character": "Protagonist" }] })
        );
    }

    fn book_payload() -> MetadataPayload {
        MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids: vec![ExternalId::new("asin", "B002UZMLXM")],
            release_date: Some("2009-03-01".into()),
            book: Some(BookDetails {
                series: vec![noflex_core::providers::metadata::BookSeries {
                    name: "Mistborn".into(),
                    position: Some("1".into()),
                    external_ids: vec![],
                }],
                publisher: Some("Macmillan Audio".into()),
                original_publication_date: Some("2006-07-17".into()),
                language: Some("en".into()),
                ..Default::default()
            }),
            ..empty_payload()
        }
    }

    #[test]
    fn a_books_series_and_publisher_are_tags_and_its_first_publication_dates_it() {
        let mut work = work();
        let report = apply_payload(&mut work, &book_payload());
        let series = report
            .tags
            .iter()
            .find(|t| t.namespace == SERIES_TAG_NAMESPACE)
            .expect("series");
        assert_eq!(series.display, "Mistborn");
        assert_eq!(series.assignment, serde_json::json!({ "position": "1" }));
        assert!(
            report
                .tags
                .iter()
                .any(|t| t.namespace == PUBLISHER_TAG_NAMESPACE && t.display == "Macmillan Audio")
        );
        assert_eq!(
            work.release_date.as_deref(),
            Some("2006-07-17"),
            "the recording's date is its edition's"
        );
        assert_eq!(work.year, Some(2006));

        let mut locked = self::work();
        locked.locked_fields = vec![WorkField::Series, WorkField::Studios];
        let report = apply_payload(&mut locked, &book_payload());
        assert!(
            report
                .tags
                .iter()
                .all(|t| t.namespace != SERIES_TAG_NAMESPACE
                    && t.namespace != PUBLISHER_TAG_NAMESPACE)
        );
    }

    #[test]
    fn the_edition_a_book_payload_describes_is_the_one_its_ids_name() {
        let payload = book_payload();
        let edition = |name: &str| Edition {
            id: noflex_core::EditionId::new(),
            work_id: WorkId::new(),
            name: name.into(),
            runtime_ms: None,
            chapters: vec![],
            chapters_source: ChaptersSource::File,
        };
        let only = [(edition("Default"), None)];
        assert_eq!(
            matched_edition(&only, &payload).map(|e| e.id),
            Some(only[0].0.id)
        );
        let several = [
            (
                edition("Michael Kramer"),
                Some(EditionBook {
                    asin: Some("B002UZMLXM".into()),
                    ..Default::default()
                }),
            ),
            (edition("Someone Else"), Some(EditionBook::default())),
        ];
        assert_eq!(
            matched_edition(&several, &payload).map(|e| e.name.as_str()),
            Some("Michael Kramer")
        );
        let unknown = [(edition("A"), None), (edition("B"), None)];
        assert!(matched_edition(&unknown, &payload).is_none(), "no guessing");

        let details = edition_book(&payload).expect("a book's");
        assert_eq!(details.asin.as_deref(), Some("B002UZMLXM"));
        assert_eq!(details.release_date.as_deref(), Some("2009-03-01"));
        assert_eq!(details.publisher.as_deref(), Some("Macmillan Audio"));
        assert!(edition_book(&empty_payload()).is_none());
    }

    mod chapters {
        use noflex_core::providers::metadata::ChapterMark;

        use super::*;

        fn recording(runtime_ms: i64, chapters: &[(i64, &str)], source: ChaptersSource) -> Edition {
            Edition {
                id: noflex_core::EditionId::new(),
                work_id: WorkId::new(),
                name: "Default".into(),
                runtime_ms: Some(runtime_ms),
                chapters: chapters
                    .iter()
                    .map(|(at, title)| Chapter {
                        position_ms: *at,
                        title: Some((*title).into()),
                    })
                    .collect(),
                chapters_source: source,
            }
        }

        fn provider(timed_for: i64, lead_in: i64, lead_out: i64) -> BookDetails {
            let mark = |start_ms, length_ms, title: &str| ChapterMark {
                title: title.into(),
                start_ms,
                length_ms,
            };
            BookDetails {
                chapters: vec![
                    mark(0, 30_000, "Opening Credits"),
                    mark(30_000, 3_600_000, "Prologue"),
                    mark(3_630_000, timed_for - 3_630_000, "Chapter 1"),
                ],
                chapters_runtime_ms: Some(timed_for),
                chapters_lead_in_ms: Some(lead_in),
                chapters_lead_out_ms: Some(lead_out),
                ..Default::default()
            }
        }

        fn starts(chapters: Option<Vec<Chapter>>) -> Option<Vec<i64>> {
            chapters.map(|c| c.into_iter().map(|c| c.position_ms).collect())
        }

        #[test]
        fn they_fit_a_recording_within_two_seconds() {
            let edition = recording(7_201_500, &[], ChaptersSource::File);
            assert_eq!(
                starts(provider_chapters(
                    &provider(7_200_000, 0, 0),
                    &edition,
                    &[0]
                )),
                Some(vec![0, 30_000, 3_630_000])
            );
            let edition = recording(7_203_000, &[], ChaptersSource::File);
            assert_eq!(
                provider_chapters(&provider(7_200_000, 0, 0), &edition, &[0]),
                None,
                "three seconds out is another recording"
            );
            let untimed = BookDetails {
                chapters_runtime_ms: None,
                ..provider(7_200_000, 0, 0)
            };
            assert_eq!(provider_chapters(&untimed, &edition, &[0]), None);
        }

        #[test]
        fn a_trimmed_recording_takes_them_shifted_by_the_lead_in() {
            // Timed with 2 s of intro and 3 s of outro this recording lacks.
            let edition = recording(7_195_000, &[], ChaptersSource::File);
            let chapters = provider_chapters(&provider(7_200_000, 2_000, 3_000), &edition, &[0]);
            assert_eq!(starts(chapters), Some(vec![0, 28_000, 3_628_000]));

            // A lead-in longer than the first chapter drops it.
            let edition = recording(7_160_000, &[], ChaptersSource::File);
            let chapters = provider_chapters(&provider(7_200_000, 40_000, 0), &edition, &[0])
                .expect("fits once shifted");
            assert_eq!(chapters[0].title.as_deref(), Some("Prologue"));
            assert_eq!(chapters[0].position_ms, 0);
            assert_eq!(chapters.len(), 2);
        }

        #[test]
        fn they_never_replace_chapters_set_by_hand_or_named_by_the_files() {
            let details = provider(7_200_000, 0, 0);
            let manual = recording(7_200_000, &[(0, "Mine")], ChaptersSource::Manual);
            assert_eq!(provider_chapters(&details, &manual, &[0]), None);
            let named = recording(
                7_200_000,
                &[(0, "Prologue"), (60_000, "The Mists")],
                ChaptersSource::File,
            );
            assert_eq!(provider_chapters(&details, &named, &[0]), None);
        }

        #[test]
        fn they_replace_generic_per_part_and_earlier_providers_chapters() {
            let details = provider(7_200_000, 0, 0);
            for edition in [
                recording(
                    7_200_000,
                    &[(0, "Chapter 1"), (60_000, "Chapter 2")],
                    ChaptersSource::File,
                ),
                recording(
                    7_200_000,
                    &[(0, "01"), (60_000, "Track 2")],
                    ChaptersSource::File,
                ),
                recording(7_200_000, &[(0, "Elsewhere")], ChaptersSource::Provider),
            ] {
                assert!(provider_chapters(&details, &edition, &[0]).is_some());
            }
            let per_part = recording(
                7_200_000,
                &[(0, "Mistborn 01"), (3_600_000, "Mistborn 02")],
                ChaptersSource::File,
            );
            assert!(provider_chapters(&details, &per_part, &[0, 3_600_000]).is_some());
            assert!(
                provider_chapters(&details, &per_part, &[0, 3_500_000]).is_none(),
                "chapters off the parts' starts are the files' own"
            );
        }
    }
}
