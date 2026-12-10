// SPDX-License-Identifier: AGPL-3.0-only
//
// Hand edits to what a music library's tags say: an album's release type,
// label, catalogue number and artist, and who performs a track. Each edit
// locks its field, so a rescan keeps it (`noflex-scanner`'s music planning
// reads the locks) and a metadata refresh never overwrites it.

use std::sync::Arc;

use async_graphql::{Context, InputObject, Object};
use noflex_core::{LibraryId, MetadataStatus, WorkField, WorkId, WorkKind, text::slugify};
use noflex_storage::{
    Storage,
    domain::Work,
    music::{AlbumType, CreditRole, MusicTrack, TrackArtist},
    query::{ListWorksQuery, MatchMode, WorkFacet, WorkRule, WorkRules},
    store::atomic,
};
use time::OffsetDateTime;

use crate::{error::gql_err, metadata::notify_metadata_changed};

/// Edits to a music album's release. A field left null keeps its value; an
/// empty label or catalogue number clears it.
#[derive(InputObject)]
pub struct MusicAlbumFieldsInput {
    pub album_type: Option<AlbumType>,
    pub label: Option<String>,
    pub catalog_number: Option<String>,
    /// Who the album is by, as credited. The album moves under the artist
    /// of that name in its library, made if there's none.
    pub album_artist: Option<String>,
}

/// One performer of a track, by name: the artist of that name in the
/// track's library, made if there's none.
#[derive(InputObject)]
pub struct TrackArtistInput {
    pub name: String,
    #[graphql(default)]
    pub role: CreditRole,
}

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

async fn work_of(
    storage: &Arc<dyn Storage>,
    id: WorkId,
    kind: WorkKind,
) -> async_graphql::Result<Work> {
    storage
        .get_work(id)
        .await
        .map_err(gql_err)?
        .filter(|work| work.kind == kind)
        .ok_or_else(|| {
            async_graphql::Error::new(match kind {
                WorkKind::Album => "album not found",
                _ => "track not found",
            })
        })
}

/// A credit's name, trimmed; `None` when nothing's left.
fn name_of(text: &str) -> Option<String> {
    let name = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}

/// The artist named `name` in `library`: the one the scanner filed under
/// that name, else one of that name, else a new one filed as the scanner
/// would.
async fn artist_named(
    storage: &Arc<dyn Storage>,
    library: LibraryId,
    name: &str,
) -> async_graphql::Result<Work> {
    let key = noflex_scanner::music_artist_key(library, name);
    if let Some(artist) = storage.work_by_scan_key(&key).await.map_err(gql_err)? {
        return Ok(artist);
    }
    let named = storage
        .list_works(&ListWorksQuery {
            library: Some(library),
            kinds: vec![WorkKind::Artist],
            rules: Some(WorkRules {
                mode: MatchMode::All,
                rules: vec![WorkRule {
                    facet: WorkFacet::Title,
                    values: vec![name.to_string()],
                    mode: MatchMode::Any,
                }],
                groups: vec![],
            }),
            recursive: true,
            limit: 20,
            ..Default::default()
        })
        .await
        .map_err(gql_err)?
        .items;
    if let Some(artist) = named
        .into_iter()
        .find(|artist| artist.title.to_lowercase() == name.to_lowercase())
    {
        return Ok(artist);
    }
    let now = OffsetDateTime::now_utc();
    let artist = Work {
        id: WorkId::new(),
        kind: WorkKind::Artist,
        parent_id: None,
        library_id: library,
        title: name.to_string(),
        sort_title: slugify(name),
        year: None,
        release_date: None,
        overview: None,
        external_ids: Vec::new(),
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: MetadataStatus::Unconfirmed,
        tagline: None,
        original_title: None,
        community_rating: None,
        locked_fields: Vec::new(),
        metadata_provider: None,
        scan_key: Some(key),
        added_at: now,
        updated_at: now,
    };
    storage.upsert_work(&artist).await.map_err(gql_err)?;
    Ok(artist)
}

/// "Daft Punk feat. Pharrell Williams": the main performers, then those
/// featured.
fn credit_line(credits: &[(String, CreditRole)]) -> String {
    let named = |role| {
        credits
            .iter()
            .filter(|(_, r)| *r == role)
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
    };
    let join = |names: Vec<&str>| match names.as_slice() {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} & {last}", rest.join(", ")),
    };
    let (main, featured) = (named(CreditRole::Main), named(CreditRole::Featured));
    match (main.is_empty(), featured.is_empty()) {
        (_, true) => join(main),
        (true, false) => join(featured),
        (false, false) => format!("{} feat. {}", join(main), join(featured)),
    }
}

fn lock(work: &mut Work, fields: impl IntoIterator<Item = WorkField>) {
    work.locked_fields.extend(fields);
    work.locked_fields.sort();
    work.locked_fields.dedup();
    work.metadata_status = MetadataStatus::UserEdited;
    work.updated_at = OffsetDateTime::now_utc();
}

#[derive(Default)]
pub struct MusicMetadataMutation;

#[Object]
impl MusicMetadataMutation {
    /// Edit a music album's release type, label, catalogue number or artist.
    /// Each field given is written and locked, so rescans and metadata
    /// refreshes keep it until it's unlocked (`setWorkFieldLock`). A new
    /// artist takes the album under them; the one it leaves goes if that
    /// left them with nothing. Admin only.
    async fn update_music_album(
        &self,
        ctx: &Context<'_>,
        work_id: WorkId,
        fields: MusicAlbumFieldsInput,
    ) -> async_graphql::Result<Work> {
        crate::access::require_admin(ctx)?;
        let storage = storage(ctx)?;
        let mut work = work_of(storage, work_id, WorkKind::Album).await?;
        let mut album = storage
            .music_albums(&[work_id])
            .await
            .map_err(gql_err)?
            .remove(&work_id)
            .unwrap_or_default();
        let mut edited = Vec::new();
        if let Some(album_type) = fields.album_type {
            album.album_type = album_type;
            // Stands as the tags' would: a provider's guess never replaces it.
            album.album_type_tagged = true;
            edited.push(WorkField::AlbumType);
        }
        if let Some(label) = fields.label {
            album.label = name_of(&label);
            edited.push(WorkField::Label);
        }
        if let Some(number) = fields.catalog_number {
            album.catalog_number = name_of(&number);
            edited.push(WorkField::CatalogNumber);
        }
        let mut left = None;
        if let Some(name) = fields.album_artist {
            let name = name_of(&name)
                .ok_or_else(|| async_graphql::Error::new("an album needs an artist"))?;
            let artist = artist_named(storage, work.library_id, &name).await?;
            left = work.parent_id.filter(|old| *old != artist.id);
            work.parent_id = Some(artist.id);
            album.artist_credit = name;
            edited.push(WorkField::AlbumArtist);
        }
        if edited.is_empty() {
            return Err(async_graphql::Error::new("no fields provided"));
        }
        lock(&mut work, edited);
        let (written, info) = (work.clone(), album);
        atomic(storage.as_ref(), |tx| {
            Box::pin(async move {
                tx.upsert_work(&written).await?;
                tx.set_music_album(written.id, &info).await?;
                if let Some(old) = left {
                    tx.prune_work(old).await?;
                }
                Ok(())
            })
        })
        .await
        .map_err(gql_err)?;
        notify_metadata_changed(ctx, &work);
        Ok(work)
    }

    /// Set who performs a music track, in credit order, and lock it, so
    /// rescans keep it until `ARTISTS` is unlocked. Its credit line is
    /// written from them ("A & B feat. C"). An artist it no longer credits
    /// goes if that left them with nothing. Admin only.
    async fn set_track_artists(
        &self,
        ctx: &Context<'_>,
        work_id: WorkId,
        artists: Vec<TrackArtistInput>,
    ) -> async_graphql::Result<Work> {
        crate::access::require_admin(ctx)?;
        let storage = storage(ctx)?;
        let mut work = work_of(storage, work_id, WorkKind::Track).await?;
        let mut named: Vec<(String, CreditRole)> = Vec::new();
        for artist in artists {
            if let Some(name) = name_of(&artist.name)
                && !named.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name))
            {
                named.push((name, artist.role));
            }
        }
        if named.is_empty() {
            return Err(async_graphql::Error::new("a track needs an artist"));
        }
        let mut credits = Vec::with_capacity(named.len());
        for (name, role) in &named {
            let artist = artist_named(storage, work.library_id, name).await?;
            credits.push(TrackArtist {
                artist: artist.id,
                role: *role,
            });
        }
        let row = MusicTrack {
            artist_credit: credit_line(&named),
            ..storage
                .music_tracks(&[work_id])
                .await
                .map_err(gql_err)?
                .remove(&work_id)
                .unwrap_or(MusicTrack {
                    work_id,
                    ..Default::default()
                })
        };
        lock(&mut work, [WorkField::Artists]);
        let written = work.clone();
        atomic(storage.as_ref(), |tx| {
            Box::pin(async move {
                tx.upsert_work(&written).await?;
                tx.set_music_track(&row, &credits).await?;
                Ok(())
            })
        })
        .await
        .map_err(gql_err)?;
        notify_metadata_changed(ctx, &work);
        Ok(work)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_credit_line_reads_as_a_sleeve_does() {
        let main = |name: &str| (name.to_string(), CreditRole::Main);
        let featured = |name: &str| (name.to_string(), CreditRole::Featured);
        assert_eq!(credit_line(&[main("Daft Punk")]), "Daft Punk");
        assert_eq!(
            credit_line(&[main("Daft Punk"), featured("Pharrell Williams")]),
            "Daft Punk feat. Pharrell Williams"
        );
        assert_eq!(
            credit_line(&[main("A"), main("B"), main("C"), featured("D")]),
            "A, B & C feat. D"
        );
    }
}
