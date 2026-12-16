// SPDX-License-Identifier: AGPL-3.0-only
//
// Plugins' API mounts through the server's edge: which credentials bind a
// request to whom, what never reaches the plugin, and the tracks a mount
// asks the server to send, with ranges. The OpenSubsonic cases load the
// first-party plugin when it's built (`cargo xtask plugin-build
// noflex-opensubsonic`) and skip otherwise.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::Arc,
};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
    routing::get,
};
use noflex_auth::{LoginThrottle, generate_api_key, hash_api_key};
use noflex_core::{LibraryId, MediaFileId, UserId, WorkId, WorkKind};
use noflex_graphql::{MusicApi, PlayQueueHub};
use noflex_plugin_host::{EngineConfig, PluginGrant, PluginGrants, PluginId, PluginRegistry};
use noflex_server::{api_mounts::ApiMounts, stream::AudioCache, traffic::PeerAddr};
use noflex_storage::{
    Storage,
    domain::{ApiKeyScope, Edition, Library, LibraryKind, MediaFile, User, UserRestrictions, Work},
};
use noflex_storage_turso::TursoStore;
use serde_json::Value;
use time::OffsetDateTime;
use tower::ServiceExt as _;

fn ffmpeg(args: &[&str]) {
    let status = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-v", "error", "-y"])
        .args(args)
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "ffmpeg {args:?} failed");
}

fn opensubsonic_wasm() -> Option<PathBuf> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../plugins/noflex-opensubsonic/target/wasm32-wasip3/release/noflex_opensubsonic.wasm",
    );
    path.is_file().then_some(path)
}

fn work(library: LibraryId, kind: WorkKind, title: &str, parent: Option<WorkId>) -> Work {
    let now = OffsetDateTime::now_utc();
    Work {
        id: WorkId::new(),
        kind,
        parent_id: parent,
        library_id: library,
        title: title.into(),
        sort_title: title.to_lowercase(),
        year: Some(2024),
        release_date: None,
        overview: None,
        external_ids: vec![],
        index_number: Some(1),
        index_end: None,
        parent_index: Some(1),
        metadata_status: noflex_core::MetadataStatus::Unconfirmed,
        tagline: None,
        original_title: None,
        community_rating: None,
        locked_fields: vec![],
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    }
}

struct Fixture {
    dir: PathBuf,
    store: Arc<TursoStore>,
    registry: Arc<PluginRegistry>,
    app: Router,
    track: WorkId,
    listener: UserId,
    source_len: u64,
    full_key: String,
    music_key: String,
    revoked_key: String,
    other_user_key: String,
}

/// A listener with a one-track music library made by ffmpeg, keys of
/// every kind, a second listener who can't see the library, and the
/// server's edge in front of a stand-in for every other route.
async fn fixture(plugin: &std::path::Path, id: &str, prefix: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("noflex-mount-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let source = dir.join("tone.flac");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=44100:duration=3",
        "-ac",
        "2",
        "-c:a",
        "flac",
        source.to_str().expect("utf-8 path"),
    ]);
    let probe = noflex_scanner::ffprobe::probe_media_file(&source, None)
        .await
        .expect("probe");

    let store = Arc::new(TursoStore::open_temp().await.expect("store"));
    store.migrate().await.expect("migrate");
    let library = Library {
        id: LibraryId::new(),
        name: "Music".into(),
        kind: LibraryKind::Music,
        paths: vec![dir.to_string_lossy().into_owned()],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let user = |name: &str| User {
        id: UserId::new(),
        username: name.into(),
        display_name: None,
        password_hash: String::new(),
        is_admin: false,
        role: noflex_core::UserRole::User,
        created_at: OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    };
    let listener = user("listener");
    let stranger = user("stranger");
    store.upsert_user(&listener).await.expect("listener");
    store.upsert_user(&stranger).await.expect("stranger");
    store
        .grant_library_access(listener.id, library.id)
        .await
        .expect("access");
    let artist = work(library.id, WorkKind::Artist, "Band", None);
    let album = work(library.id, WorkKind::Album, "Album", Some(artist.id));
    let track = work(library.id, WorkKind::Track, "Tone", Some(album.id));
    for w in [&artist, &album, &track] {
        store.upsert_work(w).await.expect("work");
    }
    let edition = store
        .upsert_edition(&Edition {
            id: noflex_core::EditionId::new(),
            work_id: track.id,
            name: "Default".into(),
            runtime_ms: Some(3_000),
            chapters: vec![],
            chapters_source: Default::default(),
        })
        .await
        .expect("edition");
    let source_len = std::fs::metadata(&source).expect("source").len();
    store
        .upsert_media_file(&MediaFile {
            id: MediaFileId::new(),
            edition_id: edition,
            path: source.to_string_lossy().into_owned(),
            part_index: 0,
            size_bytes: source_len,
            mtime: OffsetDateTime::now_utc(),
            container: probe.container.clone(),
            probe: serde_json::to_value(&probe).expect("probe json").into(),
            subtitle_tracks: vec![],
        })
        .await
        .expect("file");

    let key = |user: UserId, scope: ApiKeyScope| {
        let store = store.clone();
        async move {
            let key = generate_api_key().unwrap();
            let row = store
                .create_api_key(user, "app", &hash_api_key(&key), scope)
                .await
                .expect("key");
            (key, row.id)
        }
    };
    let (full_key, _) = key(listener.id, ApiKeyScope::Full).await;
    let (music_key, _) = key(listener.id, ApiKeyScope::Music).await;
    let (revoked_key, revoked) = key(listener.id, ApiKeyScope::Music).await;
    store.revoke_api_key(revoked).await.expect("revoke");
    let (other_user_key, _) = key(stranger.id, ApiKeyScope::Music).await;

    let grants = Arc::new(PluginGrants::load(store.clone()).await.expect("grants"));
    let registry = PluginRegistry::new(
        noflex_plugin_host::build_engine(&EngineConfig::default()).expect("engine"),
    )
    .expect("registry")
    .with_storage(store.clone())
    .with_grants(grants)
    .with_music_service(Arc::new(MusicApi::new(
        store.clone(),
        None,
        Arc::new(PlayQueueHub::default()),
    )));
    registry.load_from(plugin).expect("load the plugin");
    let registry = Arc::new(registry);
    registry
        .set_grant(
            &PluginId(id.into()),
            PluginGrant::ApiMounts {
                prefixes: vec![prefix.into()],
            },
        )
        .await
        .expect("grant");
    let mounts = Arc::new(ApiMounts {
        registry: registry.clone(),
        storage: store.clone(),
        throttle: Arc::new(LoginThrottle::default()),
        audio: Some(AudioCache::new(dir.join("audio"), 1 << 30, "ffmpeg".into())),
        image_cache_dir: dir.join("images"),
    });
    let app = Router::new()
        .route("/{*rest}", get(|| async { "the server's own" }))
        .layer(axum::middleware::from_fn_with_state(
            mounts,
            noflex_server::api_mounts::route,
        ));
    Fixture {
        dir,
        store,
        registry,
        app,
        track: track.id,
        listener: listener.id,
        source_len,
        full_key,
        music_key,
        revoked_key,
        other_user_key,
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    async fn send(&self, request: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let body = to_bytes(response.into_body(), 64 << 20).await.unwrap();
        (status, headers, body.to_vec())
    }

    /// `uri` from `peer`, as the server's listener records it.
    async fn get_from(&self, uri: &str, peer: IpAddr) -> (StatusCode, Vec<u8>) {
        let mut request = Request::get(uri).body(Body::empty()).unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(PeerAddr(SocketAddr::new(peer, 4000))));
        let (status, _, body) = self.send(request).await;
        (status, body)
    }

    async fn json(&self, uri: &str) -> Value {
        let (status, body) = self.get_from(uri, LOCAL).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        serde_json::from_slice::<Value>(&body).expect("json")["subsonic-response"].clone()
    }
}

const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));

fn error_code(response: &Value) -> Option<i64> {
    (response["status"] == "failed").then(|| response["error"]["code"].as_i64().unwrap())
}

#[tokio::test]
async fn only_an_api_key_signs_a_subsonic_app_in() {
    let Some(wasm) = opensubsonic_wasm() else {
        eprintln!("skipping: build the plugin with `cargo xtask plugin-build noflex-opensubsonic`");
        return;
    };
    let f = fixture(&wasm, "opensubsonic", "rest").await;
    let ping = |auth: &str| format!("/rest/ping.view?v=1.16.1&c=test&f=json{auth}");

    let missing = f.json(&ping("")).await;
    assert_eq!(error_code(&missing), Some(10));

    for legacy in [
        "&u=listener&p=secret",
        "&u=listener&t=abc&s=salt",
        "&u=listener&p=enc:73",
    ] {
        let refused = f.json(&ping(legacy)).await;
        assert_eq!(error_code(&refused), Some(42), "{legacy}");
        assert!(
            refused["error"]["helpUrl"]
                .as_str()
                .is_some_and(|url| url.starts_with("https://")),
            "an app is told where keys are made"
        );
    }
    let with_user = f
        .json(&ping(&format!("&u=listener&apiKey={}", f.music_key)))
        .await;
    assert_eq!(error_code(&with_user), Some(43));
    let unknown = f
        .json(&ping(&format!("&apiKey={}", generate_api_key().unwrap())))
        .await;
    assert_eq!(error_code(&unknown), Some(44));
    let revoked = f.json(&ping(&format!("&apiKey={}", f.revoked_key))).await;
    assert_eq!(error_code(&revoked), Some(44));

    for key in [&f.music_key, &f.full_key] {
        let ok = f.json(&ping(&format!("&apiKey={key}"))).await;
        assert_eq!(ok["status"], "ok");
        assert_eq!(ok["openSubsonic"], true);
        let info = f
            .json(&format!("/rest/tokenInfo?f=json&apiKey={key}"))
            .await;
        assert_eq!(info["tokenInfo"]["username"], "listener");
    }

    // XML by default, still HTTP 200 when refusing.
    let (status, body) = f.get_from("/rest/ping?u=listener&p=x", LOCAL).await;
    assert_eq!(status, StatusCode::OK);
    let xml = String::from_utf8(body).unwrap();
    assert!(
        xml.contains(r#"status="failed""#) && xml.contains(r#"code="42""#),
        "{xml}"
    );

    // A form body signs in as a query does.
    let form = Request::post("/rest/getMusicFolders.view")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!("f=json&c=test&apiKey={}", f.music_key)))
        .unwrap();
    let (status, _, body) = f.send(form).await;
    assert_eq!(status, StatusCode::OK);
    let folders: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        folders["subsonic-response"]["musicFolders"]["musicFolder"][0]["name"],
        "Music"
    );

    // Someone who can't see the library sees no folders.
    let theirs = f
        .json(&format!(
            "/rest/getMusicFolders?f=json&apiKey={}",
            f.other_user_key
        ))
        .await;
    assert!(
        theirs["musicFolders"]["musicFolder"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "{theirs}"
    );
    let track = f
        .json(&format!(
            "/rest/getSong?f=json&id={}&apiKey={}",
            f.track, f.other_user_key
        ))
        .await;
    assert_eq!(error_code(&track), Some(70));
}

#[tokio::test]
async fn guessing_keys_locks_the_guesser_out_even_with_a_good_one() {
    let Some(wasm) = opensubsonic_wasm() else {
        eprintln!("skipping: build the plugin with `cargo xtask plugin-build noflex-opensubsonic`");
        return;
    };
    let f = fixture(&wasm, "opensubsonic", "rest").await;
    let guesser = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7));
    let code = |body: Vec<u8>| {
        error_code(&serde_json::from_slice::<Value>(&body).unwrap()["subsonic-response"])
    };
    for _ in 0..8 {
        let guess = format!("/rest/ping?f=json&apiKey={}", generate_api_key().unwrap());
        let (status, body) = f.get_from(&guess, guesser).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(code(body), Some(44));
    }
    let good = format!("/rest/ping?f=json&apiKey={}", f.music_key);
    let (_, body) = f.get_from(&good, guesser).await;
    assert_eq!(code(body), Some(44), "the guesser is locked out");
    let (_, body) = f.get_from(&good, LOCAL).await;
    assert_eq!(code(body), None, "everyone else isn't");
    // Passwords aren't guesses here: they never lock a client out.
    for _ in 0..8 {
        let (_, body) = f.get_from("/rest/ping?f=json&u=a&p=b", LOCAL).await;
        assert_eq!(code(body), Some(42));
    }
    let (_, body) = f.get_from(&good, LOCAL).await;
    assert_eq!(code(body), None);
}

#[tokio::test]
async fn a_track_is_sent_with_ranges_as_stored_or_encoded() {
    let Some(wasm) = opensubsonic_wasm() else {
        eprintln!("skipping: build the plugin with `cargo xtask plugin-build noflex-opensubsonic`");
        return;
    };
    let f = fixture(&wasm, "opensubsonic", "rest").await;
    let key = &f.music_key;
    let ranged = |uri: String, range: &str| {
        Request::get(uri)
            .header(header::RANGE, range)
            .body(Body::empty())
            .unwrap()
    };

    let (status, headers, body) = f
        .send(ranged(
            format!("/rest/stream?id={}&apiKey={key}", f.track),
            "bytes=0-99",
        ))
        .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body.len(), 100);
    assert_eq!(
        headers[header::CONTENT_RANGE],
        format!("bytes 0-99/{}", f.source_len)
    );
    assert_eq!(&body[..4], b"fLaC", "the file as stored");

    let (status, headers, body) = f
        .send(ranged(
            format!("/rest/download.view?id={}&apiKey={key}", f.track),
            "bytes=4-",
        ))
        .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body.len() as u64, f.source_len - 4);
    assert_eq!(headers[header::CONTENT_DISPOSITION], "attachment");

    // An encode is made once, then served with ranges like any file.
    let opus = format!("/rest/stream?id={}&format=opus&apiKey={key}", f.track);
    let (status, headers, whole) = f
        .send(Request::get(&opus).body(Body::empty()).unwrap())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "audio/ogg");
    assert_eq!(&whole[..4], b"OggS");
    let (status, _, tail) = f.send(ranged(opus.clone(), "bytes=10-19")).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(tail, whole[10..20]);

    let mp3 = format!(
        "/rest/stream?id={}&format=mp3&maxBitRate=128&apiKey={key}",
        f.track
    );
    let (status, headers, body) = f
        .send(Request::get(&mp3).body(Body::empty()).unwrap())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "audio/mpeg");
    let served = f.dir.join("served.mp3");
    std::fs::write(&served, &body).unwrap();
    let probe = noflex_scanner::ffprobe::probe_media_file(&served, None)
        .await
        .expect("an MP3 that decodes");
    assert_eq!(probe.audio[0].codec, "mp3");
    assert_eq!(
        probe.audio[0].bit_rate,
        Some(128_000),
        "the requested maxBitRate"
    );

    // `transcodeOffset`: an encode asked for from 2 s in starts there.
    let (status, _, late) = f
        .send(
            Request::get(format!("{mp3}&timeOffset=2"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let served = f.dir.join("late.mp3");
    std::fs::write(&served, &late).unwrap();
    let late = noflex_scanner::ffprobe::probe_media_file(&served, None)
        .await
        .expect("an MP3 that decodes");
    let (whole, late) = (
        probe.duration_ms.unwrap_or_default(),
        late.duration_ms.unwrap_or_default(),
    );
    assert!(
        whole.abs_diff(late + 2_000) < 300,
        "3 s whole, about 1 s from 2 s in: {whole} and {late} ms"
    );

    // Nobody else's key sends the track: the app hears it isn't there.
    let (status, headers, body) = f
        .send(
            Request::get(format!(
                "/rest/stream?id={}&apiKey={}",
                f.track, f.other_user_key
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/xml; charset=utf-8");
    assert!(String::from_utf8(body).unwrap().contains(r#"code="70""#));

    // Off once the grant goes: the path is the server's again.
    f.registry
        .set_grant(
            &PluginId("opensubsonic".into()),
            PluginGrant::ApiMounts { prefixes: vec![] },
        )
        .await
        .unwrap();
    let (status, body) = f.get_from(&format!("/rest/ping?apiKey={key}"), LOCAL).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"the server's own");
}

#[tokio::test]
async fn a_numeric_bitrate_respects_the_listeners_policy_even_when_encoding_is_disabled() {
    let Some(wasm) = opensubsonic_wasm() else {
        eprintln!("skipping: build the plugin with `cargo xtask plugin-build noflex-opensubsonic`");
        return;
    };
    let f = fixture(&wasm, "opensubsonic", "rest").await;
    let stream = format!("/rest/stream?id={}&apiKey={}", f.track, f.music_key);
    let mut policy = UserRestrictions::unrestricted(f.listener);
    policy.max_stream_bitrate_bps = Some(127_000);
    f.store.set_user_restrictions(&policy).await.unwrap();
    let mp3 = format!("{stream}&format=mp3&maxBitRate=320");
    let (status, body) = f.get_from(&mp3, LOCAL).await;
    assert_eq!(status, StatusCode::OK);
    let served = f.dir.join("capped.mp3");
    std::fs::write(&served, body).unwrap();
    let probe = noflex_scanner::ffprobe::probe_media_file(&served, None)
        .await
        .unwrap();
    assert_eq!(probe.audio[0].bit_rate, Some(112_000));

    policy.max_concurrent_transcodes = Some(0);
    f.store.set_user_restrictions(&policy).await.unwrap();
    for uri in [mp3, format!("{stream}&format=raw")] {
        let (status, _) = f.get_from(&uri, LOCAL).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "no fallback to the uncapped file"
        );
    }
}

#[tokio::test]
async fn credentials_never_reach_the_plugin_and_a_form_adds_to_the_query() {
    let Some(wasm) = super::fixtures::wasm("api-mount") else {
        eprintln!("skipping: could not build the API mount fixture");
        return;
    };
    let f = fixture(&wasm, "fixture-api-mount", "fixture").await;
    let request = Request::post(format!(
        "/fixture/whoami?a=1&key={}&password=hunter2&a=2",
        f.music_key
    ))
    .header(
        header::CONTENT_TYPE,
        "application/x-www-form-urlencoded; charset=utf-8",
    )
    .body(Body::from("b=3&password=again"))
    .unwrap();
    let (status, headers, body) = f.send(request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        String::from_utf8(body).unwrap(),
        r#"conflicting POST [("a", "1"), ("a", "2"), ("b", "3")]"#,
        "the key beside a refused field binds no one, and neither reaches it"
    );
    let (_, body) = f
        .get_from(&format!("/fixture/whoami?key={}", f.music_key), LOCAL)
        .await;
    assert_eq!(String::from_utf8(body).unwrap(), "listener GET []");
    let (_, body) = f.get_from("/fixture/whoami?password=x", LOCAL).await;
    assert_eq!(String::from_utf8(body).unwrap(), "unsupported GET []");
    let head = Request::head(format!("/fixture/whoami?key={}", f.music_key))
        .body(Body::empty())
        .unwrap();
    let (status, _, body) = f.send(head).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_empty());
    let (status, body) = f.get_from("/elsewhere/whoami", LOCAL).await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, b"the server's own".as_slice())
    );
}
