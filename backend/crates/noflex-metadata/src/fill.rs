// SPDX-License-Identifier: AGPL-3.0-only
//
// Filling in what a work's match left empty from providers other than the
// one that matched it. The matching provider's answer stays whole; another
// provider only writes where nothing is, where nobody locked it, and where it
// wrote before, and it replaces only its own earlier contributions. What it
// wrote is recorded per field (`WorkFill`) so it's credited and so the
// matching provider's next answer takes the field back.

use noflex_core::{EditionId, TagId, WorkField, providers::MetadataPayload};
use noflex_storage::domain::{
    CATEGORY_TAG_NAMESPACE, EditionBook, PUBLISHER_TAG_NAMESPACE, SERIES_TAG_NAMESPACE,
    TagAssignment, Work, WorkFill,
};

use crate::{TagDraft, apply_payload};

/// The work fields a provider may fill, by their [`WorkFill::field`] name.
const WORK_FIELDS: [(&str, WorkField); 4] = [
    ("overview", WorkField::Overview),
    ("original_title", WorkField::OriginalTitle),
    ("year", WorkField::Year),
    ("release_date", WorkField::ReleaseDate),
];

/// The edition fields a provider may fill. Its identifiers (ISBN, ASIN) and
/// format are the files' own, and its runtime is measured from them.
const EDITION_FIELDS: [&str; 7] = [
    "subtitle",
    "edition_title",
    "publisher",
    "imprint",
    "language",
    "release_date",
    "page_count",
];

/// An edition field's [`WorkFill::field`] name: `edition/<id>/<field>`.
pub fn edition_field(edition: EditionId, field: &str) -> String {
    format!("edition/{edition}/{field}")
}

/// The name an edition's chapters are recorded under as filled.
pub fn chapters_field(edition: EditionId) -> String {
    edition_field(edition, "chapters")
}

/// The [`WorkFill::field`] name of the position a provider gave a series
/// place another provider put the work in.
pub fn series_position_field(tag: TagId) -> String {
    format!("series/{tag}/position")
}

/// A series' name as providers spelling it differently still agree on:
/// "The Stormlight Archive" and "Stormlight Archive".
fn series_key(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    let lower = lower.strip_prefix("the ").unwrap_or(&lower);
    lower.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// What `provider`'s answer does to a series place another provider gave
/// the work.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionFill {
    pub tag: TagId,
    /// The assignment's own, kept as it is.
    pub source: String,
    pub weight: f32,
    /// The assignment's metadata with the position written or taken back;
    /// `None` when it stays as it is.
    pub metadata: Option<serde_json::Value>,
    /// Whether the position is now `provider`'s.
    pub filled: bool,
}

/// The positions `provider`'s answer gives the series places other
/// providers put `work` in without one: a series it names too, by a name
/// that agrees ([`series_key`]), that has no position or one `provider`
/// gave before. A position of `provider`'s that its answer (`None`: it no
/// longer knows the work) doesn't give any more is taken back. Nothing
/// while the work's series are locked.
pub fn fill_positions(
    work: &Work,
    payload: Option<&MetadataPayload>,
    provider: &str,
    assignments: &[TagAssignment],
    fills: &[WorkFill],
) -> Vec<PositionFill> {
    if work.locked_fields.contains(&WorkField::Series) {
        return Vec::new();
    }
    let own = format!("provider:{provider}");
    let offered: Vec<(String, &str)> = payload
        .and_then(|p| p.book.as_ref())
        .map(|book| {
            book.series
                .iter()
                .filter_map(|s| Some((series_key(&s.name), s.position.as_deref()?)))
                .collect()
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    for assignment in assignments
        .iter()
        .filter(|a| a.tag.namespace == SERIES_TAG_NAMESPACE && a.source != own)
    {
        let field = series_position_field(assignment.tag.id);
        let ours = fills
            .iter()
            .any(|f| f.field == field && f.provider == provider);
        let current = assignment
            .metadata
            .0
            .get("position")
            .and_then(|p| p.as_str());
        if current.is_some() && !ours {
            continue;
        }
        let key = series_key(&assignment.tag.display);
        let position = offered.iter().find(|(k, _)| *k == key).map(|(_, p)| *p);
        let mut metadata = match &assignment.metadata.0 {
            serde_json::Value::Object(map) => map.clone(),
            _ => serde_json::Map::new(),
        };
        match position {
            Some(position) => {
                metadata.insert("position".into(), position.into());
            }
            None if ours => {
                metadata.remove("position");
            }
            None => continue,
        }
        let changed = current != position;
        out.push(PositionFill {
            tag: assignment.tag.id,
            source: assignment.source.clone(),
            weight: assignment.weight,
            metadata: changed.then_some(serde_json::Value::Object(metadata)),
            filled: position.is_some(),
        });
    }
    out
}

/// The series places on a work whose position `payload`, the matching
/// provider's, now gives itself, so a position another provider filled is
/// its again ([`fills_kept`]).
pub fn positions_held(assignments: &[TagAssignment], payload: &MetadataPayload) -> Vec<TagId> {
    let named: Vec<String> = payload
        .book
        .iter()
        .flat_map(|b| &b.series)
        .filter(|s| s.position.is_some())
        .map(|s| series_key(&s.name))
        .collect();
    assignments
        .iter()
        .filter(|a| a.tag.namespace == SERIES_TAG_NAMESPACE)
        .filter(|a| named.contains(&series_key(&a.tag.display)))
        .map(|a| a.tag.id)
        .collect()
}

/// The [`WorkField`] lock that covers tags in `namespace`, as
/// [`apply_payload`] applies them.
fn lock_of(namespace: &str) -> Option<WorkField> {
    match namespace {
        "genre" | "keyword" | "scale" => Some(WorkField::Genres),
        n if n == CATEGORY_TAG_NAMESPACE => Some(WorkField::Genres),
        "studio" => Some(WorkField::Studios),
        n if n == PUBLISHER_TAG_NAMESPACE => Some(WorkField::Studios),
        "person" => Some(WorkField::People),
        n if n == SERIES_TAG_NAMESPACE => Some(WorkField::Series),
        "parental" => Some(WorkField::ParentalRating),
        _ => None,
    }
}

/// Fill `work`'s fields from `provider`'s answer: each it has a value for,
/// that isn't locked, and that's empty or `provider`'s from before
/// ([`WorkFill`]s in `fills`). `None` for an answer that it doesn't know the
/// work any more: its fields are cleared. A field it filled before and no
/// longer has a value for is cleared too. Returns the fields that are now
/// `provider`'s, and whether `work` changed.
pub fn fill_work(
    work: &mut Work,
    payload: Option<&MetadataPayload>,
    provider: &str,
    fills: &[WorkFill],
) -> (Vec<String>, bool) {
    let mine = |field: &str| {
        fills
            .iter()
            .any(|f| f.field == field && f.provider == provider)
    };
    let release_date = payload.and_then(|p| match &p.book {
        Some(book) => book.original_publication_date.clone(),
        None => p.release_date.clone(),
    });
    let year = payload.and_then(|p| {
        p.year.or_else(|| {
            release_date
                .as_deref()
                .and_then(|date| date.get(..4))
                .and_then(|year| year.parse().ok())
        })
    });
    let overview = payload.and_then(|p| p.overview.clone().filter(|o| !o.trim().is_empty()));
    let original_title = payload.and_then(|p| p.original_title.clone());
    let mut filled = Vec::new();
    let mut changed = false;
    for (name, field) in WORK_FIELDS {
        if work.locked_fields.contains(&field) {
            continue;
        }
        let ours = mine(name);
        let empty = match field {
            WorkField::Overview => work.overview.is_none(),
            WorkField::OriginalTitle => work.original_title.is_none(),
            WorkField::Year => work.year.is_none(),
            _ => work.release_date.is_none(),
        };
        if !empty && !ours {
            continue;
        }
        let wrote = match field {
            WorkField::Overview => put(&mut work.overview, &overview),
            WorkField::OriginalTitle => put(&mut work.original_title, &original_title),
            WorkField::Year => put(&mut work.year, &year),
            _ => put(&mut work.release_date, &release_date),
        };
        changed |= wrote;
        let has = match field {
            WorkField::Overview => overview.is_some(),
            WorkField::OriginalTitle => original_title.is_some(),
            WorkField::Year => year.is_some(),
            _ => release_date.is_some(),
        };
        if has {
            filled.push(name.to_string());
        }
    }
    (filled, changed)
}

/// Write `value` into `slot`, clearing it when `value` is `None`; whether
/// that changed it.
fn put<T: Clone + PartialEq>(slot: &mut Option<T>, value: &Option<T>) -> bool {
    if slot == value {
        return false;
    }
    slot.clone_from(value);
    true
}

/// [`fill_work`] for an edition's details: `stored` with `details`' value for
/// each field that's empty or `provider`'s from before, a field of
/// `provider`'s it no longer has cleared. `details` is `None` for an answer
/// that doesn't know the work any more. Returns the details and the
/// [`edition_field`]s now `provider`'s.
pub fn fill_edition(
    edition: EditionId,
    stored: &EditionBook,
    details: Option<&EditionBook>,
    provider: &str,
    fills: &[WorkFill],
) -> (EditionBook, Vec<String>) {
    let mut out = stored.clone();
    let empty = EditionBook::default();
    let details = details.unwrap_or(&empty);
    let mut filled = Vec::new();
    for name in EDITION_FIELDS {
        let key = edition_field(edition, name);
        let ours = fills
            .iter()
            .any(|f| f.field == key && f.provider == provider);
        let (has, was_empty) = match name {
            "subtitle" => fill_one(&mut out.subtitle, &details.subtitle, ours),
            "edition_title" => fill_one(&mut out.edition_title, &details.edition_title, ours),
            "publisher" => fill_one(&mut out.publisher, &details.publisher, ours),
            "imprint" => fill_one(&mut out.imprint, &details.imprint, ours),
            "language" => fill_one(&mut out.language, &details.language, ours),
            "release_date" => fill_one(&mut out.release_date, &details.release_date, ours),
            _ => fill_one(&mut out.page_count, &details.page_count, ours),
        };
        if has && (was_empty || ours) {
            filled.push(key);
        }
    }
    (out, filled)
}

/// Fill one field when it's empty or `ours`; returns whether `value` has
/// anything, and whether the field was empty.
fn fill_one<T: Clone + PartialEq>(
    slot: &mut Option<T>,
    value: &Option<T>,
    ours: bool,
) -> (bool, bool) {
    let was_empty = slot.is_none();
    if was_empty || ours {
        put(slot, value);
    }
    (value.is_some(), was_empty)
}

/// What a provider's answer adds to a work's tags.
pub struct TagFill {
    /// Drafts in namespaces only `provider` has tagged the work in, or nobody
    /// has: write them sourced `provider:<provider>`.
    pub drafts: Vec<TagDraft>,
    /// `provider`'s earlier assignments its answer no longer names: remove
    /// them.
    pub stale: Vec<TagId>,
}

/// The tags `provider`'s answer may add to `work`, which carries
/// `assignments`: the drafts [`apply_payload`] makes of it (so locks hold),
/// kept only in namespaces with no assignment but `provider`'s own. `None`
/// for an answer that doesn't know the work any more.
pub fn fill_tags(
    work: &Work,
    payload: Option<&MetadataPayload>,
    provider: &str,
    assignments: &[TagAssignment],
) -> TagFill {
    let source = format!("provider:{provider}");
    let drafts: Vec<TagDraft> = match payload {
        Some(payload) => apply_payload(&mut work.clone(), payload).tags,
        None => Vec::new(),
    };
    let free = |namespace: &str| {
        assignments
            .iter()
            .filter(|a| a.tag.namespace == namespace)
            .all(|a| a.source == source)
    };
    let drafts: Vec<TagDraft> = drafts.into_iter().filter(|d| free(d.namespace)).collect();
    let stale = assignments
        .iter()
        .filter(|a| a.source == source)
        .filter(|a| !drafts.iter().any(|d| d.namespace == a.tag.namespace))
        .filter(|a| {
            lock_of(&a.tag.namespace).is_none_or(|lock| !work.locked_fields.contains(&lock))
        })
        .map(|a| a.tag.id)
        .collect();
    TagFill { drafts, stale }
}

/// `fills` without what the matching provider's answer now holds itself:
/// the work fields it `changed`, the fields of `edition` its `details` name,
/// that edition's chapters when `chapters` it set them, and the positions
/// of the series places in `positions` ([`positions_held`]).
pub fn fills_kept(
    fills: Vec<WorkFill>,
    changed: &[WorkField],
    edition: Option<(EditionId, &EditionBook)>,
    chapters: bool,
    positions: &[TagId],
) -> Vec<WorkFill> {
    let taken = |field: &str| {
        if positions
            .iter()
            .any(|tag| series_position_field(*tag) == field)
        {
            return true;
        }
        if let Some((_, lock)) = WORK_FIELDS.iter().find(|(name, _)| *name == field) {
            return changed.contains(lock);
        }
        let Some((id, details)) = edition else {
            return false;
        };
        let Some(name) = field
            .strip_prefix(&format!("edition/{id}/"))
            .map(str::to_string)
        else {
            return false;
        };
        match name.as_str() {
            "chapters" => chapters,
            "subtitle" => details.subtitle.is_some(),
            "edition_title" => details.edition_title.is_some(),
            "publisher" => details.publisher.is_some(),
            "imprint" => details.imprint.is_some(),
            "language" => details.language.is_some(),
            "release_date" => details.release_date.is_some(),
            "page_count" => details.page_count.is_some(),
            _ => false,
        }
    };
    fills.into_iter().filter(|f| !taken(&f.field)).collect()
}

#[cfg(test)]
mod tests {
    use noflex_core::{
        LibraryId, MetadataStatus, WorkId, WorkKind,
        providers::metadata::{BookDetails, BookSeries},
    };
    use noflex_storage::domain::Tag;
    use time::OffsetDateTime;

    use super::*;

    fn book() -> Work {
        let now = OffsetDateTime::now_utc();
        Work {
            id: WorkId::new(),
            kind: WorkKind::Book,
            parent_id: None,
            library_id: LibraryId::new(),
            title: "The Way of Kings".into(),
            sort_title: "Way of Kings".into(),
            year: Some(2010),
            release_date: None,
            overview: None,
            tagline: None,
            original_title: None,
            community_rating: None,
            external_ids: vec![],
            index_number: None,
            index_end: None,
            parent_index: None,
            metadata_status: MetadataStatus::Confirmed,
            locked_fields: vec![],
            metadata_provider: Some("winner".into()),
            scan_key: None,
            added_at: now,
            updated_at: now,
        }
    }

    fn answer() -> MetadataPayload {
        MetadataPayload {
            album_type: None,
            overview_source: None,
            external_ids: vec![],
            title: "Way of Kings".into(),
            sort_title: None,
            original_title: None,
            year: Some(2011),
            release_date: None,
            overview: Some("Roshar is a world of stone and storms.".into()),
            tagline: None,
            runtime_ms: None,
            genres: vec!["Fantasy".into()],
            studios: vec![],
            people: vec![],
            images: vec![],
            rating: None,
            ratings: vec![],
            original_language: None,
            origin_countries: vec![],
            keywords: vec![],
            budget_usd: None,
            book: Some(BookDetails {
                original_publication_date: Some("2010-08-31".into()),
                series: vec![BookSeries {
                    name: "The Stormlight Archive".into(),
                    position: Some("1".into()),
                    external_ids: vec![],
                }],
                ..Default::default()
            }),
        }
    }

    fn assigned(namespace: &str, display: &str, source: &str) -> TagAssignment {
        TagAssignment {
            tag: Tag {
                id: TagId::new(),
                namespace: namespace.into(),
                parent_id: None,
                slug: display.to_lowercase(),
                display: display.into(),
                metadata: serde_json::json!({}).into(),
            },
            weight: 1.0,
            source: source.into(),
            metadata: serde_json::json!({}).into(),
        }
    }

    fn fill(field: &str, provider: &str) -> WorkFill {
        WorkFill {
            field: field.into(),
            provider: provider.into(),
        }
    }

    #[test]
    fn only_empty_unlocked_fields_are_filled() {
        let mut work = book();
        work.locked_fields = vec![WorkField::ReleaseDate];
        let (filled, changed) = fill_work(&mut work, Some(&answer()), "wikidata", &[]);
        assert!(changed);
        assert_eq!(filled, ["overview"]);
        assert_eq!(work.year, Some(2010), "the match's year stays");
        assert_eq!(work.release_date, None, "a locked field is never filled");
        assert_eq!(
            work.overview.as_deref(),
            Some("Roshar is a world of stone and storms.")
        );
    }

    #[test]
    fn a_provider_replaces_and_clears_only_its_own() {
        let mut work = book();
        work.overview = Some("An older answer.".into());
        work.release_date = Some("2010".into());
        let fills = [fill("overview", "wikidata"), fill("release_date", "other")];

        let mut later = answer();
        later.overview = Some("A newer answer.".into());
        let (filled, _) = fill_work(&mut work, Some(&later), "wikidata", &fills);
        assert_eq!(work.overview.as_deref(), Some("A newer answer."));
        assert_eq!(
            work.release_date.as_deref(),
            Some("2010"),
            "another provider's fill"
        );
        assert_eq!(filled, ["overview"]);

        let (filled, changed) = fill_work(&mut work, None, "wikidata", &fills);
        assert!(changed && filled.is_empty());
        assert_eq!(work.overview, None, "it no longer knows the work");
        assert_eq!(work.release_date.as_deref(), Some("2010"));
    }

    #[test]
    fn tags_fill_only_namespaces_nobody_else_holds() {
        let work = book();
        let mine = assigned(SERIES_TAG_NAMESPACE, "Old Series", "provider:wikidata");
        let assignments = [assigned("genre", "Epic", "provider:winner"), mine.clone()];
        let fill = fill_tags(&work, Some(&answer()), "wikidata", &assignments);
        let namespaces: Vec<&str> = fill.drafts.iter().map(|d| d.namespace).collect();
        assert_eq!(
            namespaces,
            [SERIES_TAG_NAMESPACE],
            "the match's genres stay whole"
        );
        assert!(fill.stale.is_empty(), "its series is replaced, not removed");

        let taken = [
            assigned(SERIES_TAG_NAMESPACE, "File Series", "provider:file"),
            assigned("person", "Someone", "user"),
        ];
        assert!(
            fill_tags(&work, Some(&answer()), "wikidata", &taken)
                .drafts
                .iter()
                .all(|d| d.namespace == "genre"),
            "the files' series and a user's tags hold their namespaces"
        );

        let gone = fill_tags(&work, None, "wikidata", &assignments);
        assert!(gone.drafts.is_empty());
        assert_eq!(gone.stale, [mine.tag.id]);

        let mut locked = book();
        locked.locked_fields = vec![WorkField::Series];
        let fill = fill_tags(&locked, Some(&answer()), "wikidata", &assignments);
        assert!(
            fill.drafts
                .iter()
                .all(|d| d.namespace != SERIES_TAG_NAMESPACE)
        );
        assert!(
            fill.stale.is_empty(),
            "a locked namespace keeps what it has"
        );
    }

    #[test]
    fn edition_fields_fill_when_empty_or_their_own() {
        let edition = EditionId::new();
        let stored = EditionBook {
            publisher: Some("Tor".into()),
            page_count: Some(1000),
            ..Default::default()
        };
        let details = EditionBook {
            publisher: Some("Tor Books".into()),
            page_count: Some(1007),
            language: Some("en".into()),
            ..Default::default()
        };
        let fills = [fill(&edition_field(edition, "page_count"), "googlebooks")];
        let (out, filled) = fill_edition(edition, &stored, Some(&details), "googlebooks", &fills);
        assert_eq!(out.publisher.as_deref(), Some("Tor"));
        assert_eq!(out.page_count, Some(1007));
        assert_eq!(out.language.as_deref(), Some("en"));
        assert_eq!(
            filled,
            [
                edition_field(edition, "language"),
                edition_field(edition, "page_count")
            ]
        );
        let (out, filled) = fill_edition(edition, &out, None, "googlebooks", &fills);
        assert_eq!(out.page_count, None);
        assert_eq!(
            out.language.as_deref(),
            Some("en"),
            "not recorded as its own"
        );
        assert!(filled.is_empty());
    }

    #[test]
    fn a_series_place_without_a_position_takes_one_from_an_agreeing_name() {
        let work = book();
        let mut unnumbered = assigned(
            SERIES_TAG_NAMESPACE,
            "Stormlight Archive",
            "provider:winner",
        );
        let numbered = assigned(SERIES_TAG_NAMESPACE, "Cosmere", "provider:winner");
        let mut with_position = numbered.clone();
        with_position.metadata = serde_json::json!({ "position": "9" }).into();
        let assignments = [unnumbered.clone(), with_position.clone()];
        let mut answer = answer();
        if let Some(book) = answer.book.as_mut() {
            book.series.push(BookSeries {
                name: "Cosmere".into(),
                position: Some("1".into()),
                external_ids: vec![],
            });
        }

        let fills = fill_positions(&work, Some(&answer), "wikidata", &assignments, &[]);
        assert_eq!(fills.len(), 1, "a position the match gave stays: {fills:?}");
        assert_eq!(fills[0].tag, unnumbered.tag.id);
        assert_eq!(fills[0].source, "provider:winner");
        assert_eq!(
            fills[0].metadata,
            Some(serde_json::json!({ "position": "1" }))
        );
        assert!(fills[0].filled);

        // Its own position, the answer no longer giving it, is taken back.
        unnumbered.metadata = serde_json::json!({ "position": "1" }).into();
        let own = [fill(&series_position_field(unnumbered.tag.id), "wikidata")];
        let gone = fill_positions(&work, None, "wikidata", &[unnumbered.clone()], &own);
        assert_eq!(gone[0].metadata, Some(serde_json::json!({})));
        assert!(!gone[0].filled);

        let mut locked = book();
        locked.locked_fields = vec![WorkField::Series];
        assert!(fill_positions(&locked, Some(&answer), "wikidata", &assignments, &[]).is_empty());

        assert_eq!(
            positions_held(&assignments, &answer),
            [unnumbered.tag.id, numbered.tag.id]
        );
    }

    #[test]
    fn the_match_takes_back_what_it_now_holds() {
        let edition = EditionId::new();
        let series = TagId::new();
        let fills = vec![
            fill("overview", "a"),
            fill("year", "a"),
            fill(&edition_field(edition, "publisher"), "b"),
            fill(&edition_field(edition, "page_count"), "b"),
            fill(&chapters_field(edition), "c"),
            fill(&series_position_field(series), "d"),
        ];
        let details = EditionBook {
            publisher: Some("Tor".into()),
            ..Default::default()
        };
        let kept = fills_kept(
            fills,
            &[WorkField::Overview],
            Some((edition, &details)),
            true,
            &[series],
        );
        assert_eq!(
            kept,
            [
                fill("year", "a"),
                fill(&edition_field(edition, "page_count"), "b")
            ]
        );
    }
}
