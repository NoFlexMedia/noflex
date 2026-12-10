// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use noflex_core::{LibraryId, PlaylistId, UserId, WorkId};
use noflex_plugin_host::{
    EngineConfig, PluginGrant, PluginId, PluginRegistry,
    api_mount::{ApiAnswer, ApiCaller, ApiMountError, ApiRequest, AudioFormat, AuthFailure},
    build_engine,
    music::{
        AlbumQuery, Listener, MusicError, MusicResult, MusicService, PlaylistChange, QueueSave,
        RandomQuery, SearchQuery, wit,
    },
};
use time::OffsetDateTime;

/// A library of one folder and one track, recording who asked what.
#[derive(Default)]
struct Library {
    asked: Mutex<Vec<(UserId, &'static str)>>,
}

impl Library {
    fn ask(&self, listener: &Listener, what: &'static str) {
        self.asked.lock().unwrap().push((listener.user, what));
    }
}

fn track(id: WorkId) -> wit::Track {
    wit::Track {
        id: id.to_string(),
        title: "Fixture Song".into(),
        album: None,
        album_id: None,
        artist: String::new(),
        artists: Vec::new(),
        album_artist: None,
        track_number: None,
        disc_number: None,
        year: None,
        genres: Vec::new(),
        duration_ms: 0,
        file: None,
        added_at: 0,
        bpm: None,
        composer: None,
        isrc: None,
        external_ids: Vec::new(),
        replay_gain: wit::ReplayGain {
            track_gain_db: None,
            track_peak: None,
            album_gain_db: None,
            album_peak: None,
        },
        has_lyrics: false,
        folder: String::new(),
        state: wit::ListenerState {
            play_count: 0,
            played_at: None,
            starred_at: None,
            rating: None,
        },
    }
}

#[async_trait]
impl MusicService for Library {
    async fn folders(&self, listener: &Listener) -> MusicResult<Vec<wit::Folder>> {
        self.ask(listener, "folders");
        Ok(vec![wit::Folder {
            id: LibraryId::new().to_string(),
            name: "Music".into(),
            changed_at: None,
        }])
    }
    async fn scan_status(&self, _: &Listener) -> MusicResult<wit::ScanState> {
        Err(MusicError::Unavailable)
    }
    async fn start_scan(&self, _: &Listener) -> MusicResult<wit::ScanState> {
        Err(MusicError::Denied)
    }
    async fn artists(&self, _: &Listener, _: Option<LibraryId>) -> MusicResult<Vec<wit::Artist>> {
        Err(MusicError::Unavailable)
    }
    async fn artist(&self, _: &Listener, _: WorkId) -> MusicResult<wit::ArtistDetail> {
        Err(MusicError::Unavailable)
    }
    async fn album(&self, _: &Listener, _: WorkId) -> MusicResult<wit::AlbumDetail> {
        Err(MusicError::Unavailable)
    }
    async fn track(&self, listener: &Listener, id: WorkId) -> MusicResult<wit::Track> {
        self.ask(listener, "track");
        Ok(track(id))
    }
    async fn albums(&self, _: &Listener, _: AlbumQuery) -> MusicResult<Vec<wit::Album>> {
        Err(MusicError::Unavailable)
    }
    async fn search(&self, _: &Listener, _: SearchQuery) -> MusicResult<wit::SearchResult> {
        Err(MusicError::Unavailable)
    }
    async fn genres(&self, _: &Listener) -> MusicResult<Vec<wit::Genre>> {
        Err(MusicError::Unavailable)
    }
    async fn random_tracks(&self, _: &Listener, _: RandomQuery) -> MusicResult<Vec<wit::Track>> {
        Err(MusicError::Unavailable)
    }
    async fn tracks_by_genre(
        &self,
        _: &Listener,
        _: String,
        _: u32,
        _: u32,
        _: Option<LibraryId>,
    ) -> MusicResult<Vec<wit::Track>> {
        Err(MusicError::Unavailable)
    }
    async fn starred(&self, _: &Listener, _: Option<LibraryId>) -> MusicResult<wit::Starred> {
        Err(MusicError::Unavailable)
    }
    async fn similar_tracks(
        &self,
        _: &Listener,
        _: WorkId,
        _: u32,
    ) -> MusicResult<Vec<wit::Track>> {
        Err(MusicError::Unavailable)
    }
    async fn top_tracks(&self, _: &Listener, _: String, _: u32) -> MusicResult<Vec<wit::Track>> {
        Err(MusicError::Unavailable)
    }
    async fn artist_info(&self, _: &Listener, _: WorkId, _: u32) -> MusicResult<wit::ArtistInfo> {
        Err(MusicError::Unavailable)
    }
    async fn album_info(&self, _: &Listener, _: WorkId) -> MusicResult<wit::AlbumInfo> {
        Err(MusicError::Unavailable)
    }
    async fn lyrics(&self, _: &Listener, _: WorkId) -> MusicResult<Option<wit::Lyrics>> {
        Err(MusicError::Unavailable)
    }
    async fn playing_now(&self, _: &Listener) -> MusicResult<Vec<wit::NowPlaying>> {
        Err(MusicError::Unavailable)
    }
    async fn playlists(&self, _: &Listener) -> MusicResult<Vec<wit::Playlist>> {
        Err(MusicError::Unavailable)
    }
    async fn playlist(&self, _: &Listener, _: PlaylistId) -> MusicResult<wit::PlaylistDetail> {
        Err(MusicError::Unavailable)
    }
    async fn star(&self, listener: &Listener, _: Vec<WorkId>, _: bool) -> MusicResult<()> {
        self.ask(listener, "star");
        Ok(())
    }
    async fn set_rating(&self, _: &Listener, _: WorkId, _: u8) -> MusicResult<()> {
        Err(MusicError::Unavailable)
    }
    async fn scrobble(
        &self,
        _: &Listener,
        _: WorkId,
        _: Option<OffsetDateTime>,
        _: bool,
        _: String,
    ) -> MusicResult<()> {
        Err(MusicError::Unavailable)
    }
    async fn create_playlist(
        &self,
        _: &Listener,
        _: String,
        _: Vec<WorkId>,
    ) -> MusicResult<wit::PlaylistDetail> {
        Err(MusicError::Unavailable)
    }
    async fn update_playlist(
        &self,
        _: &Listener,
        _: PlaylistId,
        _: PlaylistChange,
    ) -> MusicResult<()> {
        Err(MusicError::Unavailable)
    }
    async fn delete_playlist(&self, _: &Listener, _: PlaylistId) -> MusicResult<()> {
        Err(MusicError::Unavailable)
    }
    async fn play_queue(&self, _: &Listener) -> MusicResult<Option<wit::SavedQueue>> {
        Err(MusicError::Unavailable)
    }
    async fn save_play_queue(&self, _: &Listener, _: QueueSave) -> MusicResult<()> {
        Err(MusicError::Unavailable)
    }
}

const PLUGIN: &str = "fixture-api-mount";
const PREFIX: &str = "fixture";

fn request(
    path: &str,
    params: &[(&str, &str)],
    auth: Result<ApiCaller, AuthFailure>,
) -> ApiRequest {
    ApiRequest {
        method: "GET".into(),
        path: path.into(),
        params: params
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect(),
        auth,
    }
}

fn text(answer: Result<ApiAnswer, ApiMountError>) -> String {
    match answer {
        Ok(ApiAnswer::Body { content, .. }) => String::from_utf8(content).unwrap(),
        other => panic!("expected a body, got {other:?}"),
    }
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

#[tokio::test]
async fn a_mount_answers_only_once_granted_and_acts_for_its_caller() {
    let Some(wasm) = super::fixtures::wasm("api-mount") else {
        eprintln!("skipping: could not build API mount fixture");
        return;
    };
    let library = Arc::new(Library::default());
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap())
        .unwrap()
        .with_music_service(library.clone());
    registry.load_from(&wasm).unwrap();
    assert!(registry.api_mount(PREFIX).is_none(), "off until granted");
    let grant = |prefixes: &[&str]| PluginGrant::ApiMounts {
        prefixes: prefixes.iter().map(|p| (*p).into()).collect(),
    };
    assert!(
        registry
            .set_grant(&PluginId(PLUGIN.into()), grant(&["elsewhere"]))
            .await
            .is_err(),
        "only the prefix the manifest declares can be granted"
    );
    registry
        .set_grant(&PluginId(PLUGIN.into()), grant(&[PREFIX]))
        .await
        .unwrap();
    let mount = registry.api_mount(PREFIX).expect("granted");
    assert_eq!(mount.spec().credential, "key");
    assert!(registry.api_mount("rest").is_none());

    let listener = UserId::new();
    let caller = || {
        Ok(ApiCaller {
            user: listener,
            username: "listener".into(),
            admin: false,
        })
    };
    assert_eq!(
        text(
            mount
                .call(request("whoami", &[("f", "json")], caller()), deadline())
                .await
        ),
        r#"listener GET [("f", "json")]"#
    );
    assert_eq!(
        text(
            mount
                .call(request("folders", &[], caller()), deadline())
                .await
        ),
        "Music"
    );
    let track = WorkId::new();
    assert_eq!(
        text(
            mount
                .call(
                    request("track", &[("id", &track.to_string())], caller()),
                    deadline()
                )
                .await
        ),
        "Fixture Song"
    );
    assert_eq!(
        text(
            mount
                .call(
                    request("track", &[("id", "not-an-id")], caller()),
                    deadline()
                )
                .await
        ),
        "bad-input"
    );
    assert_eq!(
        text(
            mount
                .call(
                    request("star", &[("id", &track.to_string())], caller()),
                    deadline()
                )
                .await
        ),
        "denied",
        "a write needs `music.write`"
    );
    assert_eq!(
        *library.asked.lock().unwrap(),
        [(listener, "folders"), (listener, "track")],
        "every read acts for the caller; the refused write reached nothing"
    );

    assert_eq!(
        mount
            .call(
                request("stream", &[("id", &track.to_string())], caller()),
                deadline()
            )
            .await,
        Ok(ApiAnswer::Media {
            track,
            format: AudioFormat::Aac,
            max_bitrate_kbps: Some(128),
            start_ms: 0,
            download: false,
        })
    );
    assert_eq!(
        mount
            .call(
                request("cover", &[("id", &track.to_string())], caller()),
                deadline()
            )
            .await,
        Ok(ApiAnswer::Artwork {
            work: track,
            size: Some(300),
        })
    );
    assert_eq!(
        mount
            .call(
                request("stream", &[("id", "nonsense")], caller()),
                deadline()
            )
            .await,
        Err(ApiMountError::BadGuest),
        "a delegated answer names a real id"
    );

    registry
        .set_grant(&PluginId(PLUGIN.into()), grant(&[]))
        .await
        .unwrap();
    assert_eq!(
        mount
            .call(request("whoami", &[], caller()), deadline())
            .await,
        Err(ApiMountError::NotFound),
        "a revoked grant stops a mount already looked up"
    );
    assert!(registry.api_mount(PREFIX).is_none());
}

#[tokio::test]
async fn no_one_gets_a_refusal_and_nothing_more() {
    let Some(wasm) = super::fixtures::wasm("api-mount") else {
        eprintln!("skipping: could not build API mount fixture");
        return;
    };
    let library = Arc::new(Library::default());
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap())
        .unwrap()
        .with_music_service(library.clone());
    registry.load_from(&wasm).unwrap();
    registry
        .set_grant(
            &PluginId(PLUGIN.into()),
            PluginGrant::ApiMounts {
                prefixes: vec![PREFIX.into()],
            },
        )
        .await
        .unwrap();
    let mount = registry.api_mount(PREFIX).unwrap();
    for (failure, said) in [
        (AuthFailure::Missing, "missing"),
        (AuthFailure::Unsupported, "unsupported"),
        (AuthFailure::Conflicting, "conflicting"),
        (AuthFailure::Invalid, "invalid"),
    ] {
        assert_eq!(
            text(
                mount
                    .call(request("whoami", &[], Err(failure)), deadline())
                    .await
            ),
            format!("{said} GET []")
        );
    }
    assert_eq!(
        text(
            mount
                .call(
                    request("folders", &[], Err(AuthFailure::Invalid)),
                    deadline()
                )
                .await
        ),
        "unavailable",
        "host-music acts for no one in a call bound to no one"
    );
    assert!(library.asked.lock().unwrap().is_empty());
    let track = WorkId::new().to_string();
    for path in ["stream", "cover", "large"] {
        assert_eq!(
            mount
                .call(
                    request(path, &[("id", &track)], Err(AuthFailure::Invalid)),
                    deadline()
                )
                .await,
            Err(ApiMountError::BadGuest),
            "{path}: no media, artwork or long body to no one"
        );
    }
}
