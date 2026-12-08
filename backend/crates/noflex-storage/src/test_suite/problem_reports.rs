// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{LibraryId, ProblemReportId, UserId};
use time::OffsetDateTime;

use crate::{
    Storage, StorageError,
    domain::{Library, LibraryKind, MediaFile},
    reports::{
        FiledReport, ProblemCategory, ProblemReport, ReportEntry, ReportEntryKind, ReportFilter,
        ReportPlayback, ReportStatus, file_signature,
    },
};

/// Checks a problem is reported once per work and category while it's
/// open, that others join it, that listings follow access, and that a
/// report outlives its file.
pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    reporting_again_joins_the_open_report(store).await;
    reopening_refuses_a_second_open_report(store).await;
    listings_follow_access_and_filters(store).await;
    a_report_outlives_its_file(store).await;
}

struct Fixture {
    library: LibraryId,
    work: noflex_core::WorkId,
    edition: noflex_core::EditionId,
    file: MediaFile,
}

async fn fixture<S: Storage + ?Sized>(store: &S, name: &str) -> Fixture {
    let now = OffsetDateTime::now_utc();
    let library = Library {
        id: LibraryId::new(),
        name: format!("{name} library"),
        kind: LibraryKind::Movies,
        paths: vec![format!("/srv/{name}")],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let work = super::make_work(library.id, name, now);
    store.upsert_work(&work).await.expect("work");
    let edition = super::make_edition(work.id, "Theatrical");
    let edition = store.upsert_edition(&edition).await.expect("edition");
    let file = super::make_media(edition, &format!("/srv/{name}/{name}.mkv"), now);
    store.upsert_media_file(&file).await.expect("file");
    Fixture {
        library: library.id,
        work: work.id,
        edition,
        file,
    }
}

fn report(f: &Fixture, by: UserId, category: ProblemCategory, text: &str) -> ProblemReport {
    // Whole seconds, as backends may keep no finer.
    let now = OffsetDateTime::from_unix_timestamp(OffsetDateTime::now_utc().unix_timestamp())
        .expect("now");
    ProblemReport {
        id: ProblemReportId::new(),
        category,
        status: ReportStatus::Open,
        work_id: f.work,
        edition_id: Some(f.edition),
        media_file_id: Some(f.file.id),
        file_signature: Some(file_signature(&f.file)),
        reported_by: Some(by),
        description: Some(text.into()),
        playback: Some(ReportPlayback {
            position_ms: Some(3_733_000),
            audio: Some("English 5.1".into()),
            subtitles: None,
            plan: Some("TranscodeAudio".into()),
            reasons: vec!["AudioCodecNotSupported".into()],
        }),
        client: Some("NoFlex Web".into()),
        device: Some("Firefox on Linux".into()),
        created_at: now,
        updated_at: now,
        resolved_at: None,
        resolved_by: None,
        resolution_note: None,
    }
}

async fn user<S: Storage + ?Sized>(store: &S, name: &str, admin: bool) -> crate::domain::User {
    let user = super::make_user(name, admin);
    store.upsert_user(&user).await.expect("user");
    user
}

async fn reporting_again_joins_the_open_report<S: Storage + ?Sized>(store: &S) {
    let f = fixture(store, "reports-join").await;
    let first = user(store, "reports-join-first", false).await;
    let second = user(store, "reports-join-second", false).await;

    let filed = report(&f, first.id, ProblemCategory::Audio, "Out of sync");
    let FiledReport::Created(created) = store.file_problem_report(&filed).await.expect("file")
    else {
        panic!("the first report is a new one");
    };
    assert_eq!(created, filed);
    assert_eq!(
        store.get_problem_report(filed.id).await.expect("get"),
        Some(filed.clone()),
        "it reads back as filed"
    );

    let again = report(
        &f,
        second.id,
        ProblemCategory::Audio,
        "Drifts after an hour",
    );
    match store.file_problem_report(&again).await.expect("join") {
        FiledReport::Joined { report, added } => {
            assert_eq!(report.id, filed.id, "it joins the open report");
            assert!(added);
        }
        FiledReport::Created(_) => panic!("a second report of the same problem joins the first"),
    }
    assert!(
        store
            .get_problem_report(again.id)
            .await
            .expect("get")
            .is_none(),
        "nothing new was made"
    );
    assert_eq!(
        store.report_watchers(filed.id).await.expect("watchers"),
        [second.id]
    );
    let twice = report(&f, second.id, ProblemCategory::Audio, "Still");
    assert!(
        matches!(
            store.file_problem_report(&twice).await.expect("again"),
            FiledReport::Joined { added: false, .. }
        ),
        "joining twice adds nothing"
    );
    let own = report(&f, first.id, ProblemCategory::Audio, "Mine");
    assert!(matches!(
        store.file_problem_report(&own).await.expect("own"),
        FiledReport::Joined { added: false, .. }
    ));

    let thread = store.report_entries(filed.id).await.expect("thread");
    assert_eq!(
        thread
            .iter()
            .map(|e| (e.kind, e.actor, e.body.as_deref()))
            .collect::<Vec<_>>(),
        [
            (
                ReportEntryKind::Created,
                Some(first.id),
                Some("Out of sync")
            ),
            (
                ReportEntryKind::Joined,
                Some(second.id),
                Some("Drifts after an hour")
            ),
        ]
    );

    let other = report(&f, second.id, ProblemCategory::Video, "Blocky");
    assert!(
        matches!(
            store.file_problem_report(&other).await.expect("other"),
            FiledReport::Created(_)
        ),
        "another category is another report"
    );
}

async fn reopening_refuses_a_second_open_report<S: Storage + ?Sized>(store: &S) {
    let f = fixture(store, "reports-reopen").await;
    let viewer = user(store, "reports-reopen-viewer", false).await;
    let admin = user(store, "reports-reopen-admin", true).await;

    let first = report(&f, viewer.id, ProblemCategory::Subtitles, "Out of sync");
    store.file_problem_report(&first).await.expect("file");
    let mut resolved = first.clone();
    resolved.status = ReportStatus::Resolved;
    resolved.resolved_by = Some(admin.id);
    resolved.resolved_at = Some(first.created_at);
    resolved.resolution_note = Some("Replaced the subtitles".into());
    let entry = |kind, body: &str| ReportEntry {
        report_id: first.id,
        at: first.created_at,
        actor: Some(admin.id),
        kind,
        body: Some(body.into()),
    };
    store
        .update_problem_report(
            &resolved,
            &entry(ReportEntryKind::Resolved, "Replaced the subtitles"),
        )
        .await
        .expect("resolve");
    assert_eq!(
        store
            .open_problem_report(f.work, ProblemCategory::Subtitles)
            .await
            .expect("open"),
        None
    );

    let second = report(&f, viewer.id, ProblemCategory::Subtitles, "Still out");
    assert!(
        matches!(
            store.file_problem_report(&second).await.expect("file"),
            FiledReport::Created(_)
        ),
        "once resolved, the same problem is a new report"
    );
    let mut reopened = resolved.clone();
    reopened.status = ReportStatus::Open;
    assert!(
        matches!(
            store
                .update_problem_report(&reopened, &entry(ReportEntryKind::Reopened, "No"))
                .await,
            Err(StorageError::Conflict(_))
        ),
        "two open reports of one problem never exist"
    );
    assert_eq!(
        store
            .get_problem_report(first.id)
            .await
            .expect("get")
            .map(|r| r.status),
        Some(ReportStatus::Resolved),
        "a refused reopen changes nothing"
    );
    assert_eq!(
        store.report_entries(first.id).await.expect("thread").len(),
        2,
        "and adds nothing to the thread"
    );
}

async fn listings_follow_access_and_filters<S: Storage + ?Sized>(store: &S) {
    let seen = fixture(store, "reports-list-seen").await;
    let hidden = fixture(store, "reports-list-hidden").await;
    let viewer = user(store, "reports-list-viewer", false).await;
    let joiner = user(store, "reports-list-joiner", false).await;
    let admin = user(store, "reports-list-admin", true).await;
    store
        .grant_library_access(viewer.id, seen.library)
        .await
        .expect("grant");

    let video = report(&seen, viewer.id, ProblemCategory::Video, "Blocky");
    let audio = report(&seen, admin.id, ProblemCategory::Audio, "Quiet");
    let elsewhere = report(&hidden, admin.id, ProblemCategory::Audio, "Hidden");
    for r in [&video, &audio, &elsewhere] {
        store.file_problem_report(r).await.expect("file");
    }
    store
        .file_problem_report(&report(&seen, joiner.id, ProblemCategory::Audio, "Me too"))
        .await
        .expect("join");

    let ids = |page: crate::query::Page<ProblemReport>| {
        page.items.into_iter().map(|r| r.id).collect::<Vec<_>>()
    };
    let in_library = |library| ReportFilter {
        library: Some(library),
        ..ReportFilter::new(admin.id)
    };
    assert_eq!(
        ids(store
            .list_problem_reports(&in_library(seen.library))
            .await
            .expect("list")),
        [audio.id, video.id],
        "newest first, in the library asked for"
    );
    assert_eq!(
        ids(store
            .list_problem_reports(&ReportFilter {
                category: Some(ProblemCategory::Audio),
                ..ReportFilter::new(viewer.id)
            })
            .await
            .expect("list")),
        [audio.id],
        "a viewer sees only reports on what they can watch"
    );
    assert_eq!(
        ids(store
            .list_problem_reports(&ReportFilter {
                user: Some(joiner.id),
                ..ReportFilter::new(admin.id)
            })
            .await
            .expect("list")),
        [audio.id],
        "someone's reports include those they joined"
    );
    let first = store
        .list_problem_reports(&ReportFilter {
            limit: 1,
            ..in_library(seen.library)
        })
        .await
        .expect("page");
    assert_eq!(
        ids(store
            .list_problem_reports(&ReportFilter {
                cursor: first.next_cursor.clone(),
                ..in_library(seen.library)
            })
            .await
            .expect("rest")),
        [video.id],
        "a page resumes after its cursor"
    );

    let before = store
        .count_open_problem_reports(admin.id)
        .await
        .expect("count");
    let mut resolved = video.clone();
    resolved.status = ReportStatus::Resolved;
    store
        .update_problem_report(
            &resolved,
            &ReportEntry {
                report_id: video.id,
                at: video.created_at,
                actor: Some(admin.id),
                kind: ReportEntryKind::Resolved,
                body: None,
            },
        )
        .await
        .expect("resolve");
    assert_eq!(
        store
            .count_open_problem_reports(admin.id)
            .await
            .expect("count"),
        before - 1
    );
    assert_eq!(
        ids(store
            .list_problem_reports(&ReportFilter {
                status: Some(ReportStatus::Resolved),
                ..in_library(seen.library)
            })
            .await
            .expect("list")),
        [video.id]
    );
}

async fn a_report_outlives_its_file<S: Storage + ?Sized>(store: &S) {
    let f = fixture(store, "reports-file").await;
    let viewer = user(store, "reports-file-viewer", false).await;
    let filed = report(&f, viewer.id, ProblemCategory::Playback, "Won't start");
    store.file_problem_report(&filed).await.expect("file");

    let mut replaced = f.file.clone();
    replaced.size_bytes += 1;
    assert_ne!(
        file_signature(&replaced),
        file_signature(&f.file),
        "a replaced file signs differently"
    );

    store
        .delete_media_file(f.file.id)
        .await
        .expect("delete file");
    let kept = store
        .get_problem_report(filed.id)
        .await
        .expect("get")
        .expect("the report stays");
    assert_eq!(kept.media_file_id, None);
    assert_eq!(
        kept.file_signature, filed.file_signature,
        "it remembers what the file was"
    );

    store.delete_user(viewer.id).await.expect("delete user");
    let kept = store
        .get_problem_report(filed.id)
        .await
        .expect("get")
        .expect("the report outlives its reporter");
    assert_eq!(kept.reported_by, None);
}
