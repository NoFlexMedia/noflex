// SPDX-License-Identifier: AGPL-3.0-only
//
// Conformance for look-alike pairs: found as photos are analysed, kept
// through the trash, and gone with either photo.

use noflex_core::WorkId;
use time::{Duration, macros::datetime};

use super::photo_intelligence::library_with;
use crate::{
    photo_intelligence::{AnalysisRecord, AnalysisSlot, DUPLICATE_HASH_BITS, SlotOutcome},
    photo_sharing::{PhotoChange, TakenEdit, TrashPurge},
    store::Storage,
};

const SEMANTIC: &str = "conformance-siglip";

fn hashed(work: WorkId, phash: u64) -> AnalysisRecord {
    AnalysisRecord {
        work_id: work,
        slots: vec![(
            AnalysisSlot {
                slot: "hash".into(),
                model: "phash".into(),
            },
            SlotOutcome::Analysed,
        )],
        phash: Some(phash),
        ..AnalysisRecord::default()
    }
}

fn embedded(work: WorkId, direction: usize) -> AnalysisRecord {
    let slot = AnalysisSlot {
        slot: "semantic".into(),
        model: SEMANTIC.into(),
    };
    let mut vector = vec![0.0; 8];
    vector[direction] = 1.0;
    AnalysisRecord {
        work_id: work,
        slots: vec![(slot.clone(), SlotOutcome::Analysed)],
        semantic: Some((slot, vector)),
        ..AnalysisRecord::default()
    }
}

/// Each pair as `(lower, higher, same_picture)`, sorted, to compare.
fn normal(pairs: &[(WorkId, WorkId, bool)]) -> Vec<(WorkId, WorkId, bool)> {
    let mut out: Vec<_> = pairs
        .iter()
        .map(|&(a, b, same)| {
            if a.into_uuid() <= b.into_uuid() {
                (a, b, same)
            } else {
                (b, a, same)
            }
        })
        .collect();
    out.sort_by_key(|(a, b, _)| (a.into_uuid(), b.into_uuid()));
    out
}

async fn pairs<S: Storage + ?Sized>(
    store: &S,
    library: noflex_core::LibraryId,
) -> Vec<(WorkId, WorkId, bool)> {
    let read = store
        .photo_duplicate_pairs(library)
        .await
        .expect("pairs")
        .into_iter()
        .map(|pair| {
            assert!(pair.a.into_uuid() < pair.b.into_uuid(), "lower id first");
            (pair.a, pair.b, pair.same_picture)
        })
        .collect::<Vec<_>>();
    normal(&read)
}

pub(super) async fn duplicate_pairs_follow_their_photos<S: Storage + ?Sized>(store: &S) {
    let at = datetime!(2026-05-01 10:00 UTC);
    let offsets = [0, 10, 20, 30, 180, 190, 300];
    let (library, works) = library_with(
        store,
        "duplicate-pairs",
        &[151, 152, 153, 154, 155, 156, 157],
        |seed, new| {
            new.asset.taken_at = at + Duration::minutes(offsets[usize::from(seed - 151)]);
        },
    )
    .await;
    let owner = super::owner_of(store, library).await;
    let [a, b, c, d, e, f, g] = works[..] else {
        unreachable!()
    };
    let hash = 0x0123_4567_89AB_CDEFu64;
    let six_bits = (1u64 << DUPLICATE_HASH_BITS) - 1;
    for (work, phash) in [
        (a, hash),
        (b, hash),
        (c, hash ^ six_bits),
        (d, hash ^ (0xFF << 56)),
    ] {
        store
            .record_photo_analysis(&hashed(work, phash))
            .await
            .expect("hash");
    }
    // Alike, but only e and f were taken within a moment of each other.
    for work in [e, f, g] {
        store
            .record_photo_analysis(&embedded(work, 0))
            .await
            .expect("vector");
    }
    let found = normal(&[(a, b, true), (a, c, true), (b, c, true), (e, f, false)]);
    assert_eq!(pairs(store, library).await, found);

    let trash = |works: Vec<WorkId>| async move {
        store
            .change_photo_assets(
                owner,
                &works,
                &PhotoChange::Trash(time::OffsetDateTime::now_utc()),
            )
            .await
            .expect("trash");
    };
    trash(vec![b]).await;
    assert_eq!(
        pairs(store, library).await,
        normal(&[(a, c, true), (e, f, false)]),
        "the trash isn't a duplicate"
    );
    store
        .change_photo_assets(owner, &[b], &PhotoChange::Restore)
        .await
        .expect("restore");
    assert_eq!(pairs(store, library).await, found, "and back it comes");

    store
        .dismiss_photo_duplicates(library, &[c, a])
        .await
        .expect("dismiss");
    assert_eq!(
        pairs(store, library).await,
        normal(&[(a, b, true), (b, c, true), (e, f, false)])
    );

    // Moved in time, a shot is paired with what was taken then.
    store
        .change_photo_assets(
            owner,
            &[f],
            &PhotoChange::Edit {
                taken: Some(TakenEdit::Shift(Duration::minutes(115))),
                location: None,
            },
        )
        .await
        .expect("edit");
    assert_eq!(
        pairs(store, library).await,
        normal(&[(a, b, true), (b, c, true), (f, g, false)])
    );

    // A new hash replaces the old one's pairs.
    store
        .record_photo_analysis(&hashed(c, hash ^ (0xFF << 56)))
        .await
        .expect("rehash");
    assert_eq!(
        pairs(store, library).await,
        normal(&[(a, b, true), (c, d, true), (f, g, false)])
    );

    trash(vec![a, g]).await;
    store
        .purge_trashed_photos(&TrashPurge::Owner { owner, works: None })
        .await
        .expect("purge");
    assert_eq!(pairs(store, library).await, normal(&[(c, d, true)]));
    // A purged photo's bands go with it: a hash like it finds nothing.
    store
        .record_photo_analysis(&hashed(b, hash ^ 1))
        .await
        .expect("rehash");
    assert_eq!(pairs(store, library).await, normal(&[(c, d, true)]));
}
