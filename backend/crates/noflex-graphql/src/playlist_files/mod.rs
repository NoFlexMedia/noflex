// SPDX-License-Identifier: AGPL-3.0-only
//
// Playlist files: an `.m3u`/`.m3u8` from another player imported as a new
// playlist, and a playlist exported as one. Exported paths are relative to
// the library's root, never the server's absolute paths or stream URLs: the
// file plays in another player saved at that root, and imports back here.

mod m3u;

use std::{collections::HashMap, sync::Arc};

use async_graphql::{Context, Object, SimpleObject};
use base64::Engine as _;
use noflex_core::{EditionId, LibraryId, PlayTarget, PlaylistId, WorkId};
use noflex_storage::{
    Storage,
    domain::{Playlist, Work},
    playlists::TrackFile,
    query::PageCursor,
};
use time::OffsetDateTime;

use self::m3u::{M3u, Matcher};
use crate::{
    access,
    collections::{Need, authed_playlist_for},
    error::gql_err,
    users::authed_principal,
};

/// The largest playlist file read: tens of thousands of entries.
const MAX_FILE_BYTES: usize = 4 << 20;
/// Most entries a playlist file is read or written with.
const MAX_ENTRIES: usize = 20_000;
/// Most unmatched entries an import names back.
const MAX_MISSES_SHOWN: usize = 500;
/// Entries read from storage per page while exporting.
const EXPORT_PAGE: u32 = 500;

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

/// What importing a playlist file made of it.
#[derive(SimpleObject)]
pub struct PlaylistImport {
    /// The new playlist, holding the matched tracks in the file's order;
    /// null when none matched, and nothing was made.
    playlist: Option<Playlist>,
    /// Entries matched to a track.
    matched: u32,
    /// Entries matched to nothing.
    unmatched: u32,
    /// The first 500 unmatched entries' lines, as the file wrote them.
    unmatched_entries: Vec<String>,
}

/// Every library's roots, for paths relative to them.
async fn library_roots(
    storage: &dyn Storage,
) -> async_graphql::Result<Vec<(LibraryId, Vec<String>)>> {
    Ok(storage
        .list_libraries()
        .await
        .map_err(gql_err)?
        .into_iter()
        .map(|library| (library.id, library.paths))
        .collect())
}

#[derive(Default)]
pub struct PlaylistFilesQuery;

#[Object]
impl PlaylistFilesQuery {
    /// The playlist as an M3U8 file: `#EXTM3U`, `#PLAYLIST:` with its
    /// title, then for each track `#EXTINF:<seconds>,<artist> - <title>`
    /// and its file's path relative to its library's root, with forward
    /// slashes. Saved at that root, another player reading the same disks
    /// plays it; it imports back with `importPlaylist` from anywhere.
    /// Entries that aren't tracks (an album, a film) are left out, as are
    /// tracks past the first 20,000. Anyone it's shared with may export it.
    #[graphql(name = "playlistM3u")]
    async fn playlist_m3u(
        &self,
        ctx: &Context<'_>,
        id: PlaylistId,
    ) -> async_graphql::Result<String> {
        let storage = storage(ctx)?;
        let (playlist, _) = authed_playlist_for(ctx, storage, id, Need::Listen).await?;
        let user = access::request_user(ctx)?;
        let tracks = playlist_tracks(storage.as_ref(), &playlist, user).await?;
        let files = storage
            .track_files(user.user_id, Some(&tracks))
            .await
            .map_err(gql_err)?;
        // Each track's first part, of whichever edition lists first.
        let mut first: HashMap<WorkId, &TrackFile> = HashMap::new();
        for file in &files {
            first
                .entry(file.track)
                .and_modify(|kept| {
                    if file.part < kept.part {
                        *kept = file;
                    }
                })
                .or_insert(file);
        }
        let ordered: Vec<&TrackFile> = tracks
            .iter()
            .filter_map(|t| first.get(t).copied())
            .collect();
        Ok(m3u::write(
            &playlist.title,
            &ordered,
            &library_roots(storage.as_ref()).await?,
        ))
    }
}

/// The works `playlist` lists for `user`, in order, editions as their works.
async fn playlist_tracks(
    storage: &dyn Storage,
    playlist: &Playlist,
    user: noflex_storage::RequestUser,
) -> async_graphql::Result<Vec<WorkId>> {
    let mut works = Vec::new();
    let mut cursor: Option<PageCursor> = None;
    if let Some(smart) = &playlist.smart {
        loop {
            let page = playlist
                .smart_tracks(storage, user, smart, EXPORT_PAGE, cursor.take())
                .await?;
            works.extend(page.items.iter().map(|w: &Work| w.id));
            if !page.has_next || works.len() >= MAX_ENTRIES || page.end_cursor.is_none() {
                break;
            }
            cursor = page.end_cursor;
        }
    } else {
        let mut targets = Vec::new();
        loop {
            let page = storage
                .playlist_items(playlist.id, user, EXPORT_PAGE, cursor.take())
                .await
                .map_err(gql_err)?;
            targets.extend(page.items);
            if !page.has_next || targets.len() >= MAX_ENTRIES || page.end_cursor.is_none() {
                break;
            }
            cursor = page.end_cursor;
        }
        let editions: Vec<EditionId> = targets
            .iter()
            .filter_map(|t| match t {
                PlayTarget::Edition(id) => Some(*id),
                PlayTarget::Work(_) => None,
            })
            .collect();
        let editions: HashMap<EditionId, WorkId> = storage
            .get_editions(&editions)
            .await
            .map_err(gql_err)?
            .into_iter()
            .map(|e| (e.id, e.work_id))
            .collect();
        works = targets
            .iter()
            .filter_map(|t| match t {
                PlayTarget::Work(id) => Some(*id),
                PlayTarget::Edition(id) => editions.get(id).copied(),
            })
            .collect();
    }
    works.truncate(MAX_ENTRIES);
    Ok(works)
}

#[derive(Default)]
pub struct PlaylistFilesMutation;

#[Object]
impl PlaylistFilesMutation {
    /// Make a playlist of the caller's from an `.m3u` or `.m3u8` file
    /// (base64, at most 4 MiB, 20,000 entries), UTF-8 or Latin-1. Each
    /// entry is matched to a track the caller can see by its path, relative
    /// to any library's root (absolute, relative, Windows separators,
    /// `file://` and percent-encoded paths all do; case is ignored where
    /// nothing matches exactly), then by its `#EXTINF` artist, title and
    /// length. Named `title`, else the file's `#PLAYLIST:`, else "Imported
    /// playlist".
    async fn import_playlist(
        &self,
        ctx: &Context<'_>,
        file: String,
        title: Option<String>,
    ) -> async_graphql::Result<PlaylistImport> {
        let principal = authed_principal(ctx)?;
        let storage = storage(ctx)?;
        if file.len() > MAX_FILE_BYTES / 3 * 4 + 4 {
            return Err(async_graphql::Error::new("that playlist file is too large"));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(file.trim())
            .map_err(|_| async_graphql::Error::new("that isn't a playlist file"))?;
        let parsed = M3u::parse(&bytes);
        if parsed.entries.is_empty() {
            return Err(async_graphql::Error::new(
                "that playlist file lists nothing",
            ));
        }
        if parsed.entries.len() > MAX_ENTRIES {
            return Err(async_graphql::Error::new(format!(
                "a playlist file can list at most {MAX_ENTRIES} entries"
            )));
        }
        let files = storage
            .track_files(principal.user_id, None)
            .await
            .map_err(gql_err)?;
        let roots = library_roots(storage.as_ref()).await?;
        let matcher = Matcher::new(&files, &roots);
        let mut tracks: Vec<PlayTarget> = Vec::new();
        let mut listed = std::collections::HashSet::new();
        let mut matched = 0u32;
        let mut misses = Vec::new();
        for entry in &parsed.entries {
            match matcher.find(entry) {
                Some(track) => {
                    matched += 1;
                    // A playlist lists a track once.
                    if listed.insert(track) {
                        tracks.push(PlayTarget::Work(track));
                    }
                }
                None => misses.push(entry.line.clone()),
            }
        }
        let unmatched = misses.len() as u32;
        misses.truncate(MAX_MISSES_SHOWN);
        if tracks.is_empty() {
            return Ok(PlaylistImport {
                playlist: None,
                matched,
                unmatched,
                unmatched_entries: misses,
            });
        }
        let title = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .or(parsed.title)
            .unwrap_or_else(|| "Imported playlist".to_string());
        let now = OffsetDateTime::now_utc();
        let playlist = Playlist {
            id: PlaylistId::new(),
            owner_id: principal.user_id,
            title,
            overview: None,
            created_at: now,
            updated_at: now,
            smart: None,
            version: 0,
        };
        storage.create_playlist(&playlist).await.map_err(gql_err)?;
        storage
            .set_playlist_items(playlist.id, &tracks, None, None)
            .await
            .map_err(gql_err)?;
        let playlist = storage
            .get_playlist(playlist.id)
            .await
            .map_err(gql_err)?
            .unwrap_or(playlist);
        Ok(PlaylistImport {
            playlist: Some(playlist),
            matched,
            unmatched,
            unmatched_entries: misses,
        })
    }
}
