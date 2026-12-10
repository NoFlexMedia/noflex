// SPDX-License-Identifier: AGPL-3.0-only
//
// `host-music`: the music library as one listener sees it, for a plugin
// speaking a music app's protocol. The host only checks who's asking and
// what the plugin declared; the server's `MusicService` reads and writes the
// library through the same storage and services GraphQL uses, filtered for
// the listener.

use std::{future::Future, sync::Arc};

use async_trait::async_trait;
use noflex_core::{LibraryId, PlaylistId, UserId, WorkId};
use time::OffsetDateTime;
use wasmtime::component::{Accessor, HasSelf, Linker};

pub use crate::bindings::host_music::noflex::plugin::host_music as wit;
use crate::{
    PluginCtx, PluginId,
    bindings::host_music::noflex::plugin::types::PluginError,
    dispatch::{current_principal, has_capability},
};

/// What a [`MusicService`] call can fail with. Messages of
/// [`MusicError::BadInput`] reach the plugin; nothing else's does.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MusicError {
    /// The id names nothing the listener can see.
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    BadInput(String),
    /// The library can't answer now.
    #[error("unavailable")]
    Unavailable,
    /// Logged where it happened; the plugin hears only that it failed.
    #[error("internal error")]
    Internal,
    /// The listener may not do that: only an administrator may.
    #[error("only an administrator may do that")]
    Denied,
}

pub type MusicResult<T> = Result<T, MusicError>;

/// Whom a `host-music` call acts for, and which plugin asks.
#[derive(Debug, Clone)]
pub struct Listener {
    pub user: UserId,
    pub plugin: PluginId,
}

/// The server's music library behind `host-music`. Every method acts for
/// `listener` and reads only what they can see, administrators included;
/// counts and sizes are the WIT's, already clamped by the caller where the
/// WIT says "at most".
#[async_trait]
pub trait MusicService: Send + Sync {
    async fn folders(&self, listener: &Listener) -> MusicResult<Vec<wit::Folder>>;
    /// Whether a music library `listener` can see is being scanned, and how
    /// many tracks they can see.
    async fn scan_status(&self, listener: &Listener) -> MusicResult<wit::ScanState>;
    /// Scan every music library, for an administrator; anyone else is
    /// [`MusicError::Denied`].
    async fn start_scan(&self, listener: &Listener) -> MusicResult<wit::ScanState>;
    async fn artists(
        &self,
        listener: &Listener,
        folder: Option<LibraryId>,
    ) -> MusicResult<Vec<wit::Artist>>;
    async fn artist(&self, listener: &Listener, id: WorkId) -> MusicResult<wit::ArtistDetail>;
    async fn album(&self, listener: &Listener, id: WorkId) -> MusicResult<wit::AlbumDetail>;
    async fn track(&self, listener: &Listener, id: WorkId) -> MusicResult<wit::Track>;
    async fn albums(&self, listener: &Listener, query: AlbumQuery) -> MusicResult<Vec<wit::Album>>;
    async fn search(
        &self,
        listener: &Listener,
        query: SearchQuery,
    ) -> MusicResult<wit::SearchResult>;
    async fn genres(&self, listener: &Listener) -> MusicResult<Vec<wit::Genre>>;
    async fn random_tracks(
        &self,
        listener: &Listener,
        query: RandomQuery,
    ) -> MusicResult<Vec<wit::Track>>;
    async fn tracks_by_genre(
        &self,
        listener: &Listener,
        genre: String,
        count: u32,
        offset: u32,
        folder: Option<LibraryId>,
    ) -> MusicResult<Vec<wit::Track>>;
    async fn starred(
        &self,
        listener: &Listener,
        folder: Option<LibraryId>,
    ) -> MusicResult<wit::Starred>;
    async fn similar_tracks(
        &self,
        listener: &Listener,
        id: WorkId,
        count: u32,
    ) -> MusicResult<Vec<wit::Track>>;
    async fn top_tracks(
        &self,
        listener: &Listener,
        artist: String,
        count: u32,
    ) -> MusicResult<Vec<wit::Track>>;
    async fn artist_info(
        &self,
        listener: &Listener,
        id: WorkId,
        similar: u32,
    ) -> MusicResult<wit::ArtistInfo>;
    async fn album_info(&self, listener: &Listener, id: WorkId) -> MusicResult<wit::AlbumInfo>;
    async fn lyrics(&self, listener: &Listener, track: WorkId) -> MusicResult<Option<wit::Lyrics>>;
    async fn playing_now(&self, listener: &Listener) -> MusicResult<Vec<wit::NowPlaying>>;
    async fn playlists(&self, listener: &Listener) -> MusicResult<Vec<wit::Playlist>>;
    async fn playlist(
        &self,
        listener: &Listener,
        id: PlaylistId,
    ) -> MusicResult<wit::PlaylistDetail>;
    async fn star(&self, listener: &Listener, ids: Vec<WorkId>, starred: bool) -> MusicResult<()>;
    /// `rating` is 0 (clear) to 5 stars.
    async fn set_rating(&self, listener: &Listener, id: WorkId, rating: u8) -> MusicResult<()>;
    async fn scrobble(
        &self,
        listener: &Listener,
        id: WorkId,
        at: Option<OffsetDateTime>,
        submission: bool,
        player: String,
    ) -> MusicResult<()>;
    async fn create_playlist(
        &self,
        listener: &Listener,
        name: String,
        tracks: Vec<WorkId>,
    ) -> MusicResult<wit::PlaylistDetail>;
    async fn update_playlist(
        &self,
        listener: &Listener,
        id: PlaylistId,
        change: PlaylistChange,
    ) -> MusicResult<()>;
    async fn delete_playlist(&self, listener: &Listener, id: PlaylistId) -> MusicResult<()>;
    async fn play_queue(&self, listener: &Listener) -> MusicResult<Option<wit::SavedQueue>>;
    async fn save_play_queue(&self, listener: &Listener, queue: QueueSave) -> MusicResult<()>;
}

/// `albums`' query with its ids parsed and its size clamped.
#[derive(Debug, Clone)]
pub struct AlbumQuery {
    pub order: wit::AlbumOrder,
    pub size: u32,
    pub offset: u32,
    pub from_year: Option<i32>,
    pub to_year: Option<i32>,
    pub genre: Option<String>,
    pub folder: Option<LibraryId>,
}

/// `search`'s query with its folder parsed and its counts clamped.
#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub text: String,
    pub artist_count: u32,
    pub artist_offset: u32,
    pub album_count: u32,
    pub album_offset: u32,
    pub track_count: u32,
    pub track_offset: u32,
    pub folder: Option<LibraryId>,
}

/// `random-tracks`' arguments, the size clamped.
#[derive(Debug, Clone)]
pub struct RandomQuery {
    pub size: u32,
    pub genre: Option<String>,
    pub from_year: Option<i32>,
    pub to_year: Option<i32>,
    pub folder: Option<LibraryId>,
}

/// `update-playlist`'s change with its ids parsed.
#[derive(Debug, Clone, Default)]
pub struct PlaylistChange {
    pub name: Option<String>,
    pub comment: Option<String>,
    pub remove_indexes: Vec<u32>,
    pub add: Vec<WorkId>,
    pub replace: Option<Vec<WorkId>>,
}

/// `save-play-queue`'s arguments with their ids parsed.
#[derive(Debug, Clone)]
pub struct QueueSave {
    pub tracks: Vec<WorkId>,
    pub current: Option<WorkId>,
    pub position_ms: i64,
    pub player: String,
}

/// The most of anything one call lists or takes.
pub const MAX_PAGE: u32 = 500;
/// The most tracks a saved queue holds.
pub const MAX_QUEUE: usize = 1000;
/// The most similar artists `artist-info` lists.
const MAX_SIMILAR_ARTISTS: u32 = 100;
/// Longest name, comment or player a call takes, in bytes.
const MAX_TEXT_BYTES: usize = 1024;

/// One generation's access to the server's music service.
#[derive(Clone)]
pub(crate) struct MusicAccess {
    service: Arc<dyn MusicService>,
    live: crate::activation::Activation,
}

impl MusicAccess {
    pub(crate) fn new(service: Arc<dyn MusicService>, live: crate::activation::Activation) -> Self {
        Self { service, live }
    }
}

pub(crate) fn add_to_linker(linker: &mut Linker<PluginCtx>) -> wasmtime::Result<()> {
    wit::add_to_linker::<_, HasSelf<PluginCtx>>(linker, |ctx| ctx)
}

/// What every import reads from the store before its first `.await`.
struct Call {
    plugin: PluginId,
    user: Option<UserId>,
    capabilities: Vec<String>,
    serving_others: bool,
    music: Option<MusicAccess>,
}

impl Call {
    fn read(accessor: &Accessor<PluginCtx, HasSelf<PluginCtx>>) -> Self {
        accessor.with(|mut access| {
            let user = current_principal(&mut access);
            let ctx = access.get();
            Self {
                plugin: ctx.plugin_id.clone(),
                user,
                capabilities: ctx.declared_capabilities.clone(),
                serving_others: ctx.calls.serving_others(),
                music: ctx.music.clone(),
            }
        })
    }

    fn authorize(&self, write: bool) -> Result<(Listener, MusicAccess), PluginError> {
        let capability = if write { "music.write" } else { "music.read" };
        if !has_capability(&self.capabilities, capability) {
            return Err(PluginError::CapabilityDenied(format!(
                "host-music requires the `{capability}` capability"
            )));
        }
        // Another plugin's request or an analysis step acts for no listener.
        if self.serving_others {
            return Err(PluginError::CapabilityDenied(
                "host-music can't run in a provider operation or analysis".into(),
            ));
        }
        let user = self.user.ok_or_else(|| {
            PluginError::Unavailable("host-music acts only in a call bound to a user".into())
        })?;
        let music = self
            .music
            .clone()
            .filter(|music| music.live.is_live())
            .ok_or_else(|| PluginError::Unavailable("no music library on this host".into()))?;
        Ok((
            Listener {
                user,
                plugin: self.plugin.clone(),
            },
            music,
        ))
    }
}

/// Run `op` for the call's listener, unless the generation is retired
/// first, and audit it.
async fn run<T, F, Fut>(
    accessor: &Accessor<PluginCtx, HasSelf<PluginCtx>>,
    op: &'static str,
    write: bool,
    f: F,
) -> wasmtime::Result<Result<T, PluginError>>
where
    F: FnOnce(Arc<dyn MusicService>, Listener) -> Fut,
    Fut: Future<Output = Result<T, PluginError>>,
{
    let call = Call::read(accessor);
    let result = match call.authorize(write) {
        Ok((listener, music)) => {
            let mut live = music.live.subscribe();
            tokio::select! {
                biased;
                _ = live.wait_for(|live| !*live) => {
                    Err(PluginError::Unavailable("the plugin was unloaded".into()))
                }
                result = f(music.service.clone(), listener) => result,
            }
        }
        Err(error) => Err(error),
    };
    tracing::info!(
        target: crate::audit::TARGET,
        event = "music",
        plugin = %call.plugin,
        user = ?call.user,
        op,
        write,
        ok = result.is_ok(),
    );
    Ok(result)
}

impl From<MusicError> for PluginError {
    fn from(error: MusicError) -> Self {
        match error {
            MusicError::NotFound => PluginError::NotFound,
            MusicError::BadInput(reason) => PluginError::BadInput(reason),
            MusicError::Unavailable => PluginError::Unavailable("music unavailable".into()),
            MusicError::Internal => PluginError::Internal("internal error".into()),
            MusicError::Denied => {
                PluginError::CapabilityDenied("only an administrator may do that".into())
            }
        }
    }
}

fn parse_uuid(id: &str, what: &str) -> Result<uuid::Uuid, PluginError> {
    id.parse::<uuid::Uuid>()
        .map_err(|_| PluginError::BadInput(format!("invalid {what} id `{id}`")))
}

fn work(id: &str) -> Result<WorkId, PluginError> {
    parse_uuid(id, "work").map(WorkId::from_uuid)
}

fn works(ids: &[String]) -> Result<Vec<WorkId>, PluginError> {
    ids.iter().map(|id| work(id)).collect()
}

fn folder(id: Option<&str>) -> Result<Option<LibraryId>, PluginError> {
    id.map(|id| parse_uuid(id, "folder").map(LibraryId::from_uuid))
        .transpose()
}

fn playlist(id: &str) -> Result<PlaylistId, PluginError> {
    parse_uuid(id, "playlist").map(PlaylistId::from_uuid)
}

fn text(value: String, what: &str) -> Result<String, PluginError> {
    if value.len() > MAX_TEXT_BYTES {
        return Err(PluginError::BadInput(format!("{what} is too long")));
    }
    Ok(value)
}

fn too_many(count: usize, most: usize, what: &str) -> Result<(), PluginError> {
    if count > most {
        return Err(PluginError::BadInput(format!(
            "{count} {what} in one call; at most {most}"
        )));
    }
    Ok(())
}

/// The listener's own time for a play, never ahead of now.
fn when(at: Option<i64>) -> Result<Option<OffsetDateTime>, PluginError> {
    at.map(|ms| {
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
            .map(|at| at.min(OffsetDateTime::now_utc()))
            .map_err(|_| PluginError::BadInput(format!("timestamp {ms} is out of range")))
    })
    .transpose()
}

impl wit::Host for PluginCtx {}

/// Each import parses its arguments, then asks the service.
macro_rules! service {
    ($accessor:expr, $op:literal, $write:expr, |$service:ident, $listener:ident| $body:expr) => {
        run($accessor, $op, $write, |$service, $listener| async move {
            $body.await.map_err(PluginError::from)
        })
        .await
    };
}

impl wit::HostWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn folders(
        accessor: &Accessor<PluginCtx, Self>,
    ) -> wasmtime::Result<Result<Vec<wit::Folder>, PluginError>> {
        service!(accessor, "folders", false, |s, l| s.folders(&l))
    }

    async fn scan_status(
        accessor: &Accessor<PluginCtx, Self>,
    ) -> wasmtime::Result<Result<wit::ScanState, PluginError>> {
        service!(accessor, "scan-status", false, |s, l| s.scan_status(&l))
    }

    async fn start_scan(
        accessor: &Accessor<PluginCtx, Self>,
    ) -> wasmtime::Result<Result<wit::ScanState, PluginError>> {
        service!(accessor, "start-scan", true, |s, l| s.start_scan(&l))
    }

    async fn artists(
        accessor: &Accessor<PluginCtx, Self>,
        folder_id: Option<String>,
    ) -> wasmtime::Result<Result<Vec<wit::Artist>, PluginError>> {
        let folder_id = match folder(folder_id.as_deref()) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "artists", false, |s, l| s.artists(&l, folder_id))
    }

    async fn get_artist(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
    ) -> wasmtime::Result<Result<wit::ArtistDetail, PluginError>> {
        let id = match work(&id) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "get-artist", false, |s, l| s.artist(&l, id))
    }

    async fn get_album(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
    ) -> wasmtime::Result<Result<wit::AlbumDetail, PluginError>> {
        let id = match work(&id) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "get-album", false, |s, l| s.album(&l, id))
    }

    async fn get_track(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
    ) -> wasmtime::Result<Result<wit::Track, PluginError>> {
        let id = match work(&id) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "get-track", false, |s, l| s.track(&l, id))
    }

    async fn albums(
        accessor: &Accessor<PluginCtx, Self>,
        query: wit::AlbumQuery,
    ) -> wasmtime::Result<Result<Vec<wit::Album>, PluginError>> {
        let query = match folder(query.folder.as_deref()) {
            Ok(folder) => AlbumQuery {
                order: query.order,
                size: query.size.min(MAX_PAGE),
                offset: query.offset,
                from_year: query.from_year,
                to_year: query.to_year,
                genre: query.genre,
                folder,
            },
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "albums", false, |s, l| s.albums(&l, query))
    }

    async fn search(
        accessor: &Accessor<PluginCtx, Self>,
        query: wit::SearchQuery,
    ) -> wasmtime::Result<Result<wit::SearchResult, PluginError>> {
        let query = match folder(query.folder.as_deref()) {
            Ok(folder) => SearchQuery {
                text: query.text,
                artist_count: query.artist_count.min(MAX_PAGE),
                artist_offset: query.artist_offset,
                album_count: query.album_count.min(MAX_PAGE),
                album_offset: query.album_offset,
                track_count: query.track_count.min(MAX_PAGE),
                track_offset: query.track_offset,
                folder,
            },
            Err(e) => return Ok(Err(e)),
        };
        if let Err(e) = text(query.text.clone(), "a search") {
            return Ok(Err(e));
        }
        service!(accessor, "search", false, |s, l| s.search(&l, query))
    }

    async fn genres(
        accessor: &Accessor<PluginCtx, Self>,
    ) -> wasmtime::Result<Result<Vec<wit::Genre>, PluginError>> {
        service!(accessor, "genres", false, |s, l| s.genres(&l))
    }

    async fn random_tracks(
        accessor: &Accessor<PluginCtx, Self>,
        size: u32,
        genre: Option<String>,
        from_year: Option<i32>,
        to_year: Option<i32>,
        folder_id: Option<String>,
    ) -> wasmtime::Result<Result<Vec<wit::Track>, PluginError>> {
        let query = match folder(folder_id.as_deref()) {
            Ok(folder) => RandomQuery {
                size: size.min(MAX_PAGE),
                genre,
                from_year,
                to_year,
                folder,
            },
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "random-tracks", false, |s, l| s
            .random_tracks(&l, query))
    }

    async fn tracks_by_genre(
        accessor: &Accessor<PluginCtx, Self>,
        genre: String,
        count: u32,
        offset: u32,
        folder_id: Option<String>,
    ) -> wasmtime::Result<Result<Vec<wit::Track>, PluginError>> {
        let folder_id = match folder(folder_id.as_deref()) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        let count = count.min(MAX_PAGE);
        service!(accessor, "tracks-by-genre", false, |s, l| s
            .tracks_by_genre(&l, genre, count, offset, folder_id))
    }

    async fn get_starred(
        accessor: &Accessor<PluginCtx, Self>,
        folder_id: Option<String>,
    ) -> wasmtime::Result<Result<wit::Starred, PluginError>> {
        let folder_id = match folder(folder_id.as_deref()) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "get-starred", false, |s, l| s
            .starred(&l, folder_id))
    }

    async fn similar_tracks(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
        count: u32,
    ) -> wasmtime::Result<Result<Vec<wit::Track>, PluginError>> {
        let id = match work(&id) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        let count = count.min(MAX_PAGE);
        service!(accessor, "similar-tracks", false, |s, l| s
            .similar_tracks(&l, id, count))
    }

    async fn top_tracks(
        accessor: &Accessor<PluginCtx, Self>,
        artist: String,
        count: u32,
    ) -> wasmtime::Result<Result<Vec<wit::Track>, PluginError>> {
        let artist = match text(artist, "an artist's name") {
            Ok(artist) => artist,
            Err(e) => return Ok(Err(e)),
        };
        let count = count.min(MAX_PAGE);
        service!(accessor, "top-tracks", false, |s, l| s
            .top_tracks(&l, artist, count))
    }

    async fn get_artist_info(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
        similar_count: u32,
    ) -> wasmtime::Result<Result<wit::ArtistInfo, PluginError>> {
        let id = match work(&id) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        let similar = similar_count.min(MAX_SIMILAR_ARTISTS);
        service!(accessor, "get-artist-info", false, |s, l| s
            .artist_info(&l, id, similar))
    }

    async fn get_album_info(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
    ) -> wasmtime::Result<Result<wit::AlbumInfo, PluginError>> {
        let id = match work(&id) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "get-album-info", false, |s, l| s
            .album_info(&l, id))
    }

    async fn get_lyrics(
        accessor: &Accessor<PluginCtx, Self>,
        track: String,
    ) -> wasmtime::Result<Result<Option<wit::Lyrics>, PluginError>> {
        let id = match work(&track) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "get-lyrics", false, |s, l| s.lyrics(&l, id))
    }

    async fn playing_now(
        accessor: &Accessor<PluginCtx, Self>,
    ) -> wasmtime::Result<Result<Vec<wit::NowPlaying>, PluginError>> {
        service!(accessor, "playing-now", false, |s, l| s.playing_now(&l))
    }

    async fn playlists(
        accessor: &Accessor<PluginCtx, Self>,
    ) -> wasmtime::Result<Result<Vec<wit::Playlist>, PluginError>> {
        service!(accessor, "playlists", false, |s, l| s.playlists(&l))
    }

    async fn get_playlist(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
    ) -> wasmtime::Result<Result<wit::PlaylistDetail, PluginError>> {
        let id = match playlist(&id) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "get-playlist", false, |s, l| s.playlist(&l, id))
    }

    async fn star(
        accessor: &Accessor<PluginCtx, Self>,
        ids: Vec<String>,
        starred: bool,
    ) -> wasmtime::Result<Result<(), PluginError>> {
        let ids = match too_many(ids.len(), MAX_PAGE as usize, "ids").and_then(|()| works(&ids)) {
            Ok(ids) => ids,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "star", true, |s, l| s.star(&l, ids, starred))
    }

    async fn set_rating(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
        rating: u8,
    ) -> wasmtime::Result<Result<(), PluginError>> {
        let id = match work(&id) {
            Ok(id) if rating <= 5 => id,
            Ok(_) => {
                return Ok(Err(PluginError::BadInput(
                    "a rating is 0 to 5 stars".into(),
                )));
            }
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "set-rating", true, |s, l| s
            .set_rating(&l, id, rating))
    }

    async fn scrobble(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
        at: Option<i64>,
        submission: bool,
        player: String,
    ) -> wasmtime::Result<Result<(), PluginError>> {
        let parsed = work(&id).and_then(|id| Ok((id, when(at)?, text(player, "a player's name")?)));
        let (id, at, player) = match parsed {
            Ok(parsed) => parsed,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "scrobble", true, |s, l| s
            .scrobble(&l, id, at, submission, player))
    }

    async fn create_playlist(
        accessor: &Accessor<PluginCtx, Self>,
        name: String,
        tracks: Vec<String>,
    ) -> wasmtime::Result<Result<wit::PlaylistDetail, PluginError>> {
        let parsed = text(name, "a playlist's name").and_then(|name| {
            too_many(tracks.len(), MAX_QUEUE, "tracks")?;
            Ok((name, works(&tracks)?))
        });
        let (name, tracks) = match parsed {
            Ok(parsed) => parsed,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "create-playlist", true, |s, l| s
            .create_playlist(&l, name, tracks))
    }

    async fn update_playlist(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
        change: wit::PlaylistChange,
    ) -> wasmtime::Result<Result<(), PluginError>> {
        let parsed = (|| {
            let id = playlist(&id)?;
            too_many(change.add.len(), MAX_QUEUE, "tracks")?;
            too_many(change.remove_indexes.len(), MAX_QUEUE, "indexes")?;
            if let Some(replace) = &change.replace {
                too_many(replace.len(), MAX_QUEUE, "tracks")?;
            }
            Ok((
                id,
                PlaylistChange {
                    name: change
                        .name
                        .map(|name| text(name, "a playlist's name"))
                        .transpose()?,
                    comment: change
                        .comment
                        .map(|comment| text(comment, "a comment"))
                        .transpose()?,
                    remove_indexes: change.remove_indexes,
                    add: works(&change.add)?,
                    replace: change.replace.as_deref().map(works).transpose()?,
                },
            ))
        })();
        let (id, change) = match parsed {
            Ok(parsed) => parsed,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "update-playlist", true, |s, l| s
            .update_playlist(&l, id, change))
    }

    async fn delete_playlist(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
    ) -> wasmtime::Result<Result<(), PluginError>> {
        let id = match playlist(&id) {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "delete-playlist", true, |s, l| s
            .delete_playlist(&l, id))
    }

    async fn play_queue(
        accessor: &Accessor<PluginCtx, Self>,
    ) -> wasmtime::Result<Result<Option<wit::SavedQueue>, PluginError>> {
        service!(accessor, "play-queue", false, |s, l| s.play_queue(&l))
    }

    async fn save_play_queue(
        accessor: &Accessor<PluginCtx, Self>,
        tracks: Vec<String>,
        current: Option<String>,
        position_ms: i64,
        player: String,
    ) -> wasmtime::Result<Result<(), PluginError>> {
        let parsed = (|| {
            too_many(tracks.len(), MAX_QUEUE, "tracks")?;
            Ok(QueueSave {
                tracks: works(&tracks)?,
                current: current.as_deref().map(work).transpose()?,
                position_ms: position_ms.max(0),
                player: text(player, "a player's name")?,
            })
        })();
        let queue = match parsed {
            Ok(queue) => queue,
            Err(e) => return Ok(Err(e)),
        };
        service!(accessor, "save-play-queue", true, |s, l| s
            .save_play_queue(&l, queue))
    }
}
