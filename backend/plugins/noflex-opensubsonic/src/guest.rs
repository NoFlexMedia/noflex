// SPDX-License-Identifier: AGPL-3.0-only
//
// OpenSubsonic guest: `api-mount.handle` answers each request through
// `crate::api` over the `host-music` import, converting its records into
// `crate::model`'s. Compiled only for wasm32.

use exports::noflex::plugin::api_mount;
use noflex::plugin::{host_config, host_music as hm, types};

use crate::{
    api::{self, AudioFormat, AuthFailure, Caller, Config, Reply},
    library::{LibError, LibResult, Library},
    model as m,
    render::ContentType,
};

wit_bindgen::generate!({
    path: "../../crates/noflex-plugin-wit/wit",
    world: "api-mount-plugin",
    generate_all,
});

/// Embedded plugin manifest, read by the host from the component's custom
/// section.
#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

/// Where apps are sent when the operator set no `help_url`; the manifest's
/// default says the same.
const DEFAULT_HELP_URL: &str =
    "https://github.com/NoFlexMedia/noflex/blob/main/docs/INTEGRATIONS.md#music-apps-opensubsonic";

/// One type into another, field by field.
trait Conv<T> {
    fn conv(self) -> T;
}

macro_rules! same {
    ($($t:ty),*) => {$(
        impl Conv<$t> for $t {
            fn conv(self) -> $t {
                self
            }
        }
    )*};
}
same!(String, bool, u8, u32, u64, i32, i64, f64);

impl<A: Conv<B>, B> Conv<Option<B>> for Option<A> {
    fn conv(self) -> Option<B> {
        self.map(Conv::conv)
    }
}

impl<A: Conv<B>, B> Conv<Vec<B>> for Vec<A> {
    fn conv(self) -> Vec<B> {
        self.into_iter().map(Conv::conv).collect()
    }
}

macro_rules! record {
    ($from:ty => $to:path { $($field:ident),* $(,)? }) => {
        impl Conv<$to> for $from {
            fn conv(self) -> $to {
                $to { $($field: self.$field.conv()),* }
            }
        }
    };
}

record!(types::ExternalId => m::ExternalId { namespace, value });
record!(hm::Folder => m::Folder { id, name, changed_at });
record!(hm::ScanState => m::ScanStatus { scanning, tracks });
record!(hm::ListenerState => m::ListenerState { play_count, played_at, starred_at, rating });
record!(hm::ArtistRef => m::ArtistRef { id, name });
record!(hm::Artist => m::Artist { id, name, sort_name, album_count, external_ids, state });
record!(hm::Album => m::Album {
    id, title, sort_title, artist, artist_id, year, original_year, genres, track_count,
    duration_ms, added_at, release_type, compilation, label, external_ids, folder, state,
});
record!(hm::ReplayGain => m::ReplayGain { track_gain_db, track_peak, album_gain_db, album_peak });
record!(hm::AudioFile => m::AudioFile {
    suffix, content_type, size_bytes, codec, bitrate_kbps, sample_rate, bit_depth, channels,
});
record!(hm::Track => m::Track {
    id, title, album, album_id, artist, artists, album_artist, track_number, disc_number, year,
    genres, duration_ms, file, added_at, bpm, composer, isrc, external_ids, replay_gain,
    has_lyrics, folder, state,
});
record!(hm::ArtistDetail => m::ArtistDetail { artist, albums });
record!(hm::AlbumDetail => m::AlbumDetail { album, tracks });
record!(hm::SearchResult => m::SearchResult { artists, albums, tracks });
record!(hm::Genre => m::Genre { name, album_count, track_count });
record!(hm::Starred => m::Starred { artists, albums, tracks });
record!(hm::Playlist => m::Playlist {
    id, name, comment, owner, track_count, duration_ms, created_at, changed_at, smart, readonly,
});
record!(hm::PlaylistDetail => m::PlaylistDetail { playlist, tracks });
record!(hm::SavedQueue => m::SavedQueue { tracks, current, position_ms, changed_at, changed_by });
record!(hm::LyricLine => m::LyricLine { start_ms, text });
record!(hm::Lyrics => m::Lyrics { synced, lines });
record!(hm::ArtistInfo => m::ArtistInfo { biography, external_ids, similar });
record!(hm::AlbumInfo => m::AlbumInfo { notes, external_ids });
record!(hm::NowPlaying => m::NowPlaying { track, username, player, started_at });
record!(m::SearchQuery => hm::SearchQuery {
    text, artist_count, artist_offset, album_count, album_offset, track_count, track_offset,
    folder,
});
record!(m::PlaylistChange => hm::PlaylistChange { name, comment, remove_indexes, add, replace });

impl Conv<hm::AlbumQuery> for m::AlbumQuery {
    fn conv(self) -> hm::AlbumQuery {
        use hm::AlbumOrder as W;
        use m::AlbumOrder as M;
        hm::AlbumQuery {
            order: match self.order {
                M::Random => W::Random,
                M::Newest => W::Newest,
                M::Highest => W::Highest,
                M::Frequent => W::Frequent,
                M::Recent => W::Recent,
                M::ByName => W::ByName,
                M::ByArtist => W::ByArtist,
                M::Starred => W::Starred,
                M::ByYear => W::ByYear,
                M::ByGenre => W::ByGenre,
            },
            size: self.size,
            offset: self.offset,
            from_year: self.from_year,
            to_year: self.to_year,
            genre: self.genre,
            folder: self.folder,
        }
    }
}

fn lib_error(error: types::PluginError) -> LibError {
    use types::PluginError as E;
    match error {
        E::Unavailable(m) => LibError::Unavailable(m),
        E::BadInput(m) => LibError::BadInput(m),
        E::NotFound => LibError::NotFound,
        E::RateLimited(s) => LibError::RateLimited(s),
        E::Internal(m) => LibError::Internal(m),
        E::Trapped(m) => LibError::Trapped(m),
        E::CapabilityDenied(m) => LibError::CapabilityDenied(m),
    }
}

/// A host-music answer, converted.
fn got<A: Conv<B>, B>(result: Result<A, types::PluginError>) -> LibResult<B> {
    result.map(Conv::conv).map_err(lib_error)
}

fn done(result: Result<(), types::PluginError>) -> LibResult<()> {
    result.map_err(lib_error)
}

/// `host-music`, as the endpoints read it.
struct HostMusic;

impl Library for HostMusic {
    async fn folders(&self) -> LibResult<Vec<m::Folder>> {
        got(hm::folders().await)
    }
    async fn scan_status(&self) -> LibResult<m::ScanStatus> {
        got(hm::scan_status().await)
    }
    async fn start_scan(&self) -> LibResult<m::ScanStatus> {
        got(hm::start_scan().await)
    }
    async fn artists(&self, folder: Option<String>) -> LibResult<Vec<m::Artist>> {
        got(hm::artists(folder).await)
    }
    async fn get_artist(&self, id: &str) -> LibResult<m::ArtistDetail> {
        got(hm::get_artist(id.to_owned()).await)
    }
    async fn get_album(&self, id: &str) -> LibResult<m::AlbumDetail> {
        got(hm::get_album(id.to_owned()).await)
    }
    async fn get_track(&self, id: &str) -> LibResult<m::Track> {
        got(hm::get_track(id.to_owned()).await)
    }
    async fn albums(&self, query: m::AlbumQuery) -> LibResult<Vec<m::Album>> {
        got(hm::albums(query.conv()).await)
    }
    async fn search(&self, query: m::SearchQuery) -> LibResult<m::SearchResult> {
        got(hm::search(query.conv()).await)
    }
    async fn genres(&self) -> LibResult<Vec<m::Genre>> {
        got(hm::genres().await)
    }
    async fn random_tracks(
        &self,
        size: u32,
        genre: Option<String>,
        from_year: Option<i32>,
        to_year: Option<i32>,
        folder: Option<String>,
    ) -> LibResult<Vec<m::Track>> {
        got(hm::random_tracks(size, genre, from_year, to_year, folder).await)
    }
    async fn tracks_by_genre(
        &self,
        genre: String,
        count: u32,
        offset: u32,
        folder: Option<String>,
    ) -> LibResult<Vec<m::Track>> {
        got(hm::tracks_by_genre(genre, count, offset, folder).await)
    }
    async fn get_starred(&self, folder: Option<String>) -> LibResult<m::Starred> {
        got(hm::get_starred(folder).await)
    }
    async fn similar_tracks(&self, id: &str, count: u32) -> LibResult<Vec<m::Track>> {
        got(hm::similar_tracks(id.to_owned(), count).await)
    }
    async fn top_tracks(&self, artist: &str, count: u32) -> LibResult<Vec<m::Track>> {
        got(hm::top_tracks(artist.to_owned(), count).await)
    }
    async fn get_artist_info(&self, id: &str, similar_count: u32) -> LibResult<m::ArtistInfo> {
        got(hm::get_artist_info(id.to_owned(), similar_count).await)
    }
    async fn get_album_info(&self, id: &str) -> LibResult<m::AlbumInfo> {
        got(hm::get_album_info(id.to_owned()).await)
    }
    async fn get_lyrics(&self, track: &str) -> LibResult<Option<m::Lyrics>> {
        got(hm::get_lyrics(track.to_owned()).await)
    }
    async fn playing_now(&self) -> LibResult<Vec<m::NowPlaying>> {
        got(hm::playing_now().await)
    }
    async fn playlists(&self) -> LibResult<Vec<m::Playlist>> {
        got(hm::playlists().await)
    }
    async fn get_playlist(&self, id: &str) -> LibResult<m::PlaylistDetail> {
        got(hm::get_playlist(id.to_owned()).await)
    }
    async fn star(&self, ids: Vec<String>, starred: bool) -> LibResult<()> {
        done(hm::star(ids, starred).await)
    }
    async fn set_rating(&self, id: &str, rating: u8) -> LibResult<()> {
        done(hm::set_rating(id.to_owned(), rating).await)
    }
    async fn scrobble(
        &self,
        id: &str,
        at: Option<i64>,
        submission: bool,
        player: &str,
    ) -> LibResult<()> {
        done(hm::scrobble(id.to_owned(), at, submission, player.to_owned()).await)
    }
    async fn create_playlist(
        &self,
        name: String,
        tracks: Vec<String>,
    ) -> LibResult<m::PlaylistDetail> {
        got(hm::create_playlist(name, tracks).await)
    }
    async fn update_playlist(&self, id: &str, change: m::PlaylistChange) -> LibResult<()> {
        done(hm::update_playlist(id.to_owned(), change.conv()).await)
    }
    async fn delete_playlist(&self, id: &str) -> LibResult<()> {
        done(hm::delete_playlist(id.to_owned()).await)
    }
    async fn play_queue(&self) -> LibResult<Option<m::SavedQueue>> {
        got(hm::play_queue().await)
    }
    async fn save_play_queue(
        &self,
        tracks: Vec<String>,
        current: Option<String>,
        position_ms: i64,
        player: &str,
    ) -> LibResult<()> {
        done(hm::save_play_queue(tracks, current, position_ms, player.to_owned()).await)
    }
}

/// The operator's `help_url`, read each call: a settings change reloads the
/// plugin anyway, and the read is a string copy.
fn config() -> Config {
    let help_url = host_config::read()
        .parse::<toml::Table>()
        .ok()
        .and_then(|table| table.get("help_url")?.as_str().map(str::to_owned))
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_HELP_URL.to_owned());
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    Config { help_url, now_ms }
}

struct OpenSubsonic;

impl api_mount::Guest for OpenSubsonic {
    async fn handle(request: api_mount::Request) -> api_mount::Response {
        let auth = match request.auth {
            Ok(caller) => Ok(Caller {
                user_id: caller.user_id,
                username: caller.username,
                admin: caller.admin,
            }),
            Err(api_mount::AuthFailure::Missing) => Err(AuthFailure::Missing),
            Err(api_mount::AuthFailure::Unsupported) => Err(AuthFailure::Unsupported),
            Err(api_mount::AuthFailure::Conflicting) => Err(AuthFailure::Conflicting),
            Err(api_mount::AuthFailure::Invalid) => Err(AuthFailure::Invalid),
        };
        let request = api::Request {
            method: request.method,
            path: request.path,
            params: request.params,
            auth,
        };
        match api::handle(&HostMusic, &request, &config()).await {
            Reply::Body {
                content_type,
                content,
            } => api_mount::Response::Body(api_mount::Body {
                status: 200,
                format: match content_type {
                    ContentType::Xml => api_mount::BodyFormat::Xml,
                    ContentType::Json => api_mount::BodyFormat::Json,
                    ContentType::Javascript => api_mount::BodyFormat::Javascript,
                },
                content,
            }),
            Reply::Media(media) => api_mount::Response::Media(api_mount::Media {
                track: media.track,
                format: match media.format {
                    AudioFormat::Original => api_mount::AudioFormat::Original,
                    AudioFormat::Opus => api_mount::AudioFormat::Opus,
                    AudioFormat::Aac => api_mount::AudioFormat::Aac,
                    AudioFormat::Flac => api_mount::AudioFormat::Flac,
                    AudioFormat::Mp3 => api_mount::AudioFormat::Mp3,
                },
                max_bitrate_kbps: media.max_bitrate_kbps,
                start_ms: media.start_ms,
                download: media.download,
            }),
            Reply::Artwork { work, size } => {
                api_mount::Response::Artwork(api_mount::Artwork { work, size })
            }
        }
    }
}

export!(OpenSubsonic);
