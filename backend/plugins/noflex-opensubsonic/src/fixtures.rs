// SPDX-License-Identifier: AGPL-3.0-only
//
// A small library for the endpoints' tests: one artist with one album of
// two tracks, a playlist, a saved queue, and lyrics, answered as host-music
// would. Writes are recorded, not applied.

use std::{
    cell::RefCell,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use crate::{
    api::{self, AuthFailure, Caller, Config, Reply},
    library::{LibError, LibResult, Library},
    model::*,
};

pub const ARTIST: &str = "0192aaaa-0000-7000-8000-000000000001";
pub const ALBUM: &str = "0192aaaa-0000-7000-8000-000000000002";
pub const TRACK1: &str = "0192aaaa-0000-7000-8000-000000000003";
pub const TRACK2: &str = "0192aaaa-0000-7000-8000-000000000004";
pub const FOLDER: &str = "0192bbbb-0000-7000-8000-000000000001";
pub const PLAYLIST: &str = "0192cccc-0000-7000-8000-000000000001";
/// 2024-01-02T03:04:05.000Z
pub const T0: i64 = 1_704_164_645_000;

/// Runs a future the fake library makes ready on its first poll.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("the fake library never waits"),
    }
}

pub fn artist() -> Artist {
    Artist {
        id: ARTIST.into(),
        name: "The Band".into(),
        sort_name: "band".into(),
        album_count: 1,
        external_ids: vec![ExternalId {
            namespace: "musicbrainz-artist".into(),
            value: "mb-artist".into(),
        }],
        state: ListenerState {
            starred_at: Some(T0),
            ..ListenerState::default()
        },
    }
}

pub fn album() -> Album {
    Album {
        id: ALBUM.into(),
        title: "First Light".into(),
        sort_title: "first light".into(),
        artist: "The Band".into(),
        artist_id: Some(ARTIST.into()),
        year: Some(2020),
        original_year: Some(2019),
        genres: vec!["Rock".into(), "Indie".into()],
        track_count: 2,
        duration_ms: 400_500,
        added_at: T0,
        release_type: "ep".into(),
        compilation: false,
        label: Some("Label".into()),
        external_ids: vec![ExternalId {
            namespace: "musicbrainz-release".into(),
            value: "mb-release".into(),
        }],
        folder: FOLDER.into(),
        state: ListenerState {
            play_count: 3,
            played_at: Some(T0),
            starred_at: None,
            rating: Some(4),
        },
    }
}

pub fn track(id: &str, number: u32, title: &str) -> Track {
    Track {
        id: id.into(),
        title: title.into(),
        album: Some("First Light".into()),
        album_id: Some(ALBUM.into()),
        artist: "The Band feat. Guest".into(),
        artists: vec![
            ArtistRef {
                id: ARTIST.into(),
                name: "The Band".into(),
            },
            ArtistRef {
                id: "guest".into(),
                name: "Guest".into(),
            },
        ],
        album_artist: Some(ArtistRef {
            id: ARTIST.into(),
            name: "The Band".into(),
        }),
        track_number: Some(number),
        disc_number: Some(1),
        year: Some(2020),
        genres: vec!["Rock".into()],
        duration_ms: 200_250,
        file: Some(AudioFile {
            suffix: "flac".into(),
            content_type: "audio/flac".into(),
            size_bytes: 20_000_000,
            codec: Some("flac".into()),
            bitrate_kbps: Some(900),
            sample_rate: Some(44_100),
            bit_depth: Some(16),
            channels: Some(2),
        }),
        added_at: T0,
        bpm: Some(120.4),
        composer: Some("Writer".into()),
        isrc: Some("USABC2000001".into()),
        external_ids: vec![ExternalId {
            namespace: "musicbrainz-recording".into(),
            value: format!("mb-{number}"),
        }],
        replay_gain: ReplayGain {
            track_gain_db: Some(-6.5),
            track_peak: Some(0.98),
            album_gain_db: None,
            album_peak: None,
        },
        has_lyrics: number == 1,
        folder: FOLDER.into(),
        state: ListenerState::default(),
    }
}

pub fn tracks() -> Vec<Track> {
    vec![track(TRACK1, 1, "Dawn / Dusk"), track(TRACK2, 2, "Noon")]
}

fn playlist() -> Playlist {
    Playlist {
        id: PLAYLIST.into(),
        name: "Mix".into(),
        comment: Some("for the road".into()),
        owner: "listener".into(),
        track_count: 2,
        duration_ms: 400_500,
        created_at: T0,
        changed_at: T0 + 60_000,
        smart: false,
        readonly: false,
    }
}

/// The fake library, with every write it was asked for.
#[derive(Default)]
pub struct Fake {
    pub writes: RefCell<Vec<String>>,
    /// Answer every call with this instead.
    pub fail: Option<LibError>,
    /// Answers `play-queue` with none.
    pub no_queue: bool,
}

impl Fake {
    fn check(&self) -> LibResult<()> {
        match &self.fail {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    fn write(&self, what: String) -> LibResult<()> {
        self.check()?;
        self.writes.borrow_mut().push(what);
        Ok(())
    }

    fn known_track(&self, id: &str) -> LibResult<Track> {
        self.check()?;
        tracks()
            .into_iter()
            .find(|t| t.id == id)
            .ok_or(LibError::NotFound)
    }
}

impl Library for Fake {
    async fn folders(&self) -> LibResult<Vec<Folder>> {
        self.check()?;
        Ok(vec![Folder {
            id: FOLDER.into(),
            name: "Music".into(),
            changed_at: Some(T0),
        }])
    }
    async fn scan_status(&self) -> LibResult<ScanStatus> {
        self.check()?;
        Ok(ScanStatus {
            scanning: false,
            tracks: tracks().len() as u64,
        })
    }
    async fn start_scan(&self) -> LibResult<ScanStatus> {
        self.write("start-scan".into())?;
        Ok(ScanStatus {
            scanning: true,
            tracks: tracks().len() as u64,
        })
    }
    async fn artists(&self, folder: Option<String>) -> LibResult<Vec<Artist>> {
        self.check()?;
        let mut numbered = artist();
        numbered.id = "numbered".into();
        numbered.name = "2Pac".into();
        numbered.sort_name = "2pac".into();
        let mut other = artist();
        other.id = "abba".into();
        other.name = "ABBA".into();
        other.sort_name = "abba".into();
        Ok(if folder.is_some_and(|f| f != FOLDER) {
            vec![]
        } else {
            vec![artist(), numbered, other]
        })
    }
    async fn get_artist(&self, id: &str) -> LibResult<ArtistDetail> {
        self.check()?;
        if id != ARTIST {
            return Err(LibError::NotFound);
        }
        Ok(ArtistDetail {
            artist: artist(),
            albums: vec![album()],
        })
    }
    async fn get_album(&self, id: &str) -> LibResult<AlbumDetail> {
        self.check()?;
        if id != ALBUM {
            return Err(LibError::NotFound);
        }
        Ok(AlbumDetail {
            album: album(),
            tracks: tracks(),
        })
    }
    async fn get_track(&self, id: &str) -> LibResult<Track> {
        self.known_track(id)
    }
    async fn albums(&self, query: AlbumQuery) -> LibResult<Vec<Album>> {
        self.write(format!("albums {query:?}"))?;
        Ok(vec![album()])
    }
    async fn search(&self, query: SearchQuery) -> LibResult<SearchResult> {
        self.write(format!("search {:?}", query.text))?;
        Ok(SearchResult {
            artists: vec![artist()],
            albums: vec![album()],
            tracks: tracks(),
        })
    }
    async fn genres(&self) -> LibResult<Vec<Genre>> {
        self.check()?;
        Ok(vec![Genre {
            name: "Rock".into(),
            album_count: 1,
            track_count: 2,
        }])
    }
    async fn random_tracks(
        &self,
        size: u32,
        genre: Option<String>,
        from_year: Option<i32>,
        to_year: Option<i32>,
        folder: Option<String>,
    ) -> LibResult<Vec<Track>> {
        self.write(format!(
            "random {size} {genre:?} {from_year:?} {to_year:?} {folder:?}"
        ))?;
        Ok(tracks())
    }
    async fn tracks_by_genre(
        &self,
        genre: String,
        count: u32,
        offset: u32,
        folder: Option<String>,
    ) -> LibResult<Vec<Track>> {
        self.write(format!("by-genre {genre} {count} {offset} {folder:?}"))?;
        Ok(tracks())
    }
    async fn get_starred(&self, _folder: Option<String>) -> LibResult<Starred> {
        self.check()?;
        Ok(Starred {
            artists: vec![artist()],
            albums: vec![album()],
            tracks: vec![tracks().remove(0)],
        })
    }
    async fn similar_tracks(&self, id: &str, count: u32) -> LibResult<Vec<Track>> {
        self.write(format!("similar {id} {count}"))?;
        Ok(vec![tracks().remove(1)])
    }
    async fn top_tracks(&self, artist: &str, count: u32) -> LibResult<Vec<Track>> {
        self.write(format!("top {artist} {count}"))?;
        Ok(tracks())
    }
    async fn get_artist_info(&self, id: &str, similar_count: u32) -> LibResult<ArtistInfo> {
        self.write(format!("artist-info {id} {similar_count}"))?;
        let mut similar = artist();
        similar.id = "abba".into();
        similar.name = "ABBA".into();
        Ok(ArtistInfo {
            biography: Some("Formed in a garage.".into()),
            external_ids: artist().external_ids,
            similar: vec![similar],
        })
    }
    async fn get_album_info(&self, _id: &str) -> LibResult<AlbumInfo> {
        self.check()?;
        Ok(AlbumInfo {
            notes: Some("Recorded live.".into()),
            external_ids: album().external_ids,
        })
    }
    async fn get_lyrics(&self, track: &str) -> LibResult<Option<Lyrics>> {
        self.check()?;
        Ok((track == TRACK1).then(|| Lyrics {
            synced: true,
            lines: vec![
                LyricLine {
                    start_ms: Some(1_000),
                    text: "Wake up".into(),
                },
                LyricLine {
                    start_ms: Some(2_500),
                    text: "Sleep".into(),
                },
            ],
        }))
    }
    async fn playing_now(&self) -> LibResult<Vec<NowPlaying>> {
        self.check()?;
        Ok(vec![NowPlaying {
            track: tracks().remove(0),
            username: "listener".into(),
            player: "Phone".into(),
            started_at: T0,
        }])
    }
    async fn playlists(&self) -> LibResult<Vec<Playlist>> {
        self.check()?;
        let shared = Playlist {
            id: "shared".into(),
            name: "Ana's mix".into(),
            owner: "Ana".into(),
            readonly: true,
            ..playlist()
        };
        Ok(vec![playlist(), shared])
    }
    async fn get_playlist(&self, id: &str) -> LibResult<PlaylistDetail> {
        self.check()?;
        if id != PLAYLIST {
            return Err(LibError::NotFound);
        }
        Ok(PlaylistDetail {
            playlist: playlist(),
            tracks: tracks(),
        })
    }
    async fn star(&self, ids: Vec<String>, starred: bool) -> LibResult<()> {
        self.write(format!("star {ids:?} {starred}"))
    }
    async fn set_rating(&self, id: &str, rating: u8) -> LibResult<()> {
        self.write(format!("rate {id} {rating}"))
    }
    async fn scrobble(
        &self,
        id: &str,
        at: Option<i64>,
        submission: bool,
        player: &str,
    ) -> LibResult<()> {
        self.write(format!("scrobble {id} {at:?} {submission} {player}"))
    }
    async fn create_playlist(
        &self,
        name: String,
        tracks: Vec<String>,
    ) -> LibResult<PlaylistDetail> {
        self.write(format!("create {name} {tracks:?}"))?;
        self.get_playlist(PLAYLIST).await
    }
    async fn update_playlist(&self, id: &str, change: PlaylistChange) -> LibResult<()> {
        self.write(format!("update {id} {change:?}"))
    }
    async fn delete_playlist(&self, id: &str) -> LibResult<()> {
        self.write(format!("delete {id}"))
    }
    async fn play_queue(&self) -> LibResult<Option<SavedQueue>> {
        self.check()?;
        Ok((!self.no_queue).then(|| SavedQueue {
            tracks: tracks(),
            current: Some(TRACK2.into()),
            position_ms: 12_345,
            changed_at: T0,
            changed_by: "Phone".into(),
        }))
    }
    async fn save_play_queue(
        &self,
        tracks: Vec<String>,
        current: Option<String>,
        position_ms: i64,
        player: &str,
    ) -> LibResult<()> {
        self.write(format!(
            "save-queue {tracks:?} {current:?} {position_ms} {player}"
        ))
    }
}

pub fn config() -> Config {
    Config {
        help_url: "https://example.test/keys".into(),
        now_ms: T0 + 5 * 60_000 + 30_000,
    }
}

pub fn caller() -> Caller {
    Caller {
        user_id: "u1".into(),
        username: "listener".into(),
        admin: false,
    }
}

/// `method` with `params` against `library`, as `auth`.
pub fn call_as(
    library: &Fake,
    auth: Result<Caller, AuthFailure>,
    method: &str,
    params: &[(&str, &str)],
) -> Reply {
    let request = api::Request {
        method: "GET".into(),
        path: method.into(),
        params: params
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        auth,
    };
    block_on(api::handle(library, &request, &config()))
}

/// The answer's body as text.
pub fn text(reply: Reply) -> String {
    match reply {
        Reply::Body { content, .. } => String::from_utf8(content).unwrap(),
        other => panic!("expected a body, got {other:?}"),
    }
}

/// `method` as JSON, its `subsonic-response`.
pub fn json(library: &Fake, method: &str, params: &[(&str, &str)]) -> serde_json::Value {
    let mut all = vec![("f", "json")];
    all.extend_from_slice(params);
    let body = text(call_as(library, Ok(caller()), method, &all));
    let mut value: serde_json::Value = serde_json::from_str(&body).unwrap();
    value["subsonic-response"].take()
}

/// `method` as XML.
pub fn xml(library: &Fake, method: &str, params: &[(&str, &str)]) -> String {
    text(call_as(library, Ok(caller()), method, params))
}
