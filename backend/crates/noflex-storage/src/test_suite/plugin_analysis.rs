// SPDX-License-Identifier: AGPL-3.0-only

use time::Duration;
use uuid::Uuid;

use super::{Storage, make_edition, make_media, make_user, make_work, test_library};
use crate::{
    canonical::media_source_fingerprint,
    plugin_analysis::{
        AnalysisInput, AnalysisJob, AnalysisJobId, AnalysisOwner, AnalysisRevision,
        AnalysisSourceKind, AnalysisSpan, AnalysisState, AnalysisTarget, AnalysisValue, Loudness,
    },
};

/// Results cannot win over a cancelled job, a rescan, or a lost library grant.
pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    let now = time::OffsetDateTime::now_utc() - Duration::seconds(1);
    let library = test_library("Analysis conformance");
    let work = make_work(library.id, "Analysis title", now);
    let edition = make_edition(work.id, "Default");
    let mut file = make_media(edition.id, "/srv/tx/analysis.mkv", now);
    let user = make_user("analysis-owner", false);
    store.upsert_library(&library).await.unwrap();
    store.upsert_work(&work).await.unwrap();
    store.upsert_edition(&edition).await.unwrap();
    store.upsert_media_file(&file).await.unwrap();
    store.upsert_user(&user).await.unwrap();
    store
        .grant_library_access(user.id, library.id)
        .await
        .unwrap();

    let id = AnalysisJobId(Uuid::now_v7());
    let interval = AnalysisSpan {
        start_ms: 0,
        end_ms: 15_000,
    };
    let mut job = AnalysisJob {
        id,
        revision: AnalysisRevision::default(),
        owner: AnalysisOwner {
            user: Some(user.id),
            caller: "client".into(),
        },
        target: AnalysisTarget {
            work: work.id,
            edition: edition.id,
            file: file.id,
            track: None,
            interval: None,
        },
        provider: "levels".into(),
        contract: "noflex/loudness".into(),
        version: 0,
        input: AnalysisInput {
            library: library.id,
            scan: media_source_fingerprint(&file.path, file.size_bytes, file.mtime),
            revision: "old bytes".into(),
            implementation: "old build".into(),
            model: "v1".into(),
            source: AnalysisSourceKind::Audio,
            track: Some(0),
            track_index: Some(1),
            interval: Some(interval),
        },
        state: AnalysisState::Queued {
            through_ms: 0,
            checkpoint: Vec::new(),
        },
        due_at: now,
        attempts: 0,
    };
    let mut wrong = job.clone();
    wrong.target.edition = make_edition(work.id, "Other").id;
    assert!(
        store
            .put_analysis_job(&wrong, None)
            .await
            .unwrap()
            .is_none()
    );
    let initial = store
        .put_analysis_job(&job, None)
        .await
        .unwrap()
        .expect("queued");
    job.revision = initial;
    assert_eq!(store.next_analysis_job().await.unwrap(), Some(job.clone()));

    job.state = AnalysisState::Queued {
        through_ms: 10_000,
        checkpoint: vec![3, 7, 9],
    };
    let checkpoint = store
        .put_analysis_job(&job, Some(initial))
        .await
        .unwrap()
        .expect("checkpoint");
    assert_ne!(checkpoint, initial, "the store mints each revision");
    job.revision = checkpoint;
    assert_eq!(store.analysis_job(id).await.unwrap(), Some(job.clone()));
    assert!(
        store
            .put_analysis_job(&job, Some(initial))
            .await
            .unwrap()
            .is_none(),
        "a stale revision loses"
    );

    let mut complete = job.clone();
    complete.state = AnalysisState::Complete(AnalysisValue::Loudness(Loudness {
        rms_dbfs: -6.0,
        peak_dbfs: -3.0,
    }));
    assert!(
        store
            .reschedule_analysis_job(&complete, checkpoint)
            .await
            .unwrap()
            .is_none(),
        "a result is never just a schedule change"
    );
    store
        .revoke_library_access(user.id, library.id)
        .await
        .unwrap();
    assert!(
        store
            .put_analysis_job(&complete, Some(checkpoint))
            .await
            .unwrap()
            .is_none()
    );
    store
        .grant_library_access(user.id, library.id)
        .await
        .unwrap();

    file.mtime += Duration::seconds(1);
    store.upsert_media_file(&file).await.unwrap();
    assert!(
        store
            .put_analysis_job(&complete, Some(checkpoint))
            .await
            .unwrap()
            .is_none()
    );

    job.state = AnalysisState::Cancelled;
    job.revision = store
        .reschedule_analysis_job(&job, checkpoint)
        .await
        .unwrap()
        .expect("cancelled without a source check");
    assert!(store.next_analysis_job().await.unwrap().is_none());

    complete.input.scan = media_source_fingerprint(&file.path, file.size_bytes, file.mtime);
    assert!(
        store
            .put_analysis_job(&complete, Some(checkpoint))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(store.analysis_job(id).await.unwrap(), Some(job.clone()));
    assert_eq!(
        store
            .prune_analysis_jobs(now + Duration::days(2))
            .await
            .unwrap(),
        1
    );
    assert!(store.analysis_job(id).await.unwrap().is_none());

    job.restart(complete.input);
    let queued = store
        .put_analysis_job(&job, None)
        .await
        .unwrap()
        .expect("queued again");
    // A job whose source went away is retried and then given up on, all
    // without the source check it would fail.
    store
        .revoke_library_access(user.id, library.id)
        .await
        .unwrap();
    job.attempts += 1;
    job.due_at += Duration::minutes(1);
    let retried = store
        .reschedule_analysis_job(&job, queued)
        .await
        .unwrap()
        .expect("retried later");
    job.state = AnalysisState::Failed;
    let failed = store
        .reschedule_analysis_job(&job, retried)
        .await
        .unwrap()
        .expect("failed without a source check");
    job.revision = failed;
    assert_eq!(store.analysis_job(id).await.unwrap(), Some(job.clone()));
    store.delete_media_file(file.id).await.unwrap();
    assert!(store.analysis_job(id).await.unwrap().is_none());
    store.delete_library(library.id).await.unwrap();
    store.delete_user(user.id).await.unwrap();
}
