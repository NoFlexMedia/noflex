// SPDX-License-Identifier: AGPL-3.0-only
//
// Music and photo libraries. Music is scanned from real files the dev
// shell's ffmpeg encodes with tags, so albums are filed by what the tags say;
// untagged files fall back to their paths.

use std::{path::Path, process::Command};

use noflex_core::{TagTarget, WorkId, WorkKind};
use noflex_scanner::{FilesystemScanner, ScanSummary, slugify};
use noflex_storage::{
    Storage,
    domain::{LibraryKind, Work},
    music::{AlbumType, CreditRole},
    query::ListWorksQuery,
};

mod common;

fn key(kind: &str, library: uuid::Uuid, relative: &str) -> String {
    format!("fs:{kind}:{library}:{}", slugify(relative))
}

#[tokio::test]
async fn music_builds_artist_album_track_hierarchy() {
    let h = common::build(LibraryKind::Music).await;
    common::touch(
        &h.lib_root,
        "Miles Davis/Kind of Blue/01 - So What.flac",
        b"audio-one",
    );
    common::touch(
        &h.lib_root,
        "Miles Davis/Kind of Blue/02 - Freddie Freeloader.MP3",
        b"audio-two",
    );
    common::touch(&h.lib_root, "Miles Davis/Kind of Blue/cover.jpg", b"cover");

    let scanner = FilesystemScanner::new(h.storage.clone());
    assert_eq!(
        scanner.scan_library(h.library_id).await.expect("scan"),
        ScanSummary {
            added: 2,
            updated: 0,
            removed: 0,
            errored: 0,
        }
    );

    let library = h.library_id.into_uuid();
    let artist = h
        .storage
        .work_by_scan_key(&format!(
            "music:artist:{library}:{}",
            slugify("Miles Davis")
        ))
        .await
        .map(Vec::from_iter)
        .unwrap();
    assert_eq!(artist.len(), 1);
    assert_eq!(artist[0].kind, WorkKind::Artist);

    let album = h
        .storage
        .work_by_scan_key(&format!(
            "music:album:{library}:{}/{}",
            slugify("Miles Davis"),
            slugify("Kind of Blue")
        ))
        .await
        .map(Vec::from_iter)
        .unwrap();
    assert_eq!(album.len(), 1);
    assert_eq!(album[0].kind, WorkKind::Album);
    assert_eq!(album[0].parent_id, Some(artist[0].id));

    let track = h
        .storage
        .work_by_scan_key(&key(
            "track",
            library,
            "Miles Davis/Kind of Blue/01 - So What",
        ))
        .await
        .map(Vec::from_iter)
        .unwrap();
    assert_eq!(track.len(), 1);
    assert_eq!(track[0].kind, WorkKind::Track);
    assert_eq!(track[0].parent_id, Some(album[0].id));
    assert_eq!(track[0].index_number, Some(1));
    let editions = h.storage.editions_for_work(track[0].id).await.unwrap();
    assert_eq!(editions.len(), 1);
    assert_eq!(editions[0].name, "Default");
    assert!(
        h.storage
            .editions_for_work(album[0].id)
            .await
            .unwrap()
            .is_empty()
    );

    assert_eq!(
        scanner.scan_library(h.library_id).await.expect("rescan"),
        ScanSummary::default()
    );
    common::unlink(
        &h.lib_root,
        "Miles Davis/Kind of Blue/02 - Freddie Freeloader.MP3",
    );
    assert_eq!(
        scanner.scan_library(h.library_id).await.expect("prune"),
        ScanSummary {
            removed: 1,
            ..Default::default()
        }
    );
}

#[tokio::test]
async fn photos_create_one_playable_work_per_supported_file() {
    let h = common::build(LibraryKind::Photos).await;
    common::touch(
        &h.lib_root,
        "Trips/2024-06-12_Beach_Sunset.HEIC",
        b"photo-one",
    );
    common::touch(&h.lib_root, "Trips/Portrait.jpeg", b"photo-two");
    common::touch(&h.lib_root, "Trips/movie.mp4", b"decoy");

    let scanner = FilesystemScanner::new(h.storage.clone());
    let summary = scanner.scan_library(h.library_id).await.expect("scan");
    assert_eq!(summary.added, 2);
    assert_eq!(summary.errored, 0);

    let photo = h
        .storage
        .work_by_scan_key(&key(
            "photo",
            h.library_id.into_uuid(),
            "Trips/2024-06-12_Beach_Sunset",
        ))
        .await
        .map(Vec::from_iter)
        .unwrap();
    assert_eq!(photo.len(), 1);
    assert_eq!(photo[0].kind, WorkKind::Photo);
    assert_eq!(photo[0].title, "2024-06-12 Beach Sunset");
    assert_eq!(photo[0].year, Some(2024));
    assert_eq!(photo[0].release_date.as_deref(), Some("2024-06-12"));
    let editions = h.storage.editions_for_work(photo[0].id).await.unwrap();
    assert_eq!(editions.len(), 1);
    let files = h
        .storage
        .media_files_for_edition(editions[0].id)
        .await
        .unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].container.as_deref(), Some("heic"));
}

/// Encode a second of tone at `path` with `tags`; the extension picks FLAC
/// (Vorbis comments) or MP3 (ID3).
fn encode(path: &Path, tags: &[(&str, &str)]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(["-f", "lavfi", "-i", "sine=f=440:d=1:sample_rate=48000"]);
    for (key, value) in tags {
        cmd.args(["-metadata", &format!("{key}={value}")]);
    }
    match path.extension().unwrap().to_str().unwrap() {
        "mp3" => cmd.args(["-c:a", "libmp3lame", "-b:a", "64k"]),
        _ => cmd.args(["-c:a", "flac", "-sample_fmt", "s16"]),
    };
    let status = cmd.arg(path).status().expect("ffmpeg runs");
    assert!(status.success(), "ffmpeg encoded {path:?}");
}

async fn by_key(storage: &dyn Storage, key: &str) -> Work {
    let found: Vec<_> = storage
        .work_by_scan_key(key)
        .await
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(found.len(), 1, "one work at {key}");
    found.into_iter().next().unwrap()
}

async fn children(storage: &dyn Storage, parent: WorkId) -> Vec<Work> {
    let mut works = storage
        .list_works(&ListWorksQuery {
            parent: Some(parent),
            limit: 100,
            ..Default::default()
        })
        .await
        .unwrap()
        .items;
    works.sort_by_key(|w| (w.parent_index, w.index_number));
    works
}

#[tokio::test]
async fn tags_file_a_two_disc_album_and_credit_its_performers() {
    let h = common::build(LibraryKind::Music).await;
    let album = [
        ("album", "Random Access Memories"),
        ("album_artist", "Daft Punk"),
        ("date", "2013-05-17"),
        ("genre", "Electronic;Disco"),
        (
            "MUSICBRAINZ_ALBUMID",
            "5000a285-b67e-4cfc-b54b-2b98f1810d2e",
        ),
        ("RELEASETYPE", "album"),
    ];
    let mut first = album.to_vec();
    first.extend([
        ("title", "Give Life Back to Music"),
        ("artist", "Daft Punk"),
        ("track", "1/8"),
        ("disc", "1/2"),
    ]);
    let mut second = album.to_vec();
    second.extend([
        ("title", "Get Lucky"),
        ("artist", "Daft Punk feat. Pharrell Williams & Nile Rodgers"),
        ("track", "1/5"),
        ("disc", "2/2"),
        ("REPLAYGAIN_TRACK_GAIN", "-9.10 dB"),
    ]);
    // Files filed by a ripper under its own folder names.
    encode(&h.lib_root.join("rips/RAM/CD1/01.flac"), &first);
    encode(&h.lib_root.join("rips/RAM/CD2/01.flac"), &second);

    let summary = FilesystemScanner::new(h.storage.clone())
        .scan_library(h.library_id)
        .await
        .expect("scan");
    assert_eq!((summary.added, summary.errored), (2, 0));

    let library = h.library_id.into_uuid();
    let storage = h.storage.as_ref();
    // Album artist and performer on the same new file are one artist.
    let artists = storage
        .list_works(&ListWorksQuery {
            library: Some(h.library_id),
            kinds: vec![WorkKind::Artist],
            recursive: true,
            limit: 100,
            ..Default::default()
        })
        .await
        .unwrap()
        .items;
    let named = |name: &str| artists.iter().filter(|a| a.title == name).count();
    assert_eq!(named("Daft Punk"), 1, "{artists:?}");
    let artist = by_key(
        storage,
        &format!("music:artist:{library}:{}", slugify("Daft Punk")),
    )
    .await;
    assert_eq!(
        (artist.kind, artist.title.as_str()),
        (WorkKind::Artist, "Daft Punk")
    );
    let albums = children(storage, artist.id).await;
    assert_eq!(albums.len(), 1, "both discs are one album");
    let album = &albums[0];
    assert_eq!(album.title, "Random Access Memories");
    assert_eq!(album.year, Some(2013));
    assert!(
        album
            .external_ids
            .iter()
            .any(|id| id.namespace == "musicbrainz-release")
    );

    let tracks = children(storage, album.id).await;
    let placed: Vec<_> = tracks
        .iter()
        .map(|t| (t.parent_index, t.index_number, t.title.as_str()))
        .collect();
    assert_eq!(
        placed,
        [
            (Some(1), Some(1), "Give Life Back to Music"),
            (Some(2), Some(1), "Get Lucky")
        ]
    );

    let info = storage.music_albums(&[album.id]).await.unwrap();
    assert_eq!(info[&album.id].album_type, AlbumType::Album);
    assert!(!info[&album.id].compilation);

    let lucky = &tracks[1];
    let track = &storage.music_tracks(&[lucky.id]).await.unwrap()[&lucky.id];
    assert_eq!(track.disc_total, Some(2));
    assert_eq!(track.replay_gain.track_gain_db, Some(-9.1));
    let credits = &storage.track_artists(&[lucky.id]).await.unwrap()[&lucky.id];
    let mut named = Vec::new();
    for credit in credits {
        let work = storage.get_work(credit.artist).await.unwrap().unwrap();
        named.push((work.title, credit.role));
    }
    assert_eq!(
        named,
        [
            ("Daft Punk".to_string(), CreditRole::Main),
            ("Pharrell Williams".to_string(), CreditRole::Featured),
            ("Nile Rodgers".to_string(), CreditRole::Featured),
        ]
    );

    let genres: Vec<_> = storage
        .tag_assignments_for_target(TagTarget::Work(album.id))
        .await
        .unwrap()
        .into_iter()
        .filter(|a| a.tag.namespace == "genre")
        .map(|a| a.tag.display)
        .collect();
    assert_eq!(genres.len(), 2, "{genres:?}");
}

#[tokio::test]
async fn compilations_file_under_various_artists() {
    let h = common::build(LibraryKind::Music).await;
    for (n, artist) in [(1, "Artist One"), (2, "Artist Two")] {
        encode(
            &h.lib_root.join(format!("Now 99/0{n}.mp3")),
            &[
                ("album", "Now 99"),
                ("artist", artist),
                ("title", &format!("Song {n}")),
                ("track", &n.to_string()),
                ("TCMP", "1"),
            ],
        );
    }
    FilesystemScanner::new(h.storage.clone())
        .scan_library(h.library_id)
        .await
        .expect("scan");

    let library = h.library_id.into_uuid();
    let storage = h.storage.as_ref();
    let various = by_key(
        storage,
        &format!("music:artist:{library}:{}", slugify("Various Artists")),
    )
    .await;
    let albums = children(storage, various.id).await;
    assert_eq!(albums.len(), 1);
    let info = &storage.music_albums(&[albums[0].id]).await.unwrap()[&albums[0].id];
    assert!(info.compilation);
    assert_eq!(info.album_type, AlbumType::Compilation);
    // Each performer is an artist of their own, holding no album.
    let one = by_key(
        storage,
        &format!("music:artist:{library}:{}", slugify("Artist One")),
    )
    .await;
    assert!(children(storage, one.id).await.is_empty());
}

#[tokio::test]
async fn a_retagged_track_moves_and_empties_its_old_album() {
    let h = common::build(LibraryKind::Music).await;
    let path = h.lib_root.join("Band/Demo/01.flac");
    encode(
        &path,
        &[("album", "Demos"), ("artist", "Band"), ("title", "One")],
    );
    let scanner = FilesystemScanner::new(h.storage.clone());
    scanner.scan_library(h.library_id).await.expect("scan");
    let library = h.library_id.into_uuid();
    let demos = format!(
        "music:album:{library}:{}/{}",
        slugify("Band"),
        slugify("Demos")
    );
    by_key(h.storage.as_ref(), &demos).await;

    // A different length makes the rescan see a change.
    std::thread::sleep(std::time::Duration::from_millis(10));
    encode(
        &path,
        &[
            ("album", "Debut"),
            ("artist", "Band"),
            ("title", "One (Album Version)"),
            ("comment", "retagged"),
        ],
    );
    let summary = scanner.scan_library(h.library_id).await.expect("rescan");
    assert_eq!(summary.updated, 1);
    assert!(
        h.storage.work_by_scan_key(&demos).await.unwrap().is_none(),
        "the emptied album is gone"
    );
    let debut = by_key(
        h.storage.as_ref(),
        &format!(
            "music:album:{library}:{}/{}",
            slugify("Band"),
            slugify("Debut")
        ),
    )
    .await;
    let tracks = children(h.storage.as_ref(), debut.id).await;
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].title, "One (Album Version)");
}

#[tokio::test]
async fn a_rescan_keeps_music_edited_by_hand() {
    use noflex_core::{MetadataStatus, WorkField};
    use noflex_storage::{
        music::{MusicAlbum, TrackArtist},
        store::atomic,
    };

    let h = common::build(LibraryKind::Music).await;
    let path = h.lib_root.join("Band/Debut/01.flac");
    let tags = |comment| {
        [
            ("album", "Debut"),
            ("album_artist", "Band"),
            ("artist", "Band"),
            ("title", "One"),
            ("track", "1"),
            ("label", "Tagged Label"),
            ("catalognumber", "TAG-1"),
            ("RELEASETYPE", "album"),
            ("comment", comment),
        ]
    };
    encode(&path, &tags("first"));
    let scanner = FilesystemScanner::new(h.storage.clone());
    scanner.scan_library(h.library_id).await.expect("scan");
    let storage = h.storage.as_ref();
    let library = h.library_id.into_uuid();
    let band = by_key(
        storage,
        &format!("music:artist:{library}:{}", slugify("Band")),
    )
    .await;
    let mut album = children(storage, band.id).await.remove(0);
    let track = children(storage, album.id).await.remove(0);

    // What `updateMusicAlbum` and `setTrackArtists` write.
    let mut other = album.clone();
    other.id = WorkId::new();
    other.kind = WorkKind::Artist;
    other.parent_id = None;
    other.title = "Someone Else".into();
    other.scan_key = Some(noflex_scanner::music_artist_key(
        h.library_id,
        "Someone Else",
    ));
    other.external_ids = vec![];
    storage.upsert_work(&other).await.unwrap();
    album.parent_id = Some(other.id);
    album.metadata_status = MetadataStatus::UserEdited;
    album.locked_fields = vec![
        WorkField::AlbumType,
        WorkField::Label,
        WorkField::AlbumArtist,
    ];
    let mut edited_track = track.clone();
    edited_track.locked_fields = vec![WorkField::Artists];
    let mut row = storage.music_tracks(&[track.id]).await.unwrap()[&track.id].clone();
    row.artist_credit = "Someone Else".into();
    let edited = album.clone();
    let other_id = other.id;
    atomic(storage, |tx| {
        Box::pin(async move {
            tx.upsert_work(&edited).await?;
            tx.upsert_work(&edited_track).await?;
            tx.set_music_album(
                edited.id,
                &MusicAlbum {
                    artist_credit: "Someone Else".into(),
                    album_type: AlbumType::Single,
                    album_type_tagged: true,
                    label: Some("Edited Label".into()),
                    catalog_number: Some("TAG-1".into()),
                    ..Default::default()
                },
            )
            .await?;
            tx.set_music_track(
                &row,
                &[TrackArtist {
                    artist: other_id,
                    role: CreditRole::Main,
                }],
            )
            .await?;
            Ok(())
        })
    })
    .await
    .unwrap();

    // Retagged: a different length makes the rescan see a change.
    std::thread::sleep(std::time::Duration::from_millis(10));
    let mut retagged = tags("second").to_vec();
    retagged.retain(|(key, _)| *key != "catalognumber");
    retagged.push(("catalognumber", "TAG-2"));
    encode(&path, &retagged);
    let summary = scanner.scan_library(h.library_id).await.expect("rescan");
    assert_eq!(summary.updated, 1);

    let album_now = storage.get_work(album.id).await.unwrap().unwrap();
    assert_eq!(album_now.parent_id, Some(other.id), "the album stays moved");
    let info = &storage.music_albums(&[album.id]).await.unwrap()[&album.id];
    assert_eq!(info.artist_credit, "Someone Else");
    assert_eq!(info.album_type, AlbumType::Single);
    assert_eq!(info.label.as_deref(), Some("Edited Label"));
    assert_eq!(
        info.catalog_number.as_deref(),
        Some("TAG-2"),
        "what wasn't edited follows the tags"
    );
    let credits = &storage.track_artists(&[track.id]).await.unwrap()[&track.id];
    assert_eq!(
        credits.iter().map(|c| c.artist).collect::<Vec<_>>(),
        [other.id]
    );
    assert_eq!(
        storage.music_tracks(&[track.id]).await.unwrap()[&track.id].artist_credit,
        "Someone Else"
    );
}
