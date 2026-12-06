// SPDX-License-Identifier: AGPL-3.0-only

//! Conformance for the storage saver and multi-frame captures: how an asset
//! is kept, discarding and restoring originals with the quota following,
//! and captures that arrive as separate uploads put together.

use noflex_core::{AlbumId, LibraryId, MediaFileId, UserId, WorkId};
use time::{Duration, OffsetDateTime};

use super::{asset_from, checksum, make_photo_library, make_upload, make_user};
use crate::{
    photo_locked::SealedUnder,
    photo_saver::{
        Optimization, PhotoCommit, PhotoFile, PhotoFileOrigin, PhotoFileRole, PhotoKeptReason,
    },
    photo_sharing::PhotoScope,
    photos::{
        Derivation, NewPhotoAsset, PhotoDerivative, PhotoDerivativeKind, PhotoFidelity, PhotoMedia,
        PhotoPolicy, UploadStart,
    },
    store::Storage,
};

pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    fidelity_resolves_from_the_asset_up(store).await;
    originals_go_after_their_grace_and_come_back_on_upload(store).await;
    captures_that_arrive_apart_are_put_together(store).await;
    cut_out_clips_get_a_copy_to_play(store).await;
    originals_stay_while_only_they_hold_the_capture(store).await;
    a_clip_kept_only_as_its_copy_joins_its_still(store).await;
    a_discarded_clip_is_still_had(store).await;
    stored_paths_name_every_file_and_picture(store).await;
    a_raw_is_never_discarded(store).await;
    why_a_still_keeps_its_original_is_recorded(store).await;
}

/// Record `work`'s pictures as made, with `extracted` cut out of it.
async fn derive(store: &(impl Storage + ?Sized), work: WorkId, extracted: Vec<PhotoFile>) {
    store
        .record_photo_derivation(
            work,
            SealedUnder::Plain,
            &Derivation::Made {
                thumbhash: vec![1, 2, 3],
                derivatives: Vec::new(),
                extracted,
                size: None,
            },
        )
        .await
        .expect("derive");
}

async fn library_for(store: &(impl Storage + ?Sized), name: &str) -> (UserId, LibraryId) {
    let owner = make_user(name, false);
    store.upsert_user(&owner).await.expect("owner");
    let (library, photos) = make_photo_library(owner.id, name);
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");
    (owner.id, library.id)
}

/// Begin `upload` and commit `new` from it.
async fn land(store: &(impl Storage + ?Sized), new: &NewPhotoAsset) -> PhotoCommit {
    let upload = crate::photos::PhotoUpload {
        id: new.media_file.id,
        library_id: new.asset.library_id,
        file_name: new.work.title.clone(),
        size_bytes: new.media_file.size_bytes,
        checksum: new.asset.checksum.clone(),
        device_asset_id: new.asset.device_asset_id.clone(),
        fidelity: new.asset.fidelity_hint,
        taken_at_hint: None,
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    assert!(matches!(
        store
            .begin_photo_upload(&upload, None)
            .await
            .expect("begin"),
        UploadStart::New(_)
    ));
    store
        .commit_photo_upload(upload.id, new)
        .await
        .expect("commit")
}

fn new_asset(
    owner: UserId,
    library: LibraryId,
    seed: u8,
    fidelity: Option<PhotoFidelity>,
) -> NewPhotoAsset {
    let mut upload = make_upload(library, seed, 1000);
    upload.fidelity = fidelity;
    let mut new = asset_from(owner, &upload, 1000);
    new.asset.has_motion = false;
    new.asset.original_discard_at = Some(OffsetDateTime::now_utc() + Duration::days(30));
    new
}

async fn fidelity_of(store: &(impl Storage + ?Sized), work: WorkId) -> PhotoFidelity {
    store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there")
        .fidelity
}

async fn fidelity_resolves_from_the_asset_up<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = library_for(store, "photo-fidelity-owner").await;
    let defaulted = new_asset(owner, library, 40, None);
    let hinted = new_asset(owner, library, 41, Some(PhotoFidelity::Original));
    land(store, &defaulted).await;
    land(store, &hinted).await;
    let defaulted_asset = store
        .get_photo_asset(defaulted.work.id)
        .await
        .expect("get")
        .expect("there");
    assert_eq!(defaulted_asset.fidelity, PhotoFidelity::Optimized);
    assert!(defaulted_asset.original_discard_at.is_some());
    let hinted_asset = store
        .get_photo_asset(hinted.work.id)
        .await
        .expect("get")
        .expect("there");
    assert_eq!(hinted_asset.fidelity, PhotoFidelity::Original);
    assert_eq!(
        hinted_asset.original_discard_at, None,
        "an original kept as original has no discard date"
    );

    // The asset's own fidelity outranks its device folder's.
    let later = OffsetDateTime::now_utc() + Duration::days(7);
    let changed = store
        .set_photo_fidelity(
            library,
            &[hinted.work.id, WorkId::new()],
            Some(PhotoFidelity::Optimized),
            later,
        )
        .await
        .expect("set");
    assert_eq!(changed.len(), 1, "only the library's own assets change");
    assert_eq!(changed[0].fidelity, PhotoFidelity::Optimized);
    assert_eq!(changed[0].fidelity_override, Some(PhotoFidelity::Optimized));
    assert!(changed[0].original_discard_at.is_some());

    // Kept as original again during the grace period: the original stays.
    let kept = store
        .set_photo_fidelity(
            library,
            &[hinted.work.id],
            Some(PhotoFidelity::Original),
            later,
        )
        .await
        .expect("set");
    assert_eq!(kept[0].original_discard_at, None);

    // An album's rule comes after the asset's own, before its device
    // folder's; where albums disagree, originals win.
    let now = OffsetDateTime::now_utc();
    let album = |title: &str, fidelity| crate::photo_sharing::PhotoAlbum {
        id: AlbumId::new(),
        owner_id: owner,
        title: title.into(),
        description: None,
        cover_work_id: None,
        fidelity: Some(fidelity),
        created_at: now,
        updated_at: now,
        item_count: 0,
        member_count: 0,
    };
    let keepers = album("Keepers", PhotoFidelity::Original);
    let saver = album("Screenshots", PhotoFidelity::Optimized);
    for album in [&keepers, &saver] {
        store.create_photo_album(album).await.expect("album");
        store
            .add_photo_album_items(album.id, owner, &[defaulted.work.id], now)
            .await
            .expect("add");
    }
    store
        .refresh_photo_fidelity(library, later)
        .await
        .expect("refresh");
    let kept = store
        .get_photo_asset(defaulted.work.id)
        .await
        .expect("get")
        .expect("there");
    assert_eq!(kept.fidelity, PhotoFidelity::Original);
    assert_eq!(
        kept.original_discard_at, None,
        "an album keeping it keeps its original"
    );
    store
        .set_photo_fidelity(
            library,
            &[defaulted.work.id],
            Some(PhotoFidelity::Optimized),
            later,
        )
        .await
        .expect("set");
    assert_eq!(
        fidelity_of(store, defaulted.work.id).await,
        PhotoFidelity::Optimized,
        "its own fidelity outranks its albums'"
    );
    store
        .set_photo_fidelity(library, &[defaulted.work.id], None, later)
        .await
        .expect("clear");
    store.delete_photo_album(keepers.id).await.expect("delete");
    store
        .refresh_photo_fidelity(library, later)
        .await
        .expect("refresh");
    assert_eq!(
        fidelity_of(store, defaulted.work.id).await,
        PhotoFidelity::Optimized,
        "the album left asks for the storage saver"
    );
    store.delete_photo_album(saver.id).await.expect("delete");

    // The library's default governs only what says nothing itself.
    let mut photos = store
        .get_photo_library(library)
        .await
        .expect("get")
        .expect("there");
    photos.default_fidelity = PhotoFidelity::Original;
    store.update_photo_library(&photos).await.expect("update");
    store
        .refresh_photo_fidelity(library, later)
        .await
        .expect("refresh");
    assert_eq!(
        fidelity_of(store, defaulted.work.id).await,
        PhotoFidelity::Original
    );

    // Without leave to keep originals, everything is optimized.
    store
        .set_photo_policy(&PhotoPolicy {
            allow_original: false,
            ..PhotoPolicy::default_for(owner)
        })
        .await
        .expect("policy");
    store
        .refresh_photo_fidelity(library, later)
        .await
        .expect("refresh");
    for work in [defaulted.work.id, hinted.work.id] {
        assert_eq!(fidelity_of(store, work).await, PhotoFidelity::Optimized);
    }
    store.delete_user(owner).await.expect("delete");
}

fn copy_of(original: &PhotoFile, size_bytes: u64) -> PhotoFile {
    let id = MediaFileId::new();
    PhotoFile {
        media_file_id: id,
        work_id: original.work_id,
        role: original.role,
        origin: PhotoFileOrigin::Optimized,
        source_id: Some(original.media_file_id),
        mime: "image/avif".into(),
        width: original.width,
        height: original.height,
        size_bytes,
        path: format!("/photos/derived/{id}"),
        checksum: None,
        verified: false,
    }
}

/// A motion photo kept as its original still has its clip copied, since
/// browsers can't play the HEVC phones cut, even when the clip is cut out
/// after the asset's copies were made.
async fn cut_out_clips_get_a_copy_to_play<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = library_for(store, "photo-clip-owner").await;
    let new = new_asset(owner, library, 70, Some(PhotoFidelity::Original));
    let work = new.work.id;
    land(store, &new).await;
    let listed = |assets: Vec<crate::photos::PhotoAsset>| assets.iter().any(|a| a.work_id == work);
    assert!(
        !listed(
            store
                .photo_assets_to_optimize(500, &[])
                .await
                .expect("list")
        ),
        "a still kept as its original has no copy to make"
    );
    store
        .record_photo_optimization(work, SealedUnder::Plain, &Optimization::Made(Vec::new()))
        .await
        .expect("record");

    let original = store.photo_files(work).await.expect("files")[0].clone();
    let clip_id = MediaFileId::new();
    let clip = PhotoFile {
        media_file_id: clip_id,
        role: PhotoFileRole::Motion,
        origin: PhotoFileOrigin::Extracted,
        source_id: Some(original.media_file_id),
        mime: "video/mp4".into(),
        width: None,
        height: None,
        size_bytes: 200,
        path: format!("/photos/derived/{clip_id}"),
        checksum: None,
        ..original.clone()
    };
    store
        .record_photo_derivation(
            work,
            SealedUnder::Plain,
            &Derivation::Made {
                thumbhash: vec![1, 2, 3],
                derivatives: Vec::new(),
                extracted: vec![clip.clone()],
                size: None,
            },
        )
        .await
        .expect("derive");
    assert!(
        listed(
            store
                .photo_assets_to_optimize(500, &[])
                .await
                .expect("list")
        ),
        "its clip wants a copy"
    );
    let copy = PhotoFile {
        mime: "video/mp4".into(),
        ..copy_of(&clip, 150)
    };
    store
        .record_photo_optimization(work, SealedUnder::Plain, &Optimization::Made(vec![copy]))
        .await
        .expect("record");
    assert!(!listed(
        store
            .photo_assets_to_optimize(500, &[])
            .await
            .expect("list")
    ));
    assert!(
        store
            .photo_originals_due(OffsetDateTime::now_utc() + Duration::days(400), 500, &[])
            .await
            .expect("due")
            .iter()
            .all(|a| a.work_id != work),
        "a clip's copy discards nothing"
    );
    let files = store.photo_files(work).await.expect("files");
    assert_eq!(files.len(), 3, "the still, its clip and the clip's copy");
    store.delete_user(owner).await.expect("delete");
}

async fn originals_go_after_their_grace_and_come_back_on_upload<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = library_for(store, "photo-discard-owner").await;
    let mut new = new_asset(owner, library, 50, None);
    let now = OffsetDateTime::now_utc();
    new.asset.original_discard_at = Some(now + Duration::days(1));
    let work = new.work.id;
    land(store, &new).await;
    let usage = store.photo_usage(library).await.expect("usage");
    assert_eq!((usage.stored_bytes, usage.original_bytes), (1000, 1000));

    let to_optimize = store
        .photo_assets_to_optimize(500, &[])
        .await
        .expect("list");
    assert!(to_optimize.iter().any(|a| a.work_id == work));
    let files = store.photo_files(work).await.expect("files");
    assert_eq!(files.len(), 1);
    let original = files[0].clone();
    assert_eq!(
        (original.role, original.origin, original.checksum.as_deref()),
        (
            PhotoFileRole::Primary,
            PhotoFileOrigin::Upload,
            Some(checksum(50).as_str())
        )
    );
    let copy = copy_of(&original, 300);
    store
        .record_photo_optimization(
            work,
            SealedUnder::Plain,
            &Optimization::Made(vec![copy.clone()]),
        )
        .await
        .expect("record");
    let to_optimize = store
        .photo_assets_to_optimize(500, &[])
        .await
        .expect("list");
    assert!(to_optimize.iter().all(|a| a.work_id != work));
    let usage = store.photo_usage(library).await.expect("usage");
    assert_eq!(
        (usage.stored_bytes, usage.derived_bytes),
        (1000, 300),
        "a copy doesn't count while its original is kept"
    );

    derive(store, work, Vec::new()).await;

    // Not before its grace period ends, nor before its copy is verified.
    assert!(
        store
            .photo_originals_due(now, 10, &[])
            .await
            .expect("due")
            .is_empty()
    );
    let after = now + Duration::days(2);
    let due = store
        .photo_originals_due(after, 500, &[])
        .await
        .expect("due");
    assert!(due.iter().any(|a| a.work_id == work));
    assert!(
        store
            .discard_photo_originals(work, after)
            .await
            .expect("discard")
            .is_empty(),
        "an unverified copy keeps its original"
    );
    store
        .mark_photo_file_verified(copy.media_file_id)
        .await
        .expect("verify");
    let gone = store
        .discard_photo_originals(work, after)
        .await
        .expect("discard");
    assert_eq!(
        gone.iter().map(|f| f.media_file_id).collect::<Vec<_>>(),
        vec![original.media_file_id]
    );
    let asset = store
        .get_photo_asset(work)
        .await
        .expect("get")
        .expect("there");
    assert!(!asset.has_original);
    assert!(
        store
            .photo_original_file(work)
            .await
            .expect("file")
            .is_none()
    );
    let usage = store.photo_usage(library).await.expect("usage");
    assert_eq!(
        (
            usage.stored_bytes,
            usage.original_bytes,
            usage.optimized_bytes,
            usage.derived_bytes
        ),
        (300, 0, 300, 0),
        "the copy counts once its original is gone"
    );
    let present = |restore: bool| async move {
        store
            .photo_checksums_present(library, &[checksum(50)], false, restore)
            .await
            .expect("present")
    };
    assert_eq!(present(false).await, vec![checksum(50)], "backup skips it");
    assert!(
        present(true).await.is_empty(),
        "a deliberate upload sends it, to bring its original back"
    );

    // Sending the original again brings it back, kept as original.
    let mut again = make_upload(library, 50, 1000);
    again.device_asset_id = None;
    let UploadStart::New(started) = store.begin_photo_upload(&again, None).await.expect("begin")
    else {
        panic!("an optimized asset takes its original back");
    };
    assert_eq!(started.restores, Some(work));
    let restored = PhotoFile {
        media_file_id: started.id,
        path: format!("/photos/{}", started.id),
        source_id: None,
        verified: false,
        ..original.clone()
    };
    assert_eq!(
        store
            .restore_photo_original(started.id, &restored)
            .await
            .expect("restore"),
        work
    );
    let asset = store
        .get_photo_asset(work)
        .await
        .expect("get")
        .expect("there");
    assert!(asset.has_original);
    assert_eq!(asset.fidelity, PhotoFidelity::Original);
    assert_eq!(asset.original_discard_at, None);
    let usage = store.photo_usage(library).await.expect("usage");
    assert_eq!((usage.stored_bytes, usage.derived_bytes), (1000, 300));
    assert_eq!(
        store
            .begin_photo_upload(&make_upload(library, 50, 1000), None)
            .await
            .expect("begin"),
        UploadStart::Existing(work),
        "an asset with its original has nothing to restore"
    );

    // Without leave to keep originals there's nothing to restore it as.
    let mut photo_policy = PhotoPolicy::default_for(owner);
    photo_policy.allow_original = false;
    store.set_photo_policy(&photo_policy).await.expect("policy");
    let other = new_asset(owner, library, 51, None);
    land(store, &other).await;
    let other_original = store.photo_files(other.work.id).await.expect("files")[0].clone();
    let other_copy = PhotoFile {
        verified: true,
        ..copy_of(&other_original, 200)
    };
    store
        .record_photo_optimization(
            other.work.id,
            SealedUnder::Plain,
            &Optimization::Made(vec![other_copy]),
        )
        .await
        .expect("record");
    derive(store, other.work.id, Vec::new()).await;
    let past = OffsetDateTime::now_utc() + Duration::days(60);
    assert_eq!(
        store
            .discard_photo_originals(other.work.id, past)
            .await
            .expect("discard")
            .len(),
        1
    );
    assert_eq!(
        store
            .begin_photo_upload(&make_upload(library, 51, 1000), None)
            .await
            .expect("begin"),
        UploadStart::Existing(other.work.id)
    );
    assert_eq!(
        store
            .photo_checksums_present(library, &[checksum(51)], false, true)
            .await
            .expect("present"),
        vec![checksum(51)],
        "nothing to restore it as, so it's had"
    );
    store.delete_user(owner).await.expect("delete");
}

async fn captures_that_arrive_apart_are_put_together<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = library_for(store, "photo-captures-owner").await;
    let live = |seed: u8, media: PhotoMedia, content: &str| {
        let mut new = new_asset(owner, library, seed, None);
        new.asset.media = media;
        new.asset.content_id = Some(content.to_string());
        if media == PhotoMedia::Video {
            new.mime = "video/quicktime".into();
            new.asset.width = None;
            new.asset.height = None;
        }
        new
    };

    // The still first, then its clip, which joins it.
    let still = live(60, PhotoMedia::Still, "AAAA-1");
    let clip = live(61, PhotoMedia::Video, "AAAA-1");
    land(store, &still).await;
    assert_eq!(
        land(store, &clip).await,
        PhotoCommit::Attached {
            work: still.work.id,
            role: PhotoFileRole::Motion
        }
    );
    assert!(
        store
            .get_photo_asset(clip.work.id)
            .await
            .expect("get")
            .is_none()
    );
    let joined = store
        .get_photo_asset(still.work.id)
        .await
        .expect("get")
        .expect("there");
    assert!(joined.has_motion);
    let roles: Vec<_> = store
        .photo_files(still.work.id)
        .await
        .expect("files")
        .iter()
        .map(|f| (f.role, f.origin))
        .collect();
    assert_eq!(
        roles,
        vec![
            (PhotoFileRole::Primary, PhotoFileOrigin::Upload),
            (PhotoFileRole::Motion, PhotoFileOrigin::Upload)
        ]
    );
    assert_eq!(
        store
            .photo_checksums_present(library, &[checksum(61)], false, false)
            .await
            .expect("present"),
        vec![checksum(61)],
        "a clip that joined a still isn't sent again"
    );
    let usage = store.photo_usage(library).await.expect("usage");
    assert_eq!(usage.original_bytes, 2000);

    // The clip first, then its still, which takes it in.
    let clip = live(62, PhotoMedia::Video, "BBBB-2");
    let still = live(63, PhotoMedia::Still, "BBBB-2");
    land(store, &clip).await;
    assert_eq!(
        land(store, &still).await,
        PhotoCommit::Landed {
            work: still.work.id,
            absorbed: vec![clip.work.id]
        }
    );
    assert!(
        store
            .get_photo_asset(clip.work.id)
            .await
            .expect("get")
            .is_none()
    );
    let files = store.photo_files(still.work.id).await.expect("files");
    assert!(
        files
            .iter()
            .any(|f| f.role == PhotoFileRole::Motion && f.media_file_id == clip.media_file.id)
    );
    assert!(
        store
            .get_photo_asset(still.work.id)
            .await
            .expect("get")
            .expect("there")
            .has_motion
    );

    // A RAW and its JPEG, either way round, within two seconds.
    let shot = |seed: u8, stem: &str, raw: bool, offset_secs: i64| {
        let mut new = new_asset(owner, library, seed, None);
        new.asset.file_stem = Some(stem.to_string());
        new.asset.taken_at += Duration::seconds(offset_secs);
        if raw {
            new.mime = "image/x-raw".into();
        }
        new
    };
    let jpeg = shot(70, "dsc_0001", false, 0);
    let raw = shot(71, "dsc_0001", true, 1);
    land(store, &jpeg).await;
    assert_eq!(
        land(store, &raw).await,
        PhotoCommit::Attached {
            work: jpeg.work.id,
            role: PhotoFileRole::Raw
        }
    );
    let raw_first = shot(72, "dsc_0002", true, 0);
    let jpeg_second = shot(73, "dsc_0002", false, 0);
    land(store, &raw_first).await;
    assert_eq!(
        land(store, &jpeg_second).await,
        PhotoCommit::Landed {
            work: jpeg_second.work.id,
            absorbed: vec![raw_first.work.id]
        }
    );
    let apart_jpeg = shot(74, "dsc_0003", false, 0);
    let apart_raw = shot(75, "dsc_0003", true, 60);
    land(store, &apart_jpeg).await;
    assert!(
        matches!(land(store, &apart_raw).await, PhotoCommit::Landed { .. }),
        "a RAW taken a minute apart is a shot of its own"
    );

    // A burst shows on the timeline as its cover, the camera's pick.
    let month = new_asset(owner, library, 80, None).asset.taken_month;
    let before = store
        .photo_month_assets(owner, PhotoScope::Timeline, &month)
        .await
        .expect("month")
        .len();
    let mut frames = Vec::new();
    for (seed, pick) in [(80u8, false), (81, true), (82, false)] {
        let mut frame = new_asset(owner, library, seed, None);
        frame.asset.burst_id = Some("BURST20260101120000000".into());
        frame.asset.burst_pick = pick;
        frame.asset.taken_at += Duration::milliseconds(i64::from(seed) * 100);
        land(store, &frame).await;
        frames.push(frame);
    }
    let shown = store
        .photo_month_assets(owner, PhotoScope::Timeline, &month)
        .await
        .expect("month");
    assert_eq!(shown.len(), before + 1);
    let cover = shown
        .iter()
        .find(|a| a.burst_id.is_some())
        .expect("the cover");
    assert_eq!(cover.work_id, frames[1].work.id);
    assert_eq!(cover.burst_count, 3);
    let burst: Vec<_> = store
        .photo_burst(cover.work_id)
        .await
        .expect("burst")
        .iter()
        .map(|a| a.work_id)
        .collect();
    assert_eq!(
        burst,
        vec![frames[1].work.id, frames[0].work.id, frames[2].work.id],
        "cover first, then the rest as taken"
    );
    store.delete_user(owner).await.expect("delete");
}

/// An original goes only once its copies keep all of the capture: never an
/// animation's, whose copy is its first frame, nor a motion photo's before
/// its clip is cut out of it.
async fn originals_stay_while_only_they_hold_the_capture<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = library_for(store, "photo-capture-keeper").await;
    let past = OffsetDateTime::now_utc() + Duration::days(60);
    let due = |work: WorkId| async move {
        store
            .photo_originals_due(past, 500, &[])
            .await
            .expect("due")
            .iter()
            .any(|a| a.work_id == work)
    };
    let with_verified_copy = |new: NewPhotoAsset| async move {
        land(store, &new).await;
        let original = store.photo_files(new.work.id).await.expect("files")[0].clone();
        let copy = PhotoFile {
            verified: true,
            ..copy_of(&original, 100)
        };
        store
            .record_photo_optimization(
                new.work.id,
                SealedUnder::Plain,
                &Optimization::Made(vec![copy]),
            )
            .await
            .expect("record");
        (new.work.id, original)
    };

    let mut animation = new_asset(owner, library, 90, None);
    animation.asset.is_animated = true;
    let (animation, _) = with_verified_copy(animation).await;
    derive(store, animation, Vec::new()).await;
    assert!(!due(animation).await, "an animation keeps its original");
    assert!(
        store
            .discard_photo_originals(animation, past)
            .await
            .expect("discard")
            .is_empty()
    );

    let mut unread = new_asset(owner, library, 92, None);
    unread.asset.parts_unread = true;
    let (unread, _) = with_verified_copy(unread).await;
    derive(store, unread, Vec::new()).await;
    assert!(
        !due(unread).await,
        "parts it couldn't read are only in its original"
    );
    assert!(
        store
            .discard_photo_originals(unread, past)
            .await
            .expect("discard")
            .is_empty()
    );
    assert!(
        store
            .get_photo_asset(unread)
            .await
            .expect("asset")
            .expect("there")
            .parts_unread,
        "kept as landed"
    );

    let mut motion = new_asset(owner, library, 91, None);
    motion.asset.has_motion = true;
    let (motion, original) = with_verified_copy(motion).await;
    assert!(!due(motion).await, "nothing is cut out before it's derived");
    derive(store, motion, Vec::new()).await;
    assert!(
        store
            .discard_photo_originals(motion, past)
            .await
            .expect("discard")
            .is_empty(),
        "its clip is only in the original"
    );
    let clip_id = MediaFileId::new();
    let clip = PhotoFile {
        media_file_id: clip_id,
        role: PhotoFileRole::Motion,
        origin: PhotoFileOrigin::Extracted,
        source_id: Some(original.media_file_id),
        mime: "video/mp4".into(),
        size_bytes: 200,
        path: format!("/photos/derived/{clip_id}"),
        checksum: None,
        ..original.clone()
    };
    derive(store, motion, vec![clip]).await;
    assert!(due(motion).await);
    assert_eq!(
        store
            .discard_photo_originals(motion, past)
            .await
            .expect("discard")
            .iter()
            .map(|f| f.media_file_id)
            .collect::<Vec<_>>(),
        vec![original.media_file_id],
        "the clip cut out of it stays"
    );
    assert!(
        store
            .photo_files(motion)
            .await
            .expect("files")
            .iter()
            .any(|f| f.media_file_id == clip_id)
    );
    store.delete_user(owner).await.expect("delete");
}

/// A Live Photo's clip whose original the storage saver discarded before
/// its still arrived is taken in as the optimized copy that's left.
async fn a_clip_kept_only_as_its_copy_joins_its_still<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = library_for(store, "photo-copied-clip-owner").await;
    let mut clip = new_asset(owner, library, 95, None);
    clip.asset.media = PhotoMedia::Video;
    clip.asset.content_id = Some("DDDD-4".into());
    clip.mime = "video/quicktime".into();
    land(store, &clip).await;
    let original = store.photo_files(clip.work.id).await.expect("files")[0].clone();
    let copy = PhotoFile {
        mime: "video/mp4".into(),
        verified: true,
        ..copy_of(&original, 400)
    };
    store
        .record_photo_optimization(
            clip.work.id,
            SealedUnder::Plain,
            &Optimization::Made(vec![copy.clone()]),
        )
        .await
        .expect("record");
    derive(store, clip.work.id, Vec::new()).await;
    let past = OffsetDateTime::now_utc() + Duration::days(60);
    assert_eq!(
        store
            .discard_photo_originals(clip.work.id, past)
            .await
            .expect("discard")
            .len(),
        1
    );

    let mut still = new_asset(owner, library, 96, None);
    still.asset.content_id = Some("DDDD-4".into());
    assert_eq!(
        land(store, &still).await,
        PhotoCommit::Landed {
            work: still.work.id,
            absorbed: vec![clip.work.id]
        }
    );
    let motion: Vec<_> = store
        .photo_files(still.work.id)
        .await
        .expect("files")
        .into_iter()
        .filter(|f| f.role == PhotoFileRole::Motion)
        .map(|f| (f.media_file_id, f.origin, f.path))
        .collect();
    assert_eq!(
        motion,
        vec![(copy.media_file_id, PhotoFileOrigin::Optimized, copy.path)],
        "the copy is the clip now"
    );
    assert_eq!(
        store
            .photo_usage(library)
            .await
            .expect("usage")
            .stored_bytes,
        1000 + 400,
        "and counts as kept"
    );
    store.delete_user(owner).await.expect("delete");
}

/// A Live Photo's clip the storage saver discarded is still had: backup
/// doesn't send it again, and an upload of it finds its still rather than
/// joining it again beside its copy.
async fn a_discarded_clip_is_still_had<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = library_for(store, "photo-discarded-clip-owner").await;
    let live = |seed: u8, media: PhotoMedia| {
        let mut new = new_asset(owner, library, seed, None);
        new.asset.media = media;
        new.asset.content_id = Some("EEEE-5".into());
        if media == PhotoMedia::Video {
            new.mime = "video/quicktime".into();
        }
        new
    };
    let still = live(97, PhotoMedia::Still);
    land(store, &still).await;
    assert!(matches!(
        land(store, &live(98, PhotoMedia::Video)).await,
        PhotoCommit::Attached { .. }
    ));
    let work = still.work.id;
    let copies: Vec<PhotoFile> = store
        .photo_files(work)
        .await
        .expect("files")
        .iter()
        .map(|upload| PhotoFile {
            verified: true,
            ..copy_of(upload, 300)
        })
        .collect();
    store
        .record_photo_optimization(work, SealedUnder::Plain, &Optimization::Made(copies))
        .await
        .expect("record");
    derive(store, work, Vec::new()).await;
    let past = OffsetDateTime::now_utc() + Duration::days(60);
    assert_eq!(
        store
            .discard_photo_originals(work, past)
            .await
            .expect("discard")
            .len(),
        2,
        "the still's original and the clip both go"
    );

    let present = |restore: bool| async move {
        let mut present = store
            .photo_checksums_present(library, &[checksum(97), checksum(98)], false, restore)
            .await
            .expect("present");
        present.sort();
        present
    };
    assert_eq!(
        present(false).await,
        vec![checksum(97), checksum(98)],
        "backup sends neither again"
    );
    assert_eq!(
        present(true).await,
        vec![checksum(98)],
        "a deliberate upload brings the still's original back, but the clip has nothing to come back as"
    );
    assert_eq!(
        store
            .begin_photo_upload(&make_upload(library, 98, 1000), None)
            .await
            .expect("begin"),
        UploadStart::Existing(work),
        "the clip sent again finds its still"
    );
    assert!(
        store
            .photo_checksums_present(library, &[checksum(98)], true, false)
            .await
            .expect("present")
            .is_empty(),
        "nothing outside the Locked Folder counts inside it"
    );
    store.delete_user(owner).await.expect("delete");
}

/// Every path an asset's files and pictures are at, for the versions its
/// owner's URLs carry, for many assets at once.
async fn stored_paths_name_every_file_and_picture<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = library_for(store, "photo-stored-paths-owner").await;
    let one = new_asset(owner, library, 99, None);
    let other = new_asset(owner, library, 100, None);
    land(store, &one).await;
    land(store, &other).await;
    let picture = |work: WorkId, kind: PhotoDerivativeKind, format, path: &str| PhotoDerivative {
        work_id: work,
        kind,
        format,
        path: path.into(),
        width: 640,
        height: 480,
        size_bytes: 10,
    };
    use crate::photo_saver::PhotoImageFormat::{Avif, Jpeg};
    store
        .record_photo_derivation(
            one.work.id,
            SealedUnder::Plain,
            &Derivation::Made {
                thumbhash: vec![1],
                derivatives: vec![
                    picture(
                        one.work.id,
                        PhotoDerivativeKind::Thumb,
                        Avif,
                        "/d/one-thumb.avif",
                    ),
                    picture(
                        one.work.id,
                        PhotoDerivativeKind::Thumb,
                        Jpeg,
                        "/d/one-thumb.jpeg",
                    ),
                ],
                extracted: Vec::new(),
                size: None,
            },
        )
        .await
        .expect("derive");
    let paths_of = |works: Vec<WorkId>| async move {
        let mut paths = store.photo_stored_paths(&works).await.expect("paths");
        paths.sort_by_key(|(work, path)| (work.into_uuid(), path.clone()));
        paths
    };
    let file_path = |work: WorkId| async move {
        store.photo_files(work).await.expect("files")[0]
            .path
            .clone()
    };
    let mut expected = vec![
        (one.work.id, "/d/one-thumb.avif".to_string()),
        (one.work.id, "/d/one-thumb.jpeg".to_string()),
        (one.work.id, file_path(one.work.id).await),
        (other.work.id, file_path(other.work.id).await),
    ];
    expected.sort_by_key(|(work, path)| (work.into_uuid(), path.clone()));
    assert_eq!(paths_of(vec![one.work.id, other.work.id]).await, expected);
    assert!(
        paths_of(vec![other.work.id])
            .await
            .iter()
            .all(|(work, _)| *work == other.work.id)
    );
    assert!(paths_of(Vec::new()).await.is_empty());
    store.delete_user(owner).await.expect("delete");
}

/// Whatever records a copy of a RAW, its sensor data is never discarded:
/// not as a lone upload, nor as the RAW beside a JPEG.
async fn a_raw_is_never_discarded<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = library_for(store, "photo-raw-owner").await;
    let now = OffsetDateTime::now_utc();
    let after = now + Duration::days(31);
    for mime in ["image/x-adobe-dng", "image/x-raw"] {
        let mut new = new_asset(
            owner,
            library,
            if mime.ends_with("dng") { 70 } else { 71 },
            None,
        );
        new.mime = mime.into();
        new.asset.original_discard_at = Some(now + Duration::days(1));
        let work = new.work.id;
        land(store, &new).await;
        derive(store, work, Vec::new()).await;
        let raw = store.photo_files(work).await.expect("files")[0].clone();
        let copy = copy_of(&raw, 10);
        store
            .record_photo_optimization(
                work,
                SealedUnder::Plain,
                &Optimization::Made(vec![copy.clone()]),
            )
            .await
            .expect("record");
        store
            .mark_photo_file_verified(copy.media_file_id)
            .await
            .expect("verify");
        assert!(
            store
                .discard_photo_originals(work, after)
                .await
                .expect("discard")
                .is_empty(),
            "a {mime} stays"
        );
        assert!(
            store
                .get_photo_asset(work)
                .await
                .expect("get")
                .expect("there")
                .has_original
        );
    }
    store.delete_user(owner).await.expect("delete");
}

/// Why the storage saver kept a still's original is what its last look
/// said, and goes once a copy is made.
async fn why_a_still_keeps_its_original_is_recorded<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = library_for(store, "photo-kept-owner").await;
    let new = new_asset(owner, library, 72, None);
    let work = new.work.id;
    land(store, &new).await;
    assert_eq!(store.photo_kept_original(work).await.expect("kept"), None);
    store
        .record_photo_optimization(
            work,
            SealedUnder::Plain,
            &Optimization::Kept {
                made: Vec::new(),
                why: PhotoKeptReason::Compact,
            },
        )
        .await
        .expect("record");
    assert_eq!(
        store.photo_kept_original(work).await.expect("kept"),
        Some(PhotoKeptReason::Compact)
    );
    assert!(
        store
            .photo_assets_to_optimize(500, &[])
            .await
            .expect("list")
            .iter()
            .all(|a| a.work_id != work),
        "kept counts as settled"
    );
    let original = store.photo_files(work).await.expect("files")[0].clone();
    store
        .record_photo_optimization(
            work,
            SealedUnder::Plain,
            &Optimization::Made(vec![copy_of(&original, 300)]),
        )
        .await
        .expect("record");
    assert_eq!(store.photo_kept_original(work).await.expect("kept"), None);
    store.delete_user(owner).await.expect("delete");
}
