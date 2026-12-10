// SPDX-License-Identifier: AGPL-3.0-only
//
// What the endpoints read and write: one method per `host-music` function.
// The guest implements it over the import; tests over fixtures.

use crate::model::{
    AlbumDetail, AlbumInfo, AlbumQuery, Artist, ArtistDetail, ArtistInfo, Folder, Genre, Lyrics,
    NowPlaying, Playlist, PlaylistChange, PlaylistDetail, SavedQueue, ScanStatus, SearchQuery,
    SearchResult, Starred, Track,
};

/// `host-music`'s `plugin-error`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibError {
    Unavailable(String),
    BadInput(String),
    NotFound,
    RateLimited(u32),
    Internal(String),
    Trapped(String),
    CapabilityDenied(String),
}

pub type LibResult<T> = Result<T, LibError>;

// Guest calls all run on the one wasm thread, so callers never need the
// futures to be `Send`.
#[allow(async_fn_in_trait)]
pub trait Library {
    async fn folders(&self) -> LibResult<Vec<Folder>>;
    async fn scan_status(&self) -> LibResult<ScanStatus>;
    /// Only an administrator may; anyone else is `CapabilityDenied`.
    async fn start_scan(&self) -> LibResult<ScanStatus>;
    async fn artists(&self, folder: Option<String>) -> LibResult<Vec<Artist>>;
    async fn get_artist(&self, id: &str) -> LibResult<ArtistDetail>;
    async fn get_album(&self, id: &str) -> LibResult<AlbumDetail>;
    async fn get_track(&self, id: &str) -> LibResult<Track>;
    async fn albums(&self, query: AlbumQuery) -> LibResult<Vec<crate::model::Album>>;
    async fn search(&self, query: SearchQuery) -> LibResult<SearchResult>;
    async fn genres(&self) -> LibResult<Vec<Genre>>;
    async fn random_tracks(
        &self,
        size: u32,
        genre: Option<String>,
        from_year: Option<i32>,
        to_year: Option<i32>,
        folder: Option<String>,
    ) -> LibResult<Vec<Track>>;
    async fn tracks_by_genre(
        &self,
        genre: String,
        count: u32,
        offset: u32,
        folder: Option<String>,
    ) -> LibResult<Vec<Track>>;
    async fn get_starred(&self, folder: Option<String>) -> LibResult<Starred>;
    async fn similar_tracks(&self, id: &str, count: u32) -> LibResult<Vec<Track>>;
    async fn top_tracks(&self, artist: &str, count: u32) -> LibResult<Vec<Track>>;
    async fn get_artist_info(&self, id: &str, similar_count: u32) -> LibResult<ArtistInfo>;
    async fn get_album_info(&self, id: &str) -> LibResult<AlbumInfo>;
    async fn get_lyrics(&self, track: &str) -> LibResult<Option<Lyrics>>;
    async fn playing_now(&self) -> LibResult<Vec<NowPlaying>>;
    async fn playlists(&self) -> LibResult<Vec<Playlist>>;
    async fn get_playlist(&self, id: &str) -> LibResult<PlaylistDetail>;
    async fn star(&self, ids: Vec<String>, starred: bool) -> LibResult<()>;
    async fn set_rating(&self, id: &str, rating: u8) -> LibResult<()>;
    async fn scrobble(
        &self,
        id: &str,
        at: Option<i64>,
        submission: bool,
        player: &str,
    ) -> LibResult<()>;
    async fn create_playlist(&self, name: String, tracks: Vec<String>)
    -> LibResult<PlaylistDetail>;
    async fn update_playlist(&self, id: &str, change: PlaylistChange) -> LibResult<()>;
    async fn delete_playlist(&self, id: &str) -> LibResult<()>;
    async fn play_queue(&self) -> LibResult<Option<SavedQueue>>;
    async fn save_play_queue(
        &self,
        tracks: Vec<String>,
        current: Option<String>,
        position_ms: i64,
        player: &str,
    ) -> LibResult<()>;
}
