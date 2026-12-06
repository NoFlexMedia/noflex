// SPDX-License-Identifier: AGPL-3.0-only

//! Photos' housekeeping sweeps report how they went to `serverActivity`.

use std::sync::Arc;

use noflex_core::MediaFileId;
use noflex_plugin_host::{BackgroundTaskKind, BackgroundTasks};
use noflex_server::photos::{Ingest, PhotoKeys, sweep_abandoned_uploads};
use time::{Duration, OffsetDateTime};

use crate::photos::{begin, fixture, noise_png};

#[tokio::test]
async fn abandoned_uploads_are_cleared_as_a_reported_run() {
    let f = fixture().await;
    let keys = Arc::new(
        PhotoKeys::open(f.dir.path(), f.store.clone())
            .await
            .expect("keys"),
    );
    let ingest = Ingest::new(f.store.clone(), keys, f.dir.path().join("photos"));
    let upload = begin(&f, &noise_png(), None).await;
    let tasks = BackgroundTasks::default();
    let task = tasks.register(BackgroundTaskKind::PhotoUploads);

    let now = OffsetDateTime::now_utc();
    assert_eq!(
        sweep_abandoned_uploads(&ingest, now - Duration::days(1), &task).await,
        0
    );
    assert_eq!(
        tasks.snapshot()[0].last_run,
        None,
        "a run with nothing to do isn't one to show"
    );
    assert_eq!(
        sweep_abandoned_uploads(&ingest, now + Duration::days(1), &task).await,
        1
    );
    assert_eq!(
        f.store.get_photo_upload(upload.id).await.expect("get"),
        None
    );
    let reported = tasks.snapshot()[0].last_run.clone().expect("reported");
    assert_eq!((reported.done, reported.failed), (1, 0));
}

/// Landing moves an upload's file into the library before it commits; a
/// stop between the two leaves the file there with the upload unlanded.
/// Abandoning the upload removes it, and leaves alone a landed one's.
#[tokio::test]
async fn abandoning_an_upload_removes_a_file_it_moved_but_never_committed() {
    let f = fixture().await;
    let keys = Arc::new(
        PhotoKeys::open(f.dir.path(), f.store.clone())
            .await
            .expect("keys"),
    );
    let root = f.dir.path().join("photos");
    let ingest = Ingest::new(f.store.clone(), keys, root.clone());
    let upload = begin(&f, &noise_png(), None).await;
    let year = root.join(f.library.to_string()).join("2026");
    std::fs::create_dir_all(&year).expect("dir");
    let moved = year.join(format!("{}.png.sealed", upload.id));
    std::fs::write(&moved, b"sealed bytes").expect("moved");
    let landed = year.join(format!("{}.png.sealed", MediaFileId::new()));
    std::fs::write(&landed, b"another photo").expect("landed");

    let task = BackgroundTasks::default().register(BackgroundTaskKind::PhotoUploads);
    let later = OffsetDateTime::now_utc() + Duration::days(1);
    assert_eq!(sweep_abandoned_uploads(&ingest, later, &task).await, 1);
    assert!(!moved.exists(), "the file it moved goes with it");
    assert!(landed.exists());
    ingest.abandon(upload.id).await.expect("again");
}
