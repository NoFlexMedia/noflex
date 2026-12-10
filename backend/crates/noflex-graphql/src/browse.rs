// SPDX-License-Identifier: AGPL-3.0-only
//
// Catalog browse queries. `list_works` with cursor pagination
// already existed in storage; this module is the resolver surface over
// it (plus the single-item and edition/media-file lookups).

use std::sync::Arc;

use async_graphql::{Context, Enum, ID, InputObject, Object, SimpleObject, connection::Connection};
use noflex_core::{EditionId, LibraryId, TagId, UserId, WorkId, WorkKind};
use noflex_storage::{
    BookGrouping, BookGroupsQuery, ListTagsQuery, ListWorksQuery, MatchMode, SortOrder, Storage,
    TagSummary, WatchedFilter, WorkFacet, WorkFacetValues, WorkFacetsQuery, WorkRule, WorkRules,
    domain::{
        BookGroup, ContentCategory, ContentCategoryCount, Edition, Image, ImageTarget, MediaFile,
        Tag, Work,
    },
};
use noflex_transcoder::{ClientCapabilities, ProbeReport, version_rank};
use serde::Deserialize;
use time::OffsetDateTime;

use crate::{access, error::gql_err, paging, parse_id};

const MAX_WORKS_BY_ID: usize = 60;
/// The most books a shelf's group shows of itself.
const MAX_GROUP_SAMPLES: i32 = 12;

/// What `works` and `workSections` list for their shared arguments, with no
/// page asked for yet. Another viewer's favorites or watch state are
/// administrators' to filter by.
fn works_query(
    ctx: &Context<'_>,
    library_id: Option<LibraryId>,
    category: Option<ContentCategory>,
    filter: Option<WorkFilterInput>,
    sort: Option<SortOrder>,
) -> async_graphql::Result<ListWorksQuery> {
    let request_user = access::request_user(ctx)?;
    let filter = filter.unwrap_or_default();
    let watched = filter.watched.map(|w| WatchedFilter {
        user_id: w.user_id,
        watched: w.watched.unwrap_or(true),
    });
    if !request_user.is_admin
        && filter
            .favorite_for
            .iter()
            .chain(watched.iter().map(|filter| &filter.user_id))
            .any(|user| *user != request_user.user_id)
    {
        return Err(async_graphql::Error::new("not found"));
    }
    Ok(ListWorksQuery {
        access_user_id: request_user.access_user_id(),
        library: library_id,
        category,
        parent: filter.parent_id,
        tag: filter.tag,
        kinds: filter.kinds.unwrap_or_default(),
        exclude_kinds: Vec::new(),
        within: None,
        year_min: filter.year_min,
        year_max: filter.year_max,
        favorite_for: filter.favorite_for,
        watched,
        rating_min: filter.rating_min,
        rating_max: filter.rating_max,
        added_after: filter.added_after,
        added_before: filter.added_before,
        has_children: filter.has_children,
        rules: filter.rules.map(WorkRules::from),
        viewer: Some(request_user.user_id),
        recursive: filter.recursive.unwrap_or(true),
        sort: sort.unwrap_or_default(),
        limit: 0,
        cursor: None,
    })
}

/// Works next to each other in a listing that share a first letter or a
/// decade: somewhere a jump control can take the viewer.
#[derive(SimpleObject)]
pub struct WorkSection {
    /// `A` to `Z` by a title's first letter after a leading article, `#`
    /// for what sorts before them (digits and symbols), `…` for what sorts
    /// after (other scripts); a decade's first year (`1990`); empty for
    /// works without a year.
    key: String,
    /// What a jump control shows for it: the letter, `1990s`, or `No year`.
    label: String,
    count: i32,
    /// Ask `works`, with the same arguments, for a page `after` this and it
    /// starts at the section's first work. Null for the first section.
    after: Option<String>,
}

impl From<noflex_storage::WorkSection> for WorkSection {
    fn from(section: noflex_storage::WorkSection) -> Self {
        let label = match section.key.as_str() {
            "" => "No year".to_string(),
            key if key.starts_with(|c: char| c.is_ascii_digit()) => format!("{key}s"),
            key => key.to_string(),
        };
        Self {
            key: section.key,
            label,
            count: i32::try_from(section.count).unwrap_or(i32::MAX),
            after: section.after.map(|cursor| cursor.0),
        }
    }
}

#[derive(InputObject, Default)]
pub struct WorkFilterInput {
    /// Restrict to children of this work (e.g. episodes of a season).
    pub parent_id: Option<WorkId>,
    /// Restrict to works carrying this tag.
    pub tag: Option<TagId>,
    pub kinds: Option<Vec<WorkKind>>,
    pub year_min: Option<i32>,
    pub year_max: Option<i32>,
    /// Only works this user has favorited.
    pub favorite_for: Option<UserId>,
    /// Filter by one user's watched state.
    pub watched: Option<WatchedFilterInput>,
    /// Inclusive bounds on community rating; unrated works are
    /// excluded whenever a bound is set.
    pub rating_min: Option<f64>,
    pub rating_max: Option<f64>,
    /// Inclusive bounds on when the work was added to the library.
    pub added_after: Option<OffsetDateTime>,
    pub added_before: Option<OffsetDateTime>,
    /// Only works with children, or without: `true` with `kinds: [ARTIST]`
    /// lists album artists, leaving out performers credited only on others'
    /// tracks.
    pub has_children: Option<bool>,
    /// Conditions on what a work is and how the caller has watched it. Unlike
    /// the fields above, their values mean the same on every server.
    pub rules: Option<WorkRuleGroupInput>,
    /// Include descendant works (episodes under seasons, …); defaults
    /// to true.
    pub recursive: Option<bool>,
}

/// A condition on one facet: `match` of `values` must apply to the work.
/// `workFacets` lists the values worth offering.
#[derive(InputObject)]
pub struct WorkRuleInput {
    pub facet: WorkFacet,
    pub values: Vec<String>,
    /// Defaults to `ANY`.
    #[graphql(name = "match")]
    pub mode: Option<MatchMode>,
}

/// Conditions combined by `match`, which may themselves be groups.
#[derive(InputObject)]
pub struct WorkRuleGroupInput {
    /// Defaults to `ALL`.
    #[graphql(name = "match")]
    pub mode: Option<MatchMode>,
    pub rules: Option<Vec<WorkRuleInput>>,
    pub groups: Option<Vec<WorkRuleGroupInput>>,
}

impl From<WorkRuleGroupInput> for WorkRules {
    fn from(group: WorkRuleGroupInput) -> Self {
        Self {
            mode: group.mode.unwrap_or_default(),
            rules: group
                .rules
                .unwrap_or_default()
                .into_iter()
                .map(|rule| WorkRule {
                    facet: rule.facet,
                    values: rule.values,
                    mode: rule.mode.unwrap_or(MatchMode::Any),
                })
                .collect(),
            groups: group
                .groups
                .unwrap_or_default()
                .into_iter()
                .map(Self::from)
                .collect(),
        }
    }
}

/// Watched-state filter for one user. `watched` defaults to true;
/// pass `watched: false` for works the user has not completed
/// (including never-played).
#[derive(InputObject)]
pub struct WatchedFilterInput {
    /// The user whose played state is consulted.
    pub user_id: UserId,
    pub watched: Option<bool>,
}

/// Closed set of image-target kinds, mirroring [`ImageTarget`]'s
/// variants — kept separate so the query takes a flat
/// `(kind, id)` pair instead of a tagged input union.
#[derive(Enum, Copy, Clone, Eq, PartialEq)]
pub enum ImageTargetKind {
    Work,
    Edition,
    Tag,
}

#[derive(Default)]
pub struct BrowseQuery;

#[Object]
impl BrowseQuery {
    /// The categories holding at least one top-level work the caller can
    /// access, for building navigation.
    async fn content_categories(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<ContentCategoryCount>> {
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let user = access::request_user(ctx)?;
        storage
            .content_category_counts(user.access_user_id())
            .await
            .map_err(gql_err)
    }

    /// Works the caller can access, optionally filtered and sorted.
    /// `libraryId` restricts to one library; `category` restricts to one
    /// content category's top-level works across libraries, or with
    /// `filter.kinds` to its works of those kinds at any depth (Music's
    /// albums and tracks). `first` defaults to 50, max 200. A `RANDOM` sort
    /// is a single page.
    // Each parameter is one GraphQL field argument.
    #[allow(clippy::too_many_arguments)]
    #[graphql(complexity = "paging::cost(first, 50, 200, child_complexity)")]
    async fn works(
        &self,
        ctx: &Context<'_>,
        library_id: Option<LibraryId>,
        category: Option<ContentCategory>,
        filter: Option<WorkFilterInput>,
        sort: Option<SortOrder>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, Work>> {
        let window = paging::Window::new(first, after, 50, 200)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let resumed = window.after.is_some();
        let page = storage
            .list_works(&ListWorksQuery {
                limit: window.first,
                cursor: window.after,
                ..works_query(ctx, library_id, category, filter, sort)?
            })
            .await
            .map_err(gql_err)?;
        Ok(paging::from_item_page(page, resumed))
    }

    /// The listing `works` gives for the same arguments, divided into the
    /// sections a viewer can jump between, in its order: by first letter
    /// for `TITLE_ASC` and `TITLE_DESC`, by decade for `YEAR_ASC`,
    /// `YEAR_DESC` and `DATE_RELEASED_DESC`, and none for any other sort.
    /// Their counts add up to every work the listing holds.
    async fn work_sections(
        &self,
        ctx: &Context<'_>,
        library_id: Option<LibraryId>,
        category: Option<ContentCategory>,
        filter: Option<WorkFilterInput>,
        sort: Option<SortOrder>,
    ) -> async_graphql::Result<Vec<WorkSection>> {
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let sections = storage
            .work_sections(&works_query(ctx, library_id, category, filter, sort)?)
            .await
            .map_err(gql_err)?;
        Ok(sections.into_iter().map(WorkSection::from).collect())
    }

    /// The authors or series holding books the caller can see, in one library
    /// or one category (`BOOKS`, `AUDIOBOOKS`), ordered as a shelf heads them:
    /// authors by surname, series by name without a leading article. Each
    /// comes with how many of those books it holds and its first `samples`
    /// in its own order (default 3, at most 12). `first` defaults to 50,
    /// max 100. The books themselves, in the same order, are `works` sorted
    /// `AUTHOR_ASC` or `SERIES_ASC`.
    // Each parameter is one GraphQL field argument.
    #[allow(clippy::too_many_arguments)]
    #[graphql(complexity = "paging::cost(first, 50, 100, child_complexity)")]
    async fn book_groups(
        &self,
        ctx: &Context<'_>,
        by: BookGrouping,
        library_id: Option<LibraryId>,
        category: Option<ContentCategory>,
        samples: Option<i32>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, BookGroup>> {
        let window = paging::Window::new(first, after, 50, 100)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let request_user = access::request_user(ctx)?;
        let resumed = window.after.is_some();
        let page = storage
            .list_book_groups(&BookGroupsQuery {
                access_user_id: request_user.access_user_id(),
                library: library_id,
                category,
                by,
                samples: samples.unwrap_or(3).clamp(0, MAX_GROUP_SAMPLES) as u32,
                limit: window.first,
                cursor: window.after,
            })
            .await
            .map_err(gql_err)?;
        Ok(paging::from_item_page(page, resumed))
    }

    /// The values worth offering as `WorkRuleInput`s among the top-level works
    /// the caller can access, optionally in one library or category. With a
    /// `category` and `kinds` it holds below its top level, those works count
    /// instead, as `works` lists them: Music's tracks carry its genres and
    /// moods. Facets with nothing to offer are left out. Walks every file in
    /// scope, so ask for it when someone opens the filters rather than with
    /// each page.
    async fn work_facets(
        &self,
        ctx: &Context<'_>,
        library_id: Option<LibraryId>,
        category: Option<ContentCategory>,
        kinds: Option<Vec<WorkKind>>,
    ) -> async_graphql::Result<Vec<WorkFacetValues>> {
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let request_user = access::request_user(ctx)?;
        storage
            .work_facets(&WorkFacetsQuery {
                access_user_id: request_user.access_user_id(),
                library: library_id,
                category,
                kinds: kinds.unwrap_or_default(),
            })
            .await
            .map_err(gql_err)
    }

    /// A single work by id; null when it doesn't exist.
    async fn work(&self, ctx: &Context<'_>, id: WorkId) -> async_graphql::Result<Option<Work>> {
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let request_user = access::request_user(ctx)?;
        let Some(work) = storage.get_work(id).await.map_err(gql_err)? else {
            return Ok(None);
        };
        access::visible_work(storage, request_user, work).await
    }

    /// The folder holding every file beneath a work, at any depth: for a
    /// series, the one its seasons sit in, which the scanner named it after.
    /// Null when the work has no files or the caller can't see it.
    async fn work_folder(
        &self,
        ctx: &Context<'_>,
        id: WorkId,
    ) -> async_graphql::Result<Option<String>> {
        let Some(work) = self.work(ctx, id).await? else {
            return Ok(None);
        };
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let Some((first, last)) = storage.media_path_span(work.id).await.map_err(gql_err)? else {
            return Ok(None);
        };
        let Some(folder) = shared_folder(&first, &last) else {
            return Ok(None);
        };
        // One season's files share its folder; the series is the one above.
        if work.kind == WorkKind::Series
            && let Some((parent, name)) = split_folder(&folder)
            && noflex_scanner::parser::parse_season_folder(name).is_some()
        {
            return Ok(Some(parent.to_string()));
        }
        Ok(Some(folder))
    }

    /// The given works the caller can see, in the order asked, for keeping
    /// cards already on screen up to date. At most 60 ids.
    #[graphql(complexity = "ids.len() * child_complexity + 1")]
    async fn works_by_id(
        &self,
        ctx: &Context<'_>,
        ids: Vec<WorkId>,
    ) -> async_graphql::Result<Vec<Work>> {
        if ids.len() > MAX_WORKS_BY_ID {
            return Err(async_graphql::Error::new(format!(
                "at most {MAX_WORKS_BY_ID} ids"
            )));
        }
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let works = storage.get_works(&ids).await.map_err(gql_err)?;
        crate::visible_works(storage, access::request_user(ctx)?, works, MAX_WORKS_BY_ID).await
    }

    /// Tags across the given namespaces (empty = all), each with its
    /// work count, ordered by display name. `first` defaults to 50, max
    /// 200.
    #[graphql(complexity = "paging::cost(first, 50, 200, child_complexity)")]
    async fn tags(
        &self,
        ctx: &Context<'_>,
        namespaces: Vec<String>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, TagSummary>> {
        let window = paging::Window::new(first, after, 50, 200)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        access::request_user(ctx)?;
        let resumed = window.after.is_some();
        let page = storage
            .list_tags(&ListTagsQuery {
                namespaces,
                limit: window.first,
                cursor: window.after,
            })
            .await
            .map_err(gql_err)?;
        Ok(paging::from_item_page(page, resumed))
    }

    /// A single tag by id; null when it doesn't exist. Its `works`
    /// field lists the works carrying it (a person's filmography).
    async fn tag(&self, ctx: &Context<'_>, id: TagId) -> async_graphql::Result<Option<Tag>> {
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        access::request_user(ctx)?;
        storage.get_tag(id).await.map_err(gql_err)
    }

    /// Every edition (cut/version) of a work.
    async fn editions(
        &self,
        ctx: &Context<'_>,
        work_id: WorkId,
    ) -> async_graphql::Result<Vec<Edition>> {
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let request_user = access::request_user(ctx)?;
        if !access::can_work(storage, request_user, work_id).await? {
            return Ok(Vec::new());
        }
        storage.editions_for_work(work_id).await.map_err(gql_err)
    }

    /// Every physical file backing an edition, in part order (multi-part
    /// media has more than one). Files of one part are versions of it: the
    /// same cut, encoded more than one way. With `bestFor`, each part's
    /// versions come best for that client first (see `VersionRank`), under
    /// the caller's quality ceiling, so its first file is the one to play.
    async fn media_files(
        &self,
        ctx: &Context<'_>,
        edition_id: EditionId,
        best_for: Option<ClientCapabilities>,
    ) -> async_graphql::Result<Vec<MediaFile>> {
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let request_user = access::request_user(ctx)?;
        if !access::can_edition(storage, request_user, edition_id).await? {
            return Ok(Vec::new());
        }
        let mut files = storage
            .media_files_for_edition(edition_id)
            .await
            .map_err(gql_err)?;
        if let Some(mut caps) = best_for {
            crate::playback_preferences::playback_preferences(storage, request_user.user_id)
                .await
                .limit(&mut caps);
            files.sort_by_cached_key(|file| {
                let probe = ProbeReport::deserialize(&file.probe.0).unwrap_or_default();
                (
                    file.part_index,
                    version_rank(&probe, &caps, file.size_bytes),
                )
            });
        }
        Ok(files)
    }

    /// The effective image of each kind attached to a work/edition/tag
    /// target, under the owning library's artwork preference. Each
    /// image's `url` is the serving route; append `&w=`/`&h=` to resize.
    async fn images(
        &self,
        ctx: &Context<'_>,
        target_kind: ImageTargetKind,
        target_id: ID,
    ) -> async_graphql::Result<Vec<Image>> {
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let request_user = access::request_user(ctx)?;
        let uuid: uuid::Uuid = parse_id(&target_id)?;
        let target = match target_kind {
            ImageTargetKind::Work => {
                let id = WorkId::from_uuid(uuid);
                if !access::can_work(storage, request_user, id).await? {
                    return Ok(Vec::new());
                }
                ImageTarget::Work(id)
            }
            ImageTargetKind::Edition => {
                let id = EditionId::from_uuid(uuid);
                if !access::can_edition(storage, request_user, id).await? {
                    return Ok(Vec::new());
                }
                ImageTarget::Edition(id)
            }
            ImageTargetKind::Tag => ImageTarget::Tag(TagId::from_uuid(uuid)),
        };
        let order = target
            .source_order(storage.as_ref())
            .await
            .map_err(gql_err)?;
        storage.list_images(target, order).await.map_err(gql_err)
    }
}

/// The deepest folder both paths sit in, without a trailing separator.
fn shared_folder(first: &str, last: &str) -> Option<String> {
    let shared = first
        .char_indices()
        .zip(last.chars())
        .find(|((_, a), b)| a != b)
        .map_or(first.len().min(last.len()), |((at, _), _)| at);
    let (parent, _) = split_folder(&first[..shared])?;
    Some(parent.to_string())
}

/// A path's folder and last name. A root (`/`, `C:\`) keeps its separator.
fn split_folder(path: &str) -> Option<(&str, &str)> {
    let cut = path.rfind(['/', '\\'])?;
    let root = cut == 0 || path[..cut].ends_with(':');
    Some((&path[..if root { cut + 1 } else { cut }], &path[cut + 1..]))
}

#[cfg(test)]
mod folder_tests {
    use super::shared_folder;

    #[test]
    fn shared_folder_stops_at_a_whole_folder() {
        for (first, last, folder) in [
            (
                "/tv/Andor/S01/e1.mkv",
                "/tv/Andor/S02/e1.mkv",
                Some("/tv/Andor"),
            ),
            ("/tv/Andor/e1.mkv", "/tv/Andor/e2.mkv", Some("/tv/Andor")),
            (
                "/films/Heat (1995).mkv",
                "/films/Heat (1995).mkv",
                Some("/films"),
            ),
            ("/a.mkv", "/b.mkv", Some("/")),
            (
                r"C:\TV\Andor\e1.mkv",
                r"C:\TV\Andor\e2.mkv",
                Some(r"C:\TV\Andor"),
            ),
            (r"C:\e1.mkv", r"C:\e2.mkv", Some(r"C:\")),
            (r"C:\e1.mkv", r"D:\e1.mkv", None),
            ("/tv/Café/é1.mkv", "/tv/Café/é2.mkv", Some("/tv/Café")),
        ] {
            assert_eq!(
                shared_folder(first, last).as_deref(),
                folder,
                "{first} … {last}"
            );
        }
    }
}
