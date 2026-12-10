// SPDX-License-Identifier: AGPL-3.0-only
//
// The music library as `host-music` answers it, as plain Rust: the guest
// converts the bindings' records into these, so the endpoints and their
// tests never touch the bindings. Field for field the WIT's records; see
// `music.wit` for what each means.

/// Milliseconds since the Unix epoch, UTC.
pub type Timestamp = i64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalId {
    pub namespace: String,
    pub value: String,
}

/// The value of the first id in `preferred` order, else of any id whose
/// namespace starts with `musicbrainz`.
pub fn musicbrainz_id(ids: &[ExternalId], preferred: &[&str]) -> Option<String> {
    preferred
        .iter()
        .find_map(|namespace| ids.iter().find(|id| id.namespace == *namespace))
        .or_else(|| {
            ids.iter()
                .find(|id| id.namespace.starts_with("musicbrainz"))
        })
        .map(|id| id.value.clone())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    /// When something in it last changed, in Unix milliseconds.
    pub changed_at: Option<i64>,
}

/// Whether the server is scanning the listener's music, and how many
/// tracks it holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScanStatus {
    pub scanning: bool,
    pub tracks: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListenerState {
    pub play_count: u32,
    pub played_at: Option<Timestamp>,
    pub starred_at: Option<Timestamp>,
    /// 1 to 5 stars.
    pub rating: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtistRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub sort_name: String,
    pub album_count: u32,
    pub external_ids: Vec<ExternalId>,
    pub state: ListenerState,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Album {
    pub id: String,
    pub title: String,
    pub sort_title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub year: Option<i32>,
    pub original_year: Option<i32>,
    pub genres: Vec<String>,
    pub track_count: u32,
    pub duration_ms: u64,
    pub added_at: Timestamp,
    pub release_type: String,
    pub compilation: bool,
    pub label: Option<String>,
    pub external_ids: Vec<ExternalId>,
    pub folder: String,
    pub state: ListenerState,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReplayGain {
    pub track_gain_db: Option<f64>,
    pub track_peak: Option<f64>,
    pub album_gain_db: Option<f64>,
    pub album_peak: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioFile {
    pub suffix: String,
    pub content_type: String,
    pub size_bytes: u64,
    pub codec: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub artist: String,
    pub artists: Vec<ArtistRef>,
    pub album_artist: Option<ArtistRef>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub year: Option<i32>,
    pub genres: Vec<String>,
    pub duration_ms: u64,
    pub file: Option<AudioFile>,
    pub added_at: Timestamp,
    pub bpm: Option<f64>,
    pub composer: Option<String>,
    pub isrc: Option<String>,
    pub external_ids: Vec<ExternalId>,
    pub replay_gain: ReplayGain,
    pub has_lyrics: bool,
    pub folder: String,
    pub state: ListenerState,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ArtistDetail {
    pub artist: Artist,
    pub albums: Vec<Album>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlbumDetail {
    pub album: Album,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlbumOrder {
    Random,
    Newest,
    Highest,
    Frequent,
    Recent,
    ByName,
    ByArtist,
    Starred,
    ByYear,
    ByGenre,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlbumQuery {
    pub order: AlbumOrder,
    pub size: u32,
    pub offset: u32,
    pub from_year: Option<i32>,
    pub to_year: Option<i32>,
    pub genre: Option<String>,
    pub folder: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchQuery {
    pub text: String,
    pub artist_count: u32,
    pub artist_offset: u32,
    pub album_count: u32,
    pub album_offset: u32,
    pub track_count: u32,
    pub track_offset: u32,
    pub folder: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchResult {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Genre {
    pub name: String,
    pub album_count: u32,
    pub track_count: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Starred {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub comment: Option<String>,
    pub owner: String,
    pub track_count: u32,
    pub duration_ms: u64,
    pub created_at: Timestamp,
    pub changed_at: Timestamp,
    pub smart: bool,
    pub readonly: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistDetail {
    pub playlist: Playlist,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlaylistChange {
    pub name: Option<String>,
    pub comment: Option<String>,
    pub remove_indexes: Vec<u32>,
    pub add: Vec<String>,
    pub replace: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SavedQueue {
    pub tracks: Vec<Track>,
    pub current: Option<String>,
    pub position_ms: i64,
    pub changed_at: Timestamp,
    pub changed_by: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub start_ms: Option<i64>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lyrics {
    pub synced: bool,
    pub lines: Vec<LyricLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ArtistInfo {
    pub biography: Option<String>,
    pub external_ids: Vec<ExternalId>,
    pub similar: Vec<Artist>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumInfo {
    pub notes: Option<String>,
    pub external_ids: Vec<ExternalId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub track: Track,
    pub username: String,
    pub player: String,
    pub started_at: Timestamp,
}
