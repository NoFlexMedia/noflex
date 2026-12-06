// SPDX-License-Identifier: AGPL-3.0-only

//! What clustering keeps between passes, so a pass over new faces reads
//! them and the clusters' centroids rather than every face in the library:
//! which detections a pass has considered, each cluster's centroid as the
//! sum of its members' vectors, and when the library was last regrouped
//! from scratch.
//!
//! A centroid is cleared whenever its members change other than by a
//! clustering plan (a correction by hand, a member analysed again), and
//! [`refresh_centroids`] works it out again from the members. A plan
//! writes the sums it worked out itself only over a centroid nobody has
//! cleared since it was read.

use noflex_core::{LibraryId, PhotoClusterId, PhotoDetectionId};
use noflex_storage::{
    error::StorageResult,
    photo_intelligence::{
        ClusterCentroid, ClusterPlan, ClusteringState, DETECTION_EMBEDDING_TARGET, DetectionKind,
        DetectionPool, DetectionVector,
    },
};
use turso::{Connection, Value};

use super::photos::id;
use crate::{
    convert::{blob_to_uuid, col_blob, col_int, col_text, dt_to_text, text_to_dt},
    error::map_turso,
    repo::photo_intelligence::{decode, encode},
};

fn kind_value(kind: DetectionKind) -> Value {
    Value::Text(kind.as_str().into())
}

/// Clear `clusters`' centroids, for [`refresh_centroids`] to work out again.
pub(crate) async fn clear_centroids(
    conn: &Connection,
    clusters: &[uuid::Uuid],
) -> StorageResult<()> {
    for &cluster in clusters {
        conn.execute(
            "UPDATE photo_clusters SET centroid = NULL, centroid_count = 0 WHERE id = ?1",
            vec![id(cluster)],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

pub(crate) async fn page(
    conn: &Connection,
    library: LibraryId,
    kind: DetectionKind,
    namespace: &str,
    pool: DetectionPool,
    after: Option<PhotoDetectionId>,
    limit: u32,
) -> StorageResult<Vec<DetectionVector>> {
    let considered = match pool {
        DetectionPool::New => 0,
        DetectionPool::Unplaced => 1,
    };
    let mut rows = conn
        .query(
            "SELECT d.id, d.work_id, d.quality, e.vector_blob FROM photo_detections d \
             JOIN photo_assets a ON a.work_id = d.work_id \
             JOIN embeddings e ON e.target_kind = ?5 AND e.target_id = d.id \
             WHERE d.library_id = ?1 AND d.kind = ?2 AND e.namespace = ?3 \
             AND d.cluster_id IS NULL AND d.by_user = 0 AND d.considered = ?4 \
             AND a.trashed_at IS NULL AND a.locked = 0 AND d.id > ?6 \
             ORDER BY d.id LIMIT ?7",
            vec![
                id(library.into_uuid()),
                kind_value(kind),
                Value::Text(namespace.to_string()),
                Value::Integer(considered),
                Value::Text(DETECTION_EMBEDDING_TARGET.into()),
                Value::Blob(after.map_or_else(Vec::new, |a| a.into_uuid().as_bytes().to_vec())),
                Value::Integer(i64::from(limit.max(1))),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(DetectionVector {
            id: PhotoDetectionId::from_uuid(blob_to_uuid(col_blob(
                &row.get_value(0).map_err(map_turso)?,
            )?)?),
            work_id: noflex_core::WorkId::from_uuid(blob_to_uuid(col_blob(
                &row.get_value(1).map_err(map_turso)?,
            )?)?),
            cluster_id: None,
            by_user: false,
            quality: match row.get_value(2).map_err(map_turso)? {
                Value::Real(q) => q as f32,
                Value::Integer(q) => q as f32,
                _ => 0.0,
            },
            vector: decode(col_blob(&row.get_value(3).map_err(map_turso)?)?),
            rejected: Vec::new(),
        });
    }
    drop(rows);
    for detection in &mut out {
        let mut rows = conn
            .query(
                "SELECT cluster_id FROM photo_detection_rejections WHERE detection_id = ?1",
                vec![id(detection.id.into_uuid())],
            )
            .await
            .map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            detection
                .rejected
                .push(PhotoClusterId::from_uuid(blob_to_uuid(col_blob(
                    &row.get_value(0).map_err(map_turso)?,
                )?)?));
        }
    }
    Ok(out)
}

/// Work out the cleared centroids of `library`'s clusters of `kind` from
/// their members' vectors under `namespace`, and return every centroid.
pub(crate) async fn refresh_centroids(
    conn: &Connection,
    library: LibraryId,
    kind: DetectionKind,
    namespace: &str,
) -> StorageResult<Vec<ClusterCentroid>> {
    let mut rows = conn
        .query(
            "SELECT id FROM photo_clusters WHERE library_id = ?1 AND kind = ?2 \
             AND centroid IS NULL",
            vec![id(library.into_uuid()), kind_value(kind)],
        )
        .await
        .map_err(map_turso)?;
    let mut cleared = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        cleared.push(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?);
    }
    drop(rows);
    for cluster in cleared {
        let mut rows = conn
            .query(
                "SELECT e.vector_blob FROM photo_detections d \
                 JOIN photo_assets a ON a.work_id = d.work_id \
                 JOIN embeddings e ON e.target_kind = ?3 AND e.target_id = d.id \
                 WHERE d.cluster_id = ?1 AND e.namespace = ?2 \
                 AND a.trashed_at IS NULL AND a.locked = 0",
                vec![
                    id(cluster),
                    Value::Text(namespace.to_string()),
                    Value::Text(DETECTION_EMBEDDING_TARGET.into()),
                ],
            )
            .await
            .map_err(map_turso)?;
        let mut sum: Vec<f32> = Vec::new();
        let mut members = 0i64;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let vector = decode(col_blob(&row.get_value(0).map_err(map_turso)?)?);
            if sum.is_empty() {
                sum = vector;
            } else if sum.len() == vector.len() {
                sum.iter_mut().zip(&vector).for_each(|(t, v)| *t += v);
            } else {
                continue;
            }
            members += 1;
        }
        drop(rows);
        // An empty sum stands for no members, so the cluster isn't worked
        // out again on every pass.
        conn.execute(
            "UPDATE photo_clusters SET centroid = ?2, centroid_count = ?3 WHERE id = ?1",
            vec![id(cluster), encode(&sum)?, Value::Integer(members)],
        )
        .await
        .map_err(map_turso)?;
    }
    let mut rows = conn
        .query(
            "SELECT id, centroid, centroid_count FROM photo_clusters \
             WHERE library_id = ?1 AND kind = ?2 AND centroid_count > 0",
            vec![id(library.into_uuid()), kind_value(kind)],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(ClusterCentroid {
            cluster: PhotoClusterId::from_uuid(blob_to_uuid(col_blob(
                &row.get_value(0).map_err(map_turso)?,
            )?)?),
            sum: decode(col_blob(&row.get_value(1).map_err(map_turso)?)?),
            members: u32::try_from(col_int(&row.get_value(2).map_err(map_turso)?)?)
                .unwrap_or(u32::MAX),
        });
    }
    Ok(out)
}

pub(crate) async fn states(
    conn: &Connection,
    kind: DetectionKind,
) -> StorageResult<Vec<ClusteringState>> {
    let mut rows = conn
        .query(
            "SELECT d.library_id, \
             SUM(CASE WHEN d.cluster_id IS NULL AND d.by_user = 0 THEN 1 ELSE 0 END), \
             c.full_at, c.unplaced \
             FROM photo_detections d \
             LEFT JOIN photo_clustering c ON c.library_id = d.library_id AND c.kind = d.kind \
             WHERE d.kind = ?1 GROUP BY d.library_id, c.full_at, c.unplaced",
            vec![kind_value(kind)],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let full_at = match row.get_value(2).map_err(map_turso)? {
            Value::Null => None,
            value => Some(text_to_dt(col_text(&value)?)?),
        };
        let count = |index: usize| -> StorageResult<u32> {
            Ok(match row.get_value(index).map_err(map_turso)? {
                Value::Null => 0,
                value => u32::try_from(col_int(&value)?).unwrap_or(u32::MAX),
            })
        };
        out.push(ClusteringState {
            library: LibraryId::from_uuid(blob_to_uuid(col_blob(
                &row.get_value(0).map_err(map_turso)?,
            )?)?),
            full_at,
            unplaced: count(1)?,
            unplaced_at_full: count(3)?,
        });
    }
    Ok(out)
}

/// The rest of a plan, once its detections are placed: what it considered,
/// the centroids it worked out, and a full pass's record. `touched` are the
/// existing clusters it moved detections into or out of; `created` those
/// it made.
pub(crate) async fn settle_plan(
    conn: &Connection,
    library: LibraryId,
    kind: DetectionKind,
    plan: &ClusterPlan,
    touched: &std::collections::HashSet<uuid::Uuid>,
    created: &std::collections::HashSet<uuid::Uuid>,
) -> StorageResult<()> {
    for detection in &plan.considered {
        conn.execute(
            "UPDATE photo_detections SET considered = 1 WHERE id = ?1 AND library_id = ?2",
            vec![id(detection.into_uuid()), id(library.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    let mut written = std::collections::HashSet::new();
    for centroid in &plan.centroids {
        let cluster = centroid.cluster.into_uuid();
        // Over a centroid cleared since the plan read it, the plan's sum is
        // stale: leave it for the next refresh.
        let guard = if created.contains(&cluster) {
            ""
        } else {
            " AND centroid IS NOT NULL"
        };
        conn.execute(
            &format!(
                "UPDATE photo_clusters SET centroid = ?2, centroid_count = ?3 \
                 WHERE id = ?1 AND library_id = ?4{guard}"
            ),
            vec![
                id(cluster),
                encode(&centroid.sum)?,
                Value::Integer(i64::from(centroid.members)),
                id(library.into_uuid()),
            ],
        )
        .await
        .map_err(map_turso)?;
        written.insert(cluster);
    }
    let unwritten: Vec<uuid::Uuid> = touched
        .iter()
        .chain(created)
        .filter(|cluster| !written.contains(*cluster))
        .copied()
        .collect();
    clear_centroids(conn, &unwritten).await?;
    if let Some(full) = plan.full {
        conn.execute(
            "UPDATE photo_detections SET considered = 1 \
             WHERE library_id = ?1 AND kind = ?2 AND considered = 0 AND id <= ?3",
            vec![
                id(library.into_uuid()),
                kind_value(kind),
                id(full.through.into_uuid()),
            ],
        )
        .await
        .map_err(map_turso)?;
        conn.execute(
            "UPDATE photo_clusters SET centroid = NULL, centroid_count = 0 \
             WHERE library_id = ?1 AND kind = ?2",
            vec![id(library.into_uuid()), kind_value(kind)],
        )
        .await
        .map_err(map_turso)?;
        conn.execute(
            "INSERT INTO photo_clustering (library_id, kind, full_at, unplaced) \
             VALUES (?1, ?2, ?3, (SELECT COUNT(*) FROM photo_detections \
                 WHERE library_id = ?1 AND kind = ?2 AND cluster_id IS NULL AND by_user = 0)) \
             ON CONFLICT(library_id, kind) DO UPDATE SET \
             full_at = excluded.full_at, unplaced = excluded.unplaced",
            vec![
                id(library.into_uuid()),
                kind_value(kind),
                Value::Text(dt_to_text(full.at)?),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}
