// SPDX-License-Identifier: AGPL-3.0-only

//! What Photos' models found in the caller's own library: search by
//! meaning, text, place, person, pet, label, date and camera; people and
//! pets and the corrections that make them right; places; and duplicates.
//!
//! Everything reads the caller's own library and nothing else, so an
//! administrator reaches only theirs, as with the photos themselves.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use async_graphql::{Context, Object, SimpleObject};
use noflex_core::{PhotoClusterId, PhotoDetectionId, TagId, WorkId};
use noflex_plugin_host::{PluginRegistry, embed_photo_query};
use noflex_storage::{
    Storage,
    photo_intelligence::{
        DetectionKind, PhotoCluster, PhotoDetection, PhotoMapPoint, PhotoPlace, PhotoSearchQuery,
    },
    photo_sharing::PhotoChange,
    photos::{PhotoAsset, PhotoLibrary},
    search::fuse_ranked,
};
use time::{Date, Month, OffsetDateTime};

use crate::{access, error::gql_err};

/// Most photos one list returns.
const MAX_FIRST: u32 = 1000;
/// Most photos a search returns.
const MAX_SEARCH: u32 = 200;
/// Most map points returned; a map past this shows the newest.
const MAX_MAP_POINTS: u32 = 20_000;
/// Longest query, in characters.
const MAX_QUERY_CHARS: usize = 200;
/// Longest name for a person or pet.
const MAX_NAME_CHARS: usize = 100;
/// Most clusters merged or detections split at once.
const MAX_IDS: usize = 500;
/// SigLIP 2's cosines between a query and a matching photo sit around 0.1–0.15
/// on a test set, and at 0.03–0.06 for the rest, so a semantic match counts
/// only near the best one's score, and never below a floor: otherwise every
/// query matches every photo, ranked.
const SEMANTIC_FLOOR: f32 = 0.065;
const SEMANTIC_RELATIVE: f32 = 0.6;

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

/// The caller's own library, if they have one.
async fn own(ctx: &Context<'_>) -> async_graphql::Result<Option<PhotoLibrary>> {
    let user = access::user(ctx)?;
    storage(ctx)?.photo_library_of(user).await.map_err(gql_err)
}

async fn own_required(ctx: &Context<'_>) -> async_graphql::Result<PhotoLibrary> {
    own(ctx)
        .await?
        .ok_or_else(|| async_graphql::Error::new("you don't have a Photos library"))
}

fn first(first: Option<u32>, default: u32, max: u32) -> u32 {
    first.unwrap_or(default).clamp(1, max)
}

/// A photo a search found, and why.
#[derive(SimpleObject)]
pub struct PhotoSearchHit {
    pub asset: PhotoAsset,
    /// The fused score; only its order means anything.
    pub score: f32,
    /// How close the photo is to the query by meaning, as the image model's
    /// cosine; null when it didn't match by meaning.
    pub similarity: Option<f32>,
    /// Why it matched, strongest reason first: `person`, `pet`, `place`,
    /// `label`, `text`, `camera`, `date`, `meaning`.
    pub matched_fields: Vec<String>,
}

/// A merge's outcome: the person or pet that's left, and those merged away.
#[derive(SimpleObject)]
pub struct PhotoClusterMerge {
    pub cluster: PhotoCluster,
    pub removed_ids: Vec<PhotoClusterId>,
}

/// Photos that look alike, for review.
#[derive(SimpleObject)]
pub struct PhotoDuplicateGroup {
    /// The same picture more than once, rather than one moment shot twice.
    pub exact: bool,
    /// Oldest first.
    pub assets: Vec<PhotoAsset>,
}

/// The month or year a query names, if it does, and the query without it.
fn named_time(query: &str) -> Option<(OffsetDateTime, OffsetDateTime)> {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let year = words
        .iter()
        .filter_map(|w| w.parse::<i32>().ok())
        .find(|y| (1826..=2200).contains(y))?;
    let month = words.iter().find_map(|word| {
        (word.len() >= 3)
            .then(|| MONTHS.iter().position(|m| m.starts_with(word.as_str())))
            .flatten()
    });
    let start = |year: i32, month: Month| {
        Date::from_calendar_date(year, month, 1)
            .ok()
            .map(|d| d.midnight().assume_utc())
    };
    match month {
        Some(index) => {
            let month = Month::try_from(index as u8 + 1).ok()?;
            let (next_year, next) = if month == Month::December {
                (year + 1, Month::January)
            } else {
                (year, month.next())
            };
            Some((start(year, month)?, start(next_year, next)?))
        }
        None => Some((
            start(year, Month::January)?,
            start(year + 1, Month::January)?,
        )),
    }
}

/// Full-text query of every word, quoted so nothing typed is syntax.
fn words_query(query: &str) -> String {
    query
        .split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|c| !matches!(c, '"' | '\\'))
                .take(40)
                .collect::<String>()
        })
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .take(16)
        .map(|word| format!("+\"{word}\""))
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Default)]
pub struct PhotoIntelligenceQuery;

#[Object]
impl PhotoIntelligenceQuery {
    /// Search the caller's photos by what they show (in any language), the
    /// text in them, where they were taken, who and which pet is in them,
    /// labels, the month or year, and the camera. Ranked by reciprocal rank
    /// fusion of each, the best `first` (60 unless asked, 200 at most);
    /// empty without a library.
    async fn photo_search(
        &self,
        ctx: &Context<'_>,
        query: String,
        first: Option<u32>,
    ) -> async_graphql::Result<Vec<PhotoSearchHit>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        if query.chars().count() > MAX_QUERY_CHARS {
            return Err(async_graphql::Error::new(format!(
                "a search is at most {MAX_QUERY_CHARS} characters"
            )));
        }
        let Some(library) = own(ctx).await? else {
            return Ok(Vec::new());
        };
        let limit = self::first(first, 60, MAX_SEARCH);
        let vector = match ctx.data_opt::<Arc<PluginRegistry>>() {
            Some(registry) => match embed_photo_query(registry, query.to_string()).await {
                Ok(Some(mut outcome)) if !outcome.vectors.is_empty() => {
                    Some((outcome.namespace, outcome.vectors.remove(0)))
                }
                Ok(_) => None,
                Err(error) => {
                    // Searching by everything else still answers.
                    tracing::warn!(%error, "photo search: embedding the query failed");
                    None
                }
            },
            None => None,
        };
        let storage = storage(ctx)?;
        let lists = storage
            .photo_search_lists(
                library.library_id,
                &PhotoSearchQuery {
                    words: words_query(query),
                    text: query.to_lowercase(),
                    vector,
                    taken_between: named_time(query),
                    limit,
                },
            )
            .await
            .map_err(gql_err)?;
        let best = lists.semantic.first().map_or(0.0, |(_, s)| *s);
        let floor = SEMANTIC_FLOOR.max(best * SEMANTIC_RELATIVE);
        let semantic: Vec<(WorkId, f32)> = lists
            .semantic
            .into_iter()
            .filter(|(_, similarity)| *similarity >= floor)
            .collect();
        let mut fields: HashMap<WorkId, Vec<String>> = HashMap::new();
        let mut named_by_field: HashMap<&str, Vec<WorkId>> = HashMap::new();
        for hit in &lists.named {
            named_by_field
                .entry(hit.field)
                .or_default()
                .push(hit.work_id);
        }
        let mut ranked: Vec<Vec<WorkId>> = Vec::new();
        // Strongest reasons first, which is the order a hit lists them in.
        for field in ["person", "pet", "place", "label", "camera"] {
            if let Some(works) = named_by_field.remove(field) {
                for work in &works {
                    fields.entry(*work).or_default().push(field.into());
                }
                ranked.push(works);
            }
        }
        for (field, works) in [("text", &lists.text), ("date", &lists.dated)] {
            for work in works {
                fields.entry(*work).or_default().push(field.into());
            }
            ranked.push(works.clone());
        }
        let similarity: HashMap<WorkId, f32> = semantic.iter().copied().collect();
        for (work, _) in &semantic {
            fields.entry(*work).or_default().push("meaning".into());
        }
        ranked.push(semantic.iter().map(|(work, _)| *work).collect());
        // A query naming the time narrows to it: "beach 2023" is beaches in
        // 2023, not every photo of that year.
        let dated: Option<HashSet<WorkId>> =
            named_time(query).map(|_| lists.dated.iter().copied().collect());
        let mut fused = fuse_ranked(&ranked);
        if let Some(dated) = &dated
            && fused
                .iter()
                .any(|(w, _)| dated.contains(w) && fields[w].len() > 1)
        {
            fused.retain(|(work, _)| dated.contains(work) && fields[work].len() > 1);
        }
        // Anything matching by name comes before what only looks like it.
        let by_name = |work: &WorkId| {
            fields[work]
                .iter()
                .any(|f| matches!(f.as_str(), "person" | "pet" | "place" | "label" | "text"))
        };
        fused.sort_by(|a, b| by_name(&b.0).cmp(&by_name(&a.0)).then(b.1.total_cmp(&a.1)));
        fused.truncate(limit as usize);
        let ids: Vec<WorkId> = fused.iter().map(|(work, _)| *work).collect();
        let assets = storage
            .photo_assets_in(library.library_id, &ids)
            .await
            .map_err(gql_err)?;
        let scores: HashMap<WorkId, f32> = fused.into_iter().collect();
        Ok(assets
            .into_iter()
            .map(|asset| PhotoSearchHit {
                score: scores[&asset.work_id],
                similarity: similarity.get(&asset.work_id).copied(),
                matched_fields: fields.remove(&asset.work_id).unwrap_or_default(),
                asset,
            })
            .collect())
    }

    /// The people (faces) or pets in the caller's photos, named ones first,
    /// then the most photographed. Hidden ones only when asked for.
    async fn photo_people(
        &self,
        ctx: &Context<'_>,
        #[graphql(default_with = "DetectionKind::Face")] kind: DetectionKind,
        #[graphql(default)] include_hidden: bool,
    ) -> async_graphql::Result<Vec<PhotoCluster>> {
        let Some(library) = own(ctx).await? else {
            return Ok(Vec::new());
        };
        storage(ctx)?
            .photo_clusters(library.library_id, kind, include_hidden)
            .await
            .map_err(gql_err)
    }

    /// One person or pet; null if it isn't the caller's.
    async fn photo_cluster(
        &self,
        ctx: &Context<'_>,
        id: PhotoClusterId,
    ) -> async_graphql::Result<Option<PhotoCluster>> {
        let Some(library) = own(ctx).await? else {
            return Ok(None);
        };
        storage(ctx)?
            .photo_cluster(library.library_id, id)
            .await
            .map_err(gql_err)
    }

    /// The photos a person or pet is in, newest first, from `offset` on;
    /// the person's `assetCount` says how many there are in all.
    async fn photo_cluster_assets(
        &self,
        ctx: &Context<'_>,
        id: PhotoClusterId,
        first: Option<u32>,
        #[graphql(default)] offset: u32,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        let Some(library) = own(ctx).await? else {
            return Ok(Vec::new());
        };
        storage(ctx)?
            .photo_cluster_assets(
                library.library_id,
                id,
                self::first(first, 500, MAX_FIRST),
                offset,
            )
            .await
            .map_err(gql_err)
    }

    /// The faces and pets found in one of the caller's photos.
    async fn photo_detections(
        &self,
        ctx: &Context<'_>,
        work_id: WorkId,
    ) -> async_graphql::Result<Vec<PhotoDetection>> {
        let Some(library) = own(ctx).await? else {
            return Ok(Vec::new());
        };
        storage(ctx)?
            .photo_detections_of(library.library_id, work_id)
            .await
            .map_err(gql_err)
    }

    /// Where the caller's photos were taken: countries, their regions, and
    /// cities, each with its parent, outermost first.
    async fn photo_places(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<PhotoPlace>> {
        let Some(library) = own(ctx).await? else {
            return Ok(Vec::new());
        };
        storage(ctx)?
            .photo_places(library.library_id)
            .await
            .map_err(gql_err)
    }

    /// The caller's photos taken in a place, newest first, from `offset`
    /// on; the place's `assetCount` says how many there are in all.
    async fn photo_place_assets(
        &self,
        ctx: &Context<'_>,
        id: TagId,
        first: Option<u32>,
        #[graphql(default)] offset: u32,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        let Some(library) = own(ctx).await? else {
            return Ok(Vec::new());
        };
        storage(ctx)?
            .photo_place_assets(
                library.library_id,
                id,
                self::first(first, 500, MAX_FIRST),
                offset,
            )
            .await
            .map_err(gql_err)
    }

    /// Where each of the caller's photos with a position was taken, newest
    /// first, for a map.
    async fn photo_map_points(
        &self,
        ctx: &Context<'_>,
        first: Option<u32>,
    ) -> async_graphql::Result<Vec<PhotoMapPoint>> {
        let Some(library) = own(ctx).await? else {
            return Ok(Vec::new());
        };
        storage(ctx)?
            .photo_map_points(
                library.library_id,
                self::first(first, MAX_MAP_POINTS, MAX_MAP_POINTS),
            )
            .await
            .map_err(gql_err)
    }

    /// The caller's own photos among `workIds`, in the order given: the
    /// photos under a dot on the map, for a grid of them. Others' photos,
    /// and trashed and locked ones, are left out. At most 500 at once.
    async fn photo_assets(
        &self,
        ctx: &Context<'_>,
        work_ids: Vec<WorkId>,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        check_ids(&work_ids)?;
        let Some(library) = own(ctx).await? else {
            return Ok(Vec::new());
        };
        storage(ctx)?
            .photo_assets_in(library.library_id, &work_ids)
            .await
            .map_err(gql_err)
    }

    /// The map Places draws, when a map plugin is loaded and an
    /// administrator has turned it on; null otherwise.
    async fn photo_map(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<PhotoMap>> {
        access::user(ctx)?;
        let Some(plugin) = ctx
            .data_opt::<Arc<PluginRegistry>>()
            .and_then(|registry| registry.map_tiles_plugin())
        else {
            return Ok(None);
        };
        match plugin.call_map_info().await {
            Ok((Some(style), attribution)) => Ok(Some(PhotoMap {
                style_url: format!("/photos/map/{style}"),
                attribution,
            })),
            Ok((None, _)) => Ok(None),
            Err(error) => {
                tracing::warn!(%error, "photo map: the plugin didn't answer");
                Ok(None)
            }
        }
    }

    /// Photos in the caller's library that look alike: the same picture
    /// more than once, or one moment shot twice. Pairs dismissed with
    /// `resolvePhotoDuplicates` don't come back.
    async fn photo_duplicates(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<PhotoDuplicateGroup>> {
        let Some(library) = own(ctx).await? else {
            return Ok(Vec::new());
        };
        let storage = storage(ctx)?;
        let id = library.library_id;
        let pairs: Vec<(WorkId, WorkId, bool)> = storage
            .photo_duplicate_pairs(id)
            .await
            .map_err(gql_err)?
            .into_iter()
            .map(|pair| (pair.a, pair.b, pair.same_picture))
            .collect();
        let groups = noflex_vision::duplicates::group(&pairs);
        let members: Vec<WorkId> = groups
            .iter()
            .flat_map(|group| group.members.iter().copied())
            .collect();
        let mut assets: HashMap<WorkId, PhotoAsset> = HashMap::with_capacity(members.len());
        for chunk in members.chunks(MAX_IDS) {
            for asset in storage.photo_assets_in(id, chunk).await.map_err(gql_err)? {
                assets.insert(asset.work_id, asset);
            }
        }
        let mut out = Vec::with_capacity(groups.len());
        for group in groups {
            let mut found: Vec<PhotoAsset> = group
                .members
                .iter()
                .filter_map(|work| assets.remove(work))
                .collect();
            found.sort_by_key(|asset| asset.taken_at);
            if found.len() > 1 {
                out.push(PhotoDuplicateGroup {
                    exact: group.exact,
                    assets: found,
                });
            }
        }
        out.sort_by_key(|group| group.assets[0].taken_at);
        Ok(out)
    }
}

/// The map behind Places, as clients load it.
#[derive(SimpleObject)]
pub struct PhotoMap {
    /// The style to load, under the server's map route
    /// (`/photos/map/{path}`); the URLs in it use the `noflex-map://`
    /// scheme, which a client fetches from that route.
    pub style_url: String,
    /// Whose map it is, which the map must show.
    pub attribution: String,
}

fn check_ids<T>(ids: &[T]) -> async_graphql::Result<()> {
    if ids.len() > MAX_IDS {
        return Err(async_graphql::Error::new(format!(
            "at most {MAX_IDS} at once"
        )));
    }
    Ok(())
}

#[derive(Default)]
pub struct PhotoIntelligenceMutation;

#[Object]
impl PhotoIntelligenceMutation {
    /// Name a person or pet, or with null or an empty name unname them.
    /// Naming confirms them: regrouping never dissolves them.
    async fn rename_photo_cluster(
        &self,
        ctx: &Context<'_>,
        id: PhotoClusterId,
        name: Option<String>,
    ) -> async_graphql::Result<PhotoCluster> {
        let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        if name
            .as_ref()
            .is_some_and(|n| n.chars().count() > MAX_NAME_CHARS)
        {
            return Err(async_graphql::Error::new(format!(
                "a name is at most {MAX_NAME_CHARS} characters"
            )));
        }
        let library = own_required(ctx).await?;
        storage(ctx)?
            .rename_photo_cluster(library.library_id, id, name.as_deref())
            .await
            .map_err(gql_err)
    }

    /// Hide a person or pet from People and Pets, or show them again.
    async fn set_photo_cluster_hidden(
        &self,
        ctx: &Context<'_>,
        id: PhotoClusterId,
        hidden: bool,
    ) -> async_graphql::Result<PhotoCluster> {
        let library = own_required(ctx).await?;
        storage(ctx)?
            .set_photo_cluster_hidden(library.library_id, id, hidden)
            .await
            .map_err(gql_err)
    }

    /// Say that `ids` are the same person or pet as `into`: their faces
    /// move to it, and they're removed.
    async fn merge_photo_clusters(
        &self,
        ctx: &Context<'_>,
        into: PhotoClusterId,
        ids: Vec<PhotoClusterId>,
    ) -> async_graphql::Result<PhotoClusterMerge> {
        check_ids(&ids)?;
        let library = own_required(ctx).await?;
        let removed_ids: Vec<PhotoClusterId> = ids.into_iter().filter(|id| *id != into).collect();
        let cluster = storage(ctx)?
            .merge_photo_clusters(library.library_id, into, &removed_ids)
            .await
            .map_err(gql_err)?;
        Ok(PhotoClusterMerge {
            cluster,
            removed_ids,
        })
    }

    /// Say that these faces (or pets) are someone else: they become a new
    /// person of their own.
    async fn split_photo_cluster(
        &self,
        ctx: &Context<'_>,
        detection_ids: Vec<PhotoDetectionId>,
    ) -> async_graphql::Result<PhotoCluster> {
        check_ids(&detection_ids)?;
        let library = own_required(ctx).await?;
        storage(ctx)?
            .split_photo_cluster(library.library_id, &detection_ids)
            .await
            .map_err(gql_err)
    }

    /// "Not this person": take a face out of its person for good.
    async fn reject_photo_detection(
        &self,
        ctx: &Context<'_>,
        id: PhotoDetectionId,
    ) -> async_graphql::Result<PhotoDetection> {
        let library = own_required(ctx).await?;
        storage(ctx)?
            .reject_photo_detection(library.library_id, id)
            .await
            .map_err(gql_err)
    }

    /// Say whose face (or which pet) this is.
    async fn assign_photo_detection(
        &self,
        ctx: &Context<'_>,
        id: PhotoDetectionId,
        cluster_id: PhotoClusterId,
    ) -> async_graphql::Result<PhotoDetection> {
        let library = own_required(ctx).await?;
        storage(ctx)?
            .assign_photo_detection(library.library_id, id, cluster_id)
            .await
            .map_err(gql_err)
    }

    /// Settle a group of look-alikes: `trash` goes to the trash, as
    /// `trashPhotos` would put it, and what's kept is never offered as
    /// duplicates of each other again. Returns what was trashed.
    async fn resolve_photo_duplicates(
        &self,
        ctx: &Context<'_>,
        keep: Vec<WorkId>,
        trash: Vec<WorkId>,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        check_ids(&keep)?;
        check_ids(&trash)?;
        if keep.iter().any(|work| trash.contains(work)) {
            return Err(async_graphql::Error::new(
                "a photo can't be both kept and trashed",
            ));
        }
        let library = own_required(ctx).await?;
        let storage = storage(ctx)?;
        if keep.len() > 1 {
            storage
                .dismiss_photo_duplicates(library.library_id, &keep)
                .await
                .map_err(gql_err)?;
        }
        // The trash `trashPhotos` puts photos in, so they come back the same
        // way and go for good after the same 30 days.
        storage
            .change_photo_assets(
                access::user(ctx)?,
                &trash,
                &PhotoChange::Trash(OffsetDateTime::now_utc()),
            )
            .await
            .map_err(gql_err)
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    #[test]
    fn a_query_can_name_a_month_or_a_year() {
        assert_eq!(
            named_time("beach july 2023"),
            Some((
                datetime!(2023-07-01 0:00 UTC),
                datetime!(2023-08-01 0:00 UTC)
            ))
        );
        assert_eq!(
            named_time("Dec 2019 snow"),
            Some((
                datetime!(2019-12-01 0:00 UTC),
                datetime!(2020-01-01 0:00 UTC)
            ))
        );
        assert_eq!(
            named_time("2024"),
            Some((
                datetime!(2024-01-01 0:00 UTC),
                datetime!(2025-01-01 0:00 UTC)
            ))
        );
        assert_eq!(named_time("dog on a beach"), None);
        assert_eq!(named_time("room 101"), None);
    }

    #[test]
    fn words_are_quoted_and_cleaned() {
        assert_eq!(words_query(r#"abbey "road\ !"#), r#"+"abbey" +"road""#);
    }
}
