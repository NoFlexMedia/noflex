// SPDX-License-Identifier: AGPL-3.0-only

//! SQL for what the server's models make of a Photos library. Every read
//! names the library and joins through `photo_assets`, so nothing of
//! another library's comes back.

use std::collections::{HashMap, HashSet};

use noflex_core::{LibraryId, PhotoClusterId, PhotoDetectionId, TagId, TagTarget, WorkId};
use noflex_storage::{
    domain::Tag,
    error::{StorageError, StorageResult},
    photo_intelligence::{
        AnalysisRecord, AnalysisSlot, ClusterPlan, DETECTION_EMBEDDING_TARGET, DetectionKind,
        DetectionVector, NewDetection, NormalizedBox, PHOTO_EMBEDDING_TARGET,
        PHOTO_LABEL_TAG_NAMESPACE, PLACE_TAG_NAMESPACE, PLACES_SLOT, PendingAnalysis, PhotoCluster,
        PhotoDetection, PhotoMapPoint, PhotoPlace, PhotoSearchLists, PhotoSearchQuery,
        PhotoTextHit, PlaceTag, SlotOutcome, SlotProgress,
    },
    photos::{PhotoAsset, PhotoLocation},
};
use time::OffsetDateTime;
use turso::{Connection, Row, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_real, col_text, col_text_opt, dt_to_text, uuid_to_blob,
    },
    error::map_turso,
    repo::photos::{asset_from_row, asset_select},
};

/// What analysis and every read here leave out: trashed photos, and locked
/// ones, which only their Locked Folder shows.
const ANALYSABLE: &str = "a.trashed_at IS NULL AND a.locked = 0";

/// What search, people, places and duplicates list: [`ANALYSABLE`] photos
/// other than a burst's frames behind its cover, which stand for the burst
/// as the timeline shows it. The frames are still analysed and clustered.
pub(crate) const LISTED: &str = "a.trashed_at IS NULL AND a.locked = 0 AND NOT EXISTS \
     (SELECT 1 FROM works w WHERE w.id = a.work_id AND w.parent_id IS NOT NULL)";

const LABEL_SOURCE: &str = "photos:labels";
const PLACE_SOURCE: &str = "photos:places";

/// How much of an old face's box a new one must cover to be taken for it.
const SAME_DETECTION_IOU: f32 = 0.5;

fn id(uuid: uuid::Uuid) -> Value {
    Value::Blob(uuid_to_blob(uuid))
}

fn uuid_at(row: &Row, index: usize) -> StorageResult<uuid::Uuid> {
    blob_to_uuid(col_blob(&row.get_value(index).map_err(map_turso)?)?)
}

fn opt_uuid_at(row: &Row, index: usize) -> StorageResult<Option<uuid::Uuid>> {
    match row.get_value(index).map_err(map_turso)? {
        Value::Null => Ok(None),
        value => Ok(Some(blob_to_uuid(col_blob(&value)?)?)),
    }
}

fn real_at(row: &Row, index: usize) -> StorageResult<f32> {
    match row.get_value(index).map_err(map_turso)? {
        Value::Integer(v) => Ok(v as f32),
        value => col_real(&value),
    }
}

fn int_at(row: &Row, index: usize) -> StorageResult<i64> {
    col_int(&row.get_value(index).map_err(map_turso)?)
}

pub(crate) fn encode(vector: &[f32]) -> StorageResult<Value> {
    if !vector.iter().all(|value| value.is_finite()) {
        return Err(StorageError::InvalidInput(
            "a vector holds a non-finite value".into(),
        ));
    }
    Ok(Value::Blob(
        vector
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect(),
    ))
}

pub(crate) fn decode(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect()
}

fn library_value(library: LibraryId) -> Value {
    id(library.into_uuid())
}

async fn assets(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<PhotoAsset>> {
    // `asset_select` reads `photo_assets` unaliased; these clauses name it `a`.
    let columns = asset_select().replace("photo_assets.", "a.");
    let mut rows = conn
        .query(
            &format!("SELECT {columns} FROM photo_assets a WHERE {clause}"),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(asset_from_row(&row)?);
    }
    Ok(out)
}

// ---- Analysis ----------------------------------------------------------

pub(crate) async fn pending(
    conn: &Connection,
    slots: &[AnalysisSlot],
    limit: u32,
    after: Option<WorkId>,
) -> StorageResult<Vec<PendingAnalysis>> {
    if slots.is_empty() {
        return Ok(Vec::new());
    }
    let mut params = Vec::new();
    let missing = slots
        .iter()
        .map(|slot| {
            params.push(Value::Text(slot.slot.clone()));
            params.push(Value::Text(slot.model.clone()));
            format!(
                "NOT EXISTS (SELECT 1 FROM photo_analysis s WHERE s.work_id = a.work_id \
                 AND s.slot = ?{} AND s.model = ?{})",
                params.len() - 1,
                params.len()
            )
        })
        .collect::<Vec<_>>()
        .join(" OR ");
    params.push(after.map_or(Value::Null, |work| id(work.into_uuid())));
    let after_param = params.len();
    params.push(Value::Integer(i64::from(limit.max(1))));
    // Ids are UUIDv7, so the newest upload sorts first.
    let found = assets(
        conn,
        &format!(
            "a.derived = 1 AND a.media = 'still' AND {ANALYSABLE} AND ({missing}) \
             AND (?{after_param} IS NULL OR a.work_id < ?{after_param}) \
             ORDER BY a.work_id DESC LIMIT ?{}",
            params.len()
        ),
        params,
    )
    .await?;
    let mut out = Vec::with_capacity(found.len());
    for asset in found {
        let mut rows = conn
            .query(
                "SELECT slot, model FROM photo_analysis WHERE work_id = ?1",
                vec![id(asset.work_id.into_uuid())],
            )
            .await
            .map_err(map_turso)?;
        let mut done = HashSet::new();
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            done.insert((
                col_text(&row.get_value(0).map_err(map_turso)?)?.to_string(),
                col_text(&row.get_value(1).map_err(map_turso)?)?.to_string(),
            ));
        }
        let slots = slots
            .iter()
            .filter(|slot| !done.contains(&(slot.slot.clone(), slot.model.clone())))
            .map(|slot| slot.slot.clone())
            .collect();
        out.push(PendingAnalysis { asset, slots });
    }
    Ok(out)
}

pub(crate) async fn progress(
    conn: &Connection,
    library: LibraryId,
    slots: &[AnalysisSlot],
) -> StorageResult<Vec<SlotProgress>> {
    let mut out = Vec::with_capacity(slots.len());
    for slot in slots {
        let mut rows = conn
            .query(
                &format!(
                    "SELECT COUNT(*), \
                     COALESCE(SUM(CASE WHEN s.state = 1 THEN 1 ELSE 0 END), 0), \
                     COALESCE(SUM(CASE WHEN s.state = 2 THEN 1 ELSE 0 END), 0) \
                     FROM photo_assets a LEFT JOIN photo_analysis s \
                     ON s.work_id = a.work_id AND s.slot = ?2 AND s.model = ?3 \
                     WHERE a.library_id = ?1 AND a.media = 'still' AND {ANALYSABLE}"
                ),
                vec![
                    library_value(library),
                    Value::Text(slot.slot.clone()),
                    Value::Text(slot.model.clone()),
                ],
            )
            .await
            .map_err(map_turso)?;
        let row = rows
            .next()
            .await
            .map_err(map_turso)?
            .ok_or_else(|| StorageError::Backend("no count".into()))?;
        let count = |index: usize| -> StorageResult<u64> {
            Ok(u64::try_from(col_int(&row.get_value(index).map_err(map_turso)?)?).unwrap_or(0))
        };
        let (total, analysed, failed) = (count(0)?, count(1)?, count(2)?);
        out.push(SlotProgress {
            slot: slot.slot.clone(),
            analysed,
            failed,
            pending: total.saturating_sub(analysed + failed),
        });
    }
    Ok(out)
}

async fn library_of(conn: &Connection, work: WorkId) -> StorageResult<LibraryId> {
    let mut rows = conn
        .query(
            "SELECT library_id FROM photo_assets WHERE work_id = ?1",
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or(StorageError::NotFound)?;
    Ok(LibraryId::from_uuid(uuid_at(&row, 0)?))
}

async fn upsert_vector(
    conn: &Connection,
    kind: &str,
    target: uuid::Uuid,
    namespace: &str,
    vector: &[f32],
) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM embeddings WHERE target_kind = ?1 AND target_id = ?2",
        vec![Value::Text(kind.to_string()), id(target)],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "INSERT INTO embeddings (target_kind, target_id, namespace, model_id, dimensions, \
         vector_blob, updated_at) VALUES (?1, ?2, ?3, ?3, ?4, ?5, ?6)",
        vec![
            Value::Text(kind.to_string()),
            id(target),
            Value::Text(namespace.to_string()),
            Value::Integer(vector.len() as i64),
            encode(vector)?,
            Value::Text(dt_to_text(OffsetDateTime::now_utc())?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// An existing detection, as it matters to its replacement.
struct OldDetection {
    id: uuid::Uuid,
    bbox: NormalizedBox,
    cluster: Option<uuid::Uuid>,
    by_user: bool,
    rejected: Vec<uuid::Uuid>,
}

async fn replace_detections(
    conn: &Connection,
    work: WorkId,
    library: LibraryId,
    kind: DetectionKind,
    slot: &AnalysisSlot,
    found: &[NewDetection],
) -> StorageResult<()> {
    let mut rows = conn
        .query(
            "SELECT id, x, y, w, h, cluster_id, by_user FROM photo_detections \
             WHERE work_id = ?1 AND kind = ?2",
            vec![id(work.into_uuid()), Value::Text(kind.as_str().into())],
        )
        .await
        .map_err(map_turso)?;
    let mut old = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        old.push(OldDetection {
            id: uuid_at(&row, 0)?,
            bbox: NormalizedBox {
                x: real_at(&row, 1)?,
                y: real_at(&row, 2)?,
                width: real_at(&row, 3)?,
                height: real_at(&row, 4)?,
            },
            cluster: opt_uuid_at(&row, 5)?,
            by_user: int_at(&row, 6)? != 0,
            rejected: Vec::new(),
        });
    }
    drop(rows);
    for detection in &mut old {
        let mut rows = conn
            .query(
                "SELECT cluster_id FROM photo_detection_rejections WHERE detection_id = ?1",
                vec![id(detection.id)],
            )
            .await
            .map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            detection.rejected.push(uuid_at(&row, 0)?);
        }
    }
    for detection in &old {
        conn.execute(
            "DELETE FROM embeddings WHERE target_kind = ?1 AND target_id = ?2",
            vec![
                Value::Text(DETECTION_EMBEDDING_TARGET.into()),
                id(detection.id),
            ],
        )
        .await
        .map_err(map_turso)?;
        conn.execute(
            "DELETE FROM photo_detections WHERE id = ?1",
            vec![id(detection.id)],
        )
        .await
        .map_err(map_turso)?;
    }
    let mut taken = vec![false; old.len()];
    for detection in found {
        // The same face found again keeps whom it was taken for, and what
        // its owner said about it.
        let heir = old
            .iter()
            .enumerate()
            .filter(|(index, _)| !taken[*index])
            .map(|(index, previous)| (index, previous.bbox.iou(&detection.bbox)))
            .filter(|(_, iou)| *iou >= SAME_DETECTION_IOU)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index);
        let (cluster, by_user, rejected) = match heir {
            Some(index) => {
                taken[index] = true;
                let previous = &old[index];
                (
                    previous.cluster,
                    previous.by_user,
                    previous.rejected.clone(),
                )
            }
            None => (None, false, Vec::new()),
        };
        let landmarks = serde_json::to_string(&detection.landmarks)
            .map_err(|e| StorageError::Backend(Box::new(e)))?;
        conn.execute(
            "INSERT INTO photo_detections (id, work_id, library_id, kind, x, y, w, h, landmarks, \
             score, quality, label, cluster_id, by_user) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, \
             (SELECT id FROM photo_clusters WHERE id = ?13), ?14)",
            vec![
                id(detection.id.into_uuid()),
                id(work.into_uuid()),
                library_value(library),
                Value::Text(kind.as_str().into()),
                Value::Real(f64::from(detection.bbox.x)),
                Value::Real(f64::from(detection.bbox.y)),
                Value::Real(f64::from(detection.bbox.width)),
                Value::Real(f64::from(detection.bbox.height)),
                Value::Text(landmarks),
                Value::Real(f64::from(detection.score)),
                Value::Real(f64::from(detection.quality)),
                detection
                    .label
                    .as_ref()
                    .map_or(Value::Null, |label| Value::Text(label.clone())),
                cluster.map_or(Value::Null, id),
                Value::Integer(i64::from(by_user)),
            ],
        )
        .await
        .map_err(map_turso)?;
        for cluster in rejected {
            conn.execute(
                "INSERT OR IGNORE INTO photo_detection_rejections (detection_id, cluster_id) \
                 SELECT ?1, id FROM photo_clusters WHERE id = ?2",
                vec![id(detection.id.into_uuid()), id(cluster)],
            )
            .await
            .map_err(map_turso)?;
        }
        upsert_vector(
            conn,
            DETECTION_EMBEDDING_TARGET,
            detection.id.into_uuid(),
            &slot.model,
            &detection.vector,
        )
        .await?;
    }
    // Their faces came back with new vectors, and the ones not found again
    // are gone from them.
    let carried: Vec<uuid::Uuid> = old.iter().filter_map(|d| d.cluster).collect();
    super::photo_clustering::clear_centroids(conn, &carried).await?;
    Ok(())
}

/// Find the tag `(namespace, slug)` or make it under `parent`. Losing the
/// race to make it reruns the transaction, which then finds it.
async fn tag(
    conn: &Connection,
    namespace: &str,
    slug: &str,
    display: &str,
    parent: Option<TagId>,
) -> StorageResult<TagId> {
    if let Some(existing) = crate::repo::tags::get_by_slug(conn, namespace, slug).await? {
        if existing.display != display || existing.parent_id != parent {
            crate::repo::tags::upsert(
                conn,
                &Tag {
                    display: display.to_string(),
                    parent_id: parent,
                    ..existing.clone()
                },
            )
            .await?;
        }
        return Ok(existing.id);
    }
    let tag = Tag {
        id: TagId::new(),
        namespace: namespace.to_string(),
        slug: slug.to_string(),
        display: display.to_string(),
        parent_id: parent,
        metadata: serde_json::json!({}).into(),
    };
    crate::repo::tags::upsert(conn, &tag)
        .await
        .map_err(|error| match error {
            StorageError::Constraint(reason) => StorageError::Transient(reason),
            other => other,
        })
}

async fn replace_tags(
    conn: &Connection,
    work: WorkId,
    source: &str,
    tags: &[TagId],
) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM tag_assignments WHERE target_kind = 'work' AND target_id = ?1 AND source = ?2",
        vec![id(work.into_uuid()), Value::Text(source.to_string())],
    )
    .await
    .map_err(map_turso)?;
    for tag in tags {
        crate::repo::tags::assign(
            conn,
            *tag,
            TagTarget::Work(work),
            1.0,
            source,
            &serde_json::json!({}),
        )
        .await?;
    }
    Ok(())
}

async fn place_tags(conn: &Connection, places: &[PlaceTag]) -> StorageResult<Vec<TagId>> {
    let mut parent = None;
    let mut ids = Vec::with_capacity(places.len());
    for place in places {
        let id = tag(
            conn,
            PLACE_TAG_NAMESPACE,
            &place.slug,
            &place.display,
            parent,
        )
        .await?;
        ids.push(id);
        parent = Some(id);
    }
    Ok(ids)
}

/// Latitude and longitude, which is what a place is found from.
fn position(location: Option<PhotoLocation>) -> Option<(f64, f64)> {
    location.map(|l| (l.latitude, l.longitude))
}

/// Forget where `work` was found to be, after its location changed: its
/// place tags go, and the places slot runs again.
pub(crate) async fn forget_places(conn: &Connection, work: WorkId) -> StorageResult<()> {
    replace_tags(conn, work, PLACE_SOURCE, &[]).await?;
    conn.execute(
        "DELETE FROM photo_analysis WHERE work_id = ?1 AND slot = ?2",
        vec![id(work.into_uuid()), Value::Text(PLACES_SLOT.to_string())],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// Returns the photo's library.
pub(crate) async fn record(conn: &Connection, record: &AnalysisRecord) -> StorageResult<LibraryId> {
    let work = record.work_id;
    let library = library_of(conn, work).await?;
    // Places found for where the photo was before it was moved meanwhile are
    // left for the slot to find again.
    let mut places = record.places.as_ref();
    let mut slots: Vec<&(AnalysisSlot, SlotOutcome)> = record.slots.iter().collect();
    if slots.iter().any(|(slot, _)| slot.slot == PLACES_SLOT) {
        let now = crate::repo::photos::get_asset(conn, work)
            .await?
            .ok_or(StorageError::NotFound)?
            .location;
        if position(now) != position(record.located) {
            places = None;
            slots.retain(|(slot, _)| slot.slot != PLACES_SLOT);
        }
    }
    if let Some((slot, vector)) = &record.semantic {
        upsert_vector(
            conn,
            PHOTO_EMBEDDING_TARGET,
            work.into_uuid(),
            &slot.model,
            vector,
        )
        .await?;
    }
    if let Some((slot, faces)) = &record.faces {
        replace_detections(conn, work, library, DetectionKind::Face, slot, faces).await?;
    }
    if let Some((slot, pets)) = &record.pets {
        replace_detections(conn, work, library, DetectionKind::Pet, slot, pets).await?;
    }
    if let Some(text) = &record.text {
        conn.execute(
            "DELETE FROM photo_text WHERE work_id = ?1",
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
        if !text.trim().is_empty() {
            conn.execute(
                "INSERT INTO photo_text (work_id, library_id, text) VALUES (?1, ?2, ?3)",
                vec![
                    id(work.into_uuid()),
                    library_value(library),
                    Value::Text(text.clone()),
                ],
            )
            .await
            .map_err(map_turso)?;
        }
    }
    if let Some(labels) = &record.labels {
        let mut ids = Vec::with_capacity(labels.len());
        for (slug, display) in labels {
            ids.push(tag(conn, PHOTO_LABEL_TAG_NAMESPACE, slug, display, None).await?);
        }
        replace_tags(conn, work, LABEL_SOURCE, &ids).await?;
    }
    if let Some(places) = places {
        let ids = place_tags(conn, places).await?;
        replace_tags(conn, work, PLACE_SOURCE, &ids).await?;
    }
    if let Some(phash) = record.phash {
        conn.execute(
            "INSERT INTO photo_hashes (work_id, library_id, phash) VALUES (?1, ?2, ?3) \
             ON CONFLICT(work_id) DO UPDATE SET phash = excluded.phash",
            vec![
                id(work.into_uuid()),
                library_value(library),
                Value::Integer(phash as i64),
            ],
        )
        .await
        .map_err(map_turso)?;
        super::photo_duplicates::pair_by_picture(conn, library, work, phash).await?;
    }
    if record.semantic.is_some() {
        super::photo_duplicates::pair_by_moment(conn, work).await?;
    }
    let now = dt_to_text(OffsetDateTime::now_utc())?;
    for (slot, outcome) in slots {
        conn.execute(
            "INSERT INTO photo_analysis (work_id, slot, model, state, analysed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(work_id, slot) DO UPDATE SET \
             model = excluded.model, state = excluded.state, analysed_at = excluded.analysed_at",
            vec![
                id(work.into_uuid()),
                Value::Text(slot.slot.clone()),
                Value::Text(slot.model.clone()),
                Value::Integer(match outcome {
                    SlotOutcome::Analysed => 1,
                    SlotOutcome::Failed => 2,
                }),
                Value::Text(now.clone()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(library)
}

pub(crate) async fn prune_vectors(conn: &Connection) -> StorageResult<u64> {
    let photos = conn
        .execute(
            "DELETE FROM embeddings WHERE target_kind = 'photo' \
             AND target_id NOT IN (SELECT work_id FROM photo_assets)",
            Vec::<Value>::new(),
        )
        .await
        .map_err(map_turso)?;
    let detections = conn
        .execute(
            "DELETE FROM embeddings WHERE target_kind = 'detection' \
             AND target_id NOT IN (SELECT id FROM photo_detections)",
            Vec::<Value>::new(),
        )
        .await
        .map_err(map_turso)?;
    Ok(photos + detections)
}

// ---- Search ------------------------------------------------------------

async fn work_ids(conn: &Connection, sql: &str, params: Vec<Value>) -> StorageResult<Vec<WorkId>> {
    let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(WorkId::from_uuid(uuid_at(&row, 0)?));
    }
    Ok(out)
}

/// Escapes `%`, `_` and `\` for a `LIKE … ESCAPE '\'` pattern.
fn like_escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

pub(crate) async fn search_lists(
    conn: &Connection,
    library: LibraryId,
    query: &PhotoSearchQuery,
) -> StorageResult<PhotoSearchLists> {
    let limit = Value::Integer(i64::from(query.limit.max(1)));
    // The semantic list is the caller's, from the library's vector index.
    let mut lists = PhotoSearchLists::default();
    if !query.words.is_empty() {
        // The index is consulted only with its match alone in a subquery.
        lists.text = work_ids(
            conn,
            &format!(
                "SELECT a.work_id FROM photo_assets a \
                 JOIN (SELECT t.work_id, fts_score(t.text, ?1) AS score FROM photo_text t \
                       WHERE fts_match(t.text, ?1)) m ON m.work_id = a.work_id \
                 WHERE a.library_id = ?2 AND {LISTED} ORDER BY m.score DESC LIMIT ?3"
            ),
            vec![
                Value::Text(query.words.clone()),
                library_value(library),
                limit.clone(),
            ],
        )
        .await?;
    }
    let text = query.text.trim();
    if !text.is_empty() {
        let exact = Value::Text(text.to_string());
        let contained = Value::Text(format!("%{}%", like_escape(text)));
        for (namespace, field) in [
            (PLACE_TAG_NAMESPACE, "place"),
            (PHOTO_LABEL_TAG_NAMESPACE, "label"),
        ] {
            let found = work_ids(
                conn,
                &format!(
                    "SELECT a.work_id FROM photo_assets a \
                     JOIN tag_assignments ta ON ta.target_kind = 'work' AND ta.target_id = a.work_id \
                     JOIN tags t ON t.id = ta.tag_id \
                     WHERE t.namespace = ?1 AND (LOWER(t.display) = ?2 OR LOWER(t.slug) = ?2 \
                         OR (LENGTH(?2) > 2 AND LOWER(t.display) LIKE ?3 ESCAPE '\\')) \
                     AND a.library_id = ?4 AND {LISTED} \
                     GROUP BY a.work_id ORDER BY MAX(a.taken_at) DESC LIMIT ?5"
                ),
                vec![
                    Value::Text(namespace.to_string()),
                    exact.clone(),
                    contained.clone(),
                    library_value(library),
                    limit.clone(),
                ],
            )
            .await?;
            lists.named.extend(
                found
                    .into_iter()
                    .map(|work_id| PhotoTextHit { work_id, field }),
            );
        }
        for (kind, field) in [(DetectionKind::Face, "person"), (DetectionKind::Pet, "pet")] {
            let found = work_ids(
                conn,
                &format!(
                    "SELECT a.work_id FROM photo_assets a \
                     JOIN photo_detections d ON d.work_id = a.work_id \
                     JOIN photo_clusters c ON c.id = d.cluster_id \
                     WHERE c.library_id = ?1 AND c.kind = ?2 AND c.name IS NOT NULL \
                     AND (LOWER(c.name) = ?3 OR LOWER(c.name) LIKE ?4 ESCAPE '\\') \
                     AND a.library_id = ?1 AND {LISTED} \
                     GROUP BY a.work_id ORDER BY MAX(a.taken_at) DESC LIMIT ?5"
                ),
                vec![
                    library_value(library),
                    Value::Text(kind.as_str().into()),
                    exact.clone(),
                    Value::Text(format!("{}%", like_escape(text))),
                    limit.clone(),
                ],
            )
            .await?;
            lists.named.extend(
                found
                    .into_iter()
                    .map(|work_id| PhotoTextHit { work_id, field }),
            );
        }
        let cameras = work_ids(
            conn,
            &format!(
                "SELECT a.work_id FROM photo_assets a WHERE a.library_id = ?1 AND {LISTED} \
                 AND LENGTH(?2) > 2 AND (LOWER(COALESCE(a.camera_make, '') || ' ' || \
                     COALESCE(a.camera_model, '')) LIKE ?2 ESCAPE '\\' \
                     OR LOWER(COALESCE(a.lens, '')) LIKE ?2 ESCAPE '\\') \
                 ORDER BY a.taken_at DESC LIMIT ?3"
            ),
            vec![library_value(library), contained, limit.clone()],
        )
        .await?;
        lists
            .named
            .extend(cameras.into_iter().map(|work_id| PhotoTextHit {
                work_id,
                field: "camera",
            }));
    }
    if let Some((from, to)) = query.taken_between {
        lists.dated = work_ids(
            conn,
            &format!(
                "SELECT a.work_id FROM photo_assets a WHERE a.library_id = ?1 AND {LISTED} \
                 AND a.taken_at >= ?2 AND a.taken_at < ?3 ORDER BY a.taken_at DESC LIMIT ?4"
            ),
            vec![
                library_value(library),
                Value::Text(dt_to_text(from)?),
                Value::Text(dt_to_text(to)?),
                limit,
            ],
        )
        .await?;
    }
    Ok(lists)
}

pub(crate) async fn assets_in(
    conn: &Connection,
    library: LibraryId,
    ids: &[WorkId],
) -> StorageResult<Vec<PhotoAsset>> {
    // By id alone: beside `library_id`, Turso reads the whole library
    // through its index rather than look each id up.
    let mut by_id: HashMap<WorkId, PhotoAsset> = HashMap::with_capacity(ids.len());
    for chunk in ids.chunks(500) {
        let placeholders = (1..=chunk.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let found = assets(
            conn,
            &format!("a.work_id IN ({placeholders}) AND {LISTED}"),
            chunk.iter().map(|work| id(work.into_uuid())).collect(),
        )
        .await?;
        by_id.extend(
            found
                .into_iter()
                .filter(|asset| asset.library_id == library)
                .map(|asset| (asset.work_id, asset)),
        );
    }
    Ok(ids.iter().filter_map(|work| by_id.remove(work)).collect())
}

// ---- People and pets ---------------------------------------------------

pub(crate) async fn detection_vectors(
    conn: &Connection,
    library: LibraryId,
    kind: DetectionKind,
    namespace: &str,
) -> StorageResult<Vec<DetectionVector>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT d.id, d.work_id, d.cluster_id, d.by_user, d.quality, e.vector_blob \
                 FROM photo_detections d \
                 JOIN photo_assets a ON a.work_id = d.work_id \
                 JOIN embeddings e ON e.target_kind = 'detection' AND e.target_id = d.id \
                 WHERE d.library_id = ?1 AND d.kind = ?2 AND e.namespace = ?3 AND {ANALYSABLE} \
                 ORDER BY d.id"
            ),
            vec![
                library_value(library),
                Value::Text(kind.as_str().into()),
                Value::Text(namespace.to_string()),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(DetectionVector {
            id: PhotoDetectionId::from_uuid(uuid_at(&row, 0)?),
            work_id: WorkId::from_uuid(uuid_at(&row, 1)?),
            cluster_id: opt_uuid_at(&row, 2)?.map(PhotoClusterId::from_uuid),
            by_user: int_at(&row, 3)? != 0,
            quality: real_at(&row, 4)?,
            vector: decode(col_blob(&row.get_value(5).map_err(map_turso)?)?),
            rejected: Vec::new(),
        });
    }
    drop(rows);
    let mut rows = conn
        .query(
            "SELECT r.detection_id, r.cluster_id FROM photo_detection_rejections r \
             JOIN photo_detections d ON d.id = r.detection_id \
             WHERE d.library_id = ?1 AND d.kind = ?2",
            vec![library_value(library), Value::Text(kind.as_str().into())],
        )
        .await
        .map_err(map_turso)?;
    let mut rejected: HashMap<PhotoDetectionId, Vec<PhotoClusterId>> = HashMap::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        rejected
            .entry(PhotoDetectionId::from_uuid(uuid_at(&row, 0)?))
            .or_default()
            .push(PhotoClusterId::from_uuid(uuid_at(&row, 1)?));
    }
    for detection in &mut out {
        if let Some(clusters) = rejected.remove(&detection.id) {
            detection.rejected = clusters;
        }
    }
    Ok(out)
}

pub(crate) async fn libraries_unclustered(
    conn: &Connection,
    kind: DetectionKind,
) -> StorageResult<Vec<LibraryId>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT DISTINCT d.library_id FROM photo_detections d \
                 JOIN photo_assets a ON a.work_id = d.work_id \
                 WHERE d.kind = ?1 AND d.cluster_id IS NULL AND d.by_user = 0 \
                 AND d.considered = 0 AND {ANALYSABLE}"
            ),
            vec![Value::Text(kind.as_str().into())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(LibraryId::from_uuid(uuid_at(&row, 0)?));
    }
    Ok(out)
}

/// The cluster `cluster` in `library` of `kind`, with whether it's
/// confirmed; [`StorageError::NotFound`] if there's none.
async fn cluster_row(
    conn: &Connection,
    library: LibraryId,
    cluster: PhotoClusterId,
) -> StorageResult<(DetectionKind, bool)> {
    let mut rows = conn
        .query(
            "SELECT kind, confirmed FROM photo_clusters WHERE id = ?1 AND library_id = ?2",
            vec![id(cluster.into_uuid()), library_value(library)],
        )
        .await
        .map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or(StorageError::NotFound)?;
    let kind = DetectionKind::parse(col_text(&row.get_value(0).map_err(map_turso)?)?)
        .ok_or_else(|| StorageError::Backend("unknown detection kind".into()))?;
    Ok((kind, int_at(&row, 1)? != 0))
}

async fn create_cluster(
    conn: &Connection,
    library: LibraryId,
    kind: DetectionKind,
    cluster: PhotoClusterId,
    confirmed: bool,
) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO photo_clusters (id, library_id, kind, confirmed, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        vec![
            id(cluster.into_uuid()),
            library_value(library),
            Value::Text(kind.as_str().into()),
            Value::Integer(i64::from(confirmed)),
            Value::Text(dt_to_text(OffsetDateTime::now_utc())?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// Moves an automatically placed detection, unless its owner said it isn't
/// `cluster`.
async fn auto_assign(
    conn: &Connection,
    library: LibraryId,
    kind: DetectionKind,
    detection: PhotoDetectionId,
    cluster: PhotoClusterId,
) -> StorageResult<()> {
    conn.execute(
        "UPDATE photo_detections SET cluster_id = ?3 \
         WHERE id = ?1 AND library_id = ?2 AND kind = ?4 AND by_user = 0 \
         AND NOT EXISTS (SELECT 1 FROM photo_detection_rejections r \
             WHERE r.detection_id = ?1 AND r.cluster_id = ?3)",
        vec![
            id(detection.into_uuid()),
            library_value(library),
            id(cluster.into_uuid()),
            Value::Text(kind.as_str().into()),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

async fn drop_empty_clusters(
    conn: &Connection,
    library: LibraryId,
    kind: DetectionKind,
) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM photo_clusters WHERE library_id = ?1 AND kind = ?2 AND confirmed = 0 \
         AND NOT EXISTS (SELECT 1 FROM photo_detections d WHERE d.cluster_id = photo_clusters.id)",
        vec![library_value(library), Value::Text(kind.as_str().into())],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// The cluster `detection` is in, if any.
async fn cluster_of(conn: &Connection, detection: uuid::Uuid) -> StorageResult<Option<uuid::Uuid>> {
    let mut rows = conn
        .query(
            "SELECT cluster_id FROM photo_detections WHERE id = ?1",
            vec![id(detection)],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => opt_uuid_at(&row, 0),
        None => Ok(None),
    }
}

pub(crate) async fn apply_plan(
    conn: &Connection,
    library: LibraryId,
    kind: DetectionKind,
    plan: &ClusterPlan,
) -> StorageResult<()> {
    let mut touched = HashSet::new();
    let mut created = HashSet::new();
    for (cluster, members) in &plan.create {
        create_cluster(conn, library, kind, *cluster, false).await?;
        created.insert(cluster.into_uuid());
        for detection in members {
            touched.extend(cluster_of(conn, detection.into_uuid()).await?);
            auto_assign(conn, library, kind, *detection, *cluster).await?;
        }
    }
    for (detection, cluster) in &plan.assign {
        // Merged away by hand since the plan was made.
        let Ok((of_kind, _)) = cluster_row(conn, library, *cluster).await else {
            continue;
        };
        if of_kind == kind {
            touched.extend(cluster_of(conn, detection.into_uuid()).await?);
            touched.insert(cluster.into_uuid());
            auto_assign(conn, library, kind, *detection, *cluster).await?;
        }
    }
    super::photo_clustering::settle_plan(conn, library, kind, plan, &touched, &created).await?;
    drop_empty_clusters(conn, library, kind).await
}

const DETECTION_COLUMNS: &str =
    "d.id, d.work_id, d.kind, d.x, d.y, d.w, d.h, d.quality, d.label, d.cluster_id";

fn detection_from_row(row: &Row) -> StorageResult<PhotoDetection> {
    Ok(PhotoDetection {
        id: PhotoDetectionId::from_uuid(uuid_at(row, 0)?),
        work_id: WorkId::from_uuid(uuid_at(row, 1)?),
        kind: DetectionKind::parse(col_text(&row.get_value(2).map_err(map_turso)?)?)
            .ok_or_else(|| StorageError::Backend("unknown detection kind".into()))?,
        bbox: NormalizedBox {
            x: real_at(row, 3)?,
            y: real_at(row, 4)?,
            width: real_at(row, 5)?,
            height: real_at(row, 6)?,
        },
        quality: real_at(row, 7)?,
        label: col_text_opt(&row.get_value(8).map_err(map_turso)?)?,
        cluster_id: opt_uuid_at(row, 9)?.map(PhotoClusterId::from_uuid),
    })
}

async fn detections(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<PhotoDetection>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT {DETECTION_COLUMNS} FROM photo_detections d \
                 JOIN photo_assets a ON a.work_id = d.work_id WHERE {ANALYSABLE} AND {clause}"
            ),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(detection_from_row(&row)?);
    }
    Ok(out)
}

pub(crate) async fn clusters(
    conn: &Connection,
    library: LibraryId,
    kind: Option<DetectionKind>,
    cluster: Option<PhotoClusterId>,
    include_hidden: bool,
) -> StorageResult<Vec<PhotoCluster>> {
    let mut params = vec![library_value(library)];
    let mut clause = String::from("c.library_id = ?1");
    if let Some(kind) = kind {
        params.push(Value::Text(kind.as_str().into()));
        clause.push_str(&format!(" AND c.kind = ?{}", params.len()));
    }
    if let Some(cluster) = cluster {
        params.push(id(cluster.into_uuid()));
        clause.push_str(&format!(" AND c.id = ?{}", params.len()));
    }
    if !include_hidden {
        clause.push_str(" AND c.hidden = 0");
    }
    let mut rows = conn
        .query(
            &format!(
                "SELECT c.id, c.kind, c.name, c.hidden, c.confirmed, c.cover_id \
                 FROM photo_clusters c WHERE {clause}"
            ),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut found = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        found.push((
            PhotoClusterId::from_uuid(uuid_at(&row, 0)?),
            DetectionKind::parse(col_text(&row.get_value(1).map_err(map_turso)?)?)
                .ok_or_else(|| StorageError::Backend("unknown detection kind".into()))?,
            col_text_opt(&row.get_value(2).map_err(map_turso)?)?,
            int_at(&row, 3)? != 0,
            int_at(&row, 4)? != 0,
            opt_uuid_at(&row, 5)?,
        ));
    }
    drop(rows);
    let mut out = Vec::with_capacity(found.len());
    for (cluster, kind, name, hidden, confirmed, chosen) in found {
        let (asset_count, cover) = cluster_summary(conn, cluster, chosen).await?;
        // A cluster whose every photo is in the trash isn't shown.
        if asset_count == 0 {
            continue;
        }
        let cover = match cover {
            Some(cover) => detections(conn, "d.id = ?1", vec![id(cover)])
                .await?
                .into_iter()
                .next(),
            None => None,
        };
        out.push(PhotoCluster {
            id: cluster,
            library_id: library,
            kind,
            name,
            hidden,
            confirmed,
            asset_count,
            cover,
        });
    }
    out.sort_by(|a, b| {
        (
            a.name.is_none(),
            std::cmp::Reverse(a.asset_count),
            a.id.into_uuid(),
        )
            .cmp(&(
                b.name.is_none(),
                std::cmp::Reverse(b.asset_count),
                b.id.into_uuid(),
            ))
    });
    Ok(out)
}

/// How many listed photos `cluster` is in, and the detection standing for
/// it: `chosen` while it's listed, else its best. One read of its members,
/// as picking the best in SQL sorts them all.
async fn cluster_summary(
    conn: &Connection,
    cluster: PhotoClusterId,
    chosen: Option<uuid::Uuid>,
) -> StorageResult<(u32, Option<uuid::Uuid>)> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT d.id, d.work_id, d.quality FROM photo_detections d \
                 JOIN photo_assets a ON a.work_id = d.work_id \
                 WHERE d.cluster_id = ?1 AND {LISTED}"
            ),
            vec![id(cluster.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut works = HashSet::new();
    let mut best: Option<(f32, uuid::Uuid)> = None;
    let mut chosen_listed = false;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let detection = uuid_at(&row, 0)?;
        works.insert(uuid_at(&row, 1)?);
        let quality = real_at(&row, 2)?;
        chosen_listed |= chosen == Some(detection);
        // Highest quality first, then the lowest id.
        if best.is_none_or(|(q, d)| quality > q || (quality == q && detection < d)) {
            best = Some((quality, detection));
        }
    }
    let cover = if chosen_listed {
        chosen
    } else {
        best.map(|(_, detection)| detection)
    };
    Ok((u32::try_from(works.len()).unwrap_or(u32::MAX), cover))
}

pub(crate) async fn cluster(
    conn: &Connection,
    library: LibraryId,
    cluster: PhotoClusterId,
) -> StorageResult<Option<PhotoCluster>> {
    Ok(clusters(conn, library, None, Some(cluster), true)
        .await?
        .into_iter()
        .next())
}

pub(crate) async fn cluster_assets(
    conn: &Connection,
    library: LibraryId,
    cluster: PhotoClusterId,
    limit: u32,
    offset: u32,
) -> StorageResult<Vec<PhotoAsset>> {
    member_page(conn, library, Members::Cluster(cluster), limit, offset).await
}

// ---- Pages of a place's or a person's photos ---------------------------

/// Whose photos a page lists.
#[derive(Clone, Copy)]
enum Members {
    Place(TagId),
    Cluster(PhotoClusterId),
}

/// How many times a page's end a set's photos must number before the page
/// is read down the timeline rather than from the set. Down the timeline a
/// page reads about its end over the set's share of the library; from the
/// set, every one of its photos.
const DENSE: u32 = 20;

impl Members {
    fn key(self) -> Value {
        match self {
            Self::Place(tag) => id(tag.into_uuid()),
            Self::Cluster(cluster) => id(cluster.into_uuid()),
        }
    }

    /// How many of its photos there are up to `?2`, in any library, given
    /// its key as `?1`.
    fn count_sql(self) -> &'static str {
        match self {
            Self::Place(_) => {
                "SELECT COUNT(*) FROM (SELECT 1 FROM tag_assignments \
                 WHERE tag_id = ?1 AND target_kind = 'work' LIMIT ?2)"
            }
            Self::Cluster(_) => {
                "SELECT COUNT(*) FROM (SELECT 1 FROM photo_detections \
                 WHERE cluster_id = ?1 LIMIT ?2)"
            }
        }
    }

    /// Its photos `a`, each looked up by id from the set, given its key as
    /// `?1`. A photo may come more than once.
    fn source_sql(self) -> &'static str {
        match self {
            Self::Place(_) => {
                "tag_assignments ta CROSS JOIN photo_assets a \
                 WHERE ta.tag_id = ?1 AND ta.target_kind = 'work' AND a.work_id = ta.target_id"
            }
            Self::Cluster(_) => {
                "photo_detections d CROSS JOIN photo_assets a \
                 WHERE d.cluster_id = ?1 AND a.work_id = d.work_id"
            }
        }
    }

    /// Whether photo `a` is one of them, given its key as `?1`.
    fn holds_sql(self) -> &'static str {
        match self {
            Self::Place(_) => {
                "EXISTS (SELECT 1 FROM tag_assignments ta \
                 WHERE ta.tag_id = ?1 AND ta.target_kind = 'work' AND ta.target_id = a.work_id)"
            }
            // Turso would otherwise read the cluster's every detection for
            // each photo.
            Self::Cluster(_) => {
                "EXISTS (SELECT 1 FROM photo_detections d INDEXED BY photo_detections_work \
                 WHERE d.work_id = a.work_id AND d.cluster_id = ?1)"
            }
        }
    }
}

/// A page of `members`' listed photos in `library`, newest first.
///
/// Beside `library_id`, Turso reads the whole library and sorts it for any
/// page. A set with many photos is read down `photo_assets_timeline`,
/// which stops at the page's end; a smaller one has each of its photos
/// looked up (the `CROSS JOIN` keeps that order) and ordered here.
async fn member_page(
    conn: &Connection,
    library: LibraryId,
    members: Members,
    limit: u32,
    offset: u32,
) -> StorageResult<Vec<PhotoAsset>> {
    let limit = limit.max(1);
    let cap = offset.saturating_add(limit).saturating_mul(DENSE);
    let mut rows = conn
        .query(
            members.count_sql(),
            vec![members.key(), Value::Integer(i64::from(cap) + 1)],
        )
        .await
        .map_err(map_turso)?;
    let count = match rows.next().await.map_err(map_turso)? {
        Some(row) => int_at(&row, 0)?,
        None => 0,
    };
    drop(rows);
    let mut page = Vec::with_capacity(limit as usize);
    if count > i64::from(cap) {
        let mut rows = conn
            .query(
                &format!(
                    "SELECT a.work_id FROM photo_assets a INDEXED BY photo_assets_timeline \
                     WHERE a.library_id = ?2 AND {LISTED} AND {} \
                     ORDER BY a.taken_at DESC, a.work_id DESC LIMIT ?3 OFFSET ?4",
                    members.holds_sql()
                ),
                vec![
                    members.key(),
                    library_value(library),
                    Value::Integer(i64::from(limit)),
                    Value::Integer(i64::from(offset)),
                ],
            )
            .await
            .map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            page.push(WorkId::from_uuid(uuid_at(&row, 0)?));
        }
    } else {
        let mut rows = conn
            .query(
                &format!(
                    "SELECT a.taken_at, a.work_id FROM {} AND a.library_id = ?2 AND {LISTED}",
                    members.source_sql()
                ),
                vec![members.key(), library_value(library)],
            )
            .await
            .map_err(map_turso)?;
        let mut listed = Vec::new();
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            listed.push((
                col_text(&row.get_value(0).map_err(map_turso)?)?.to_string(),
                uuid_at(&row, 1)?,
            ));
        }
        listed.sort_unstable_by(|a, b| b.cmp(a));
        listed.dedup();
        page.extend(
            listed
                .into_iter()
                .skip(offset as usize)
                .take(limit as usize)
                .map(|(_, work)| WorkId::from_uuid(work)),
        );
    }
    assets_in(conn, library, &page).await
}

pub(crate) async fn detections_of(
    conn: &Connection,
    library: LibraryId,
    work: WorkId,
) -> StorageResult<Vec<PhotoDetection>> {
    detections(
        conn,
        "d.library_id = ?1 AND d.work_id = ?2 ORDER BY d.x",
        vec![library_value(library), id(work.into_uuid())],
    )
    .await
}

async fn require_cluster(
    conn: &Connection,
    library: LibraryId,
    cluster: PhotoClusterId,
) -> StorageResult<PhotoCluster> {
    crate::repo::photo_intelligence::cluster(conn, library, cluster)
        .await?
        .ok_or(StorageError::NotFound)
}

pub(crate) async fn rename_cluster(
    conn: &Connection,
    library: LibraryId,
    cluster: PhotoClusterId,
    name: Option<&str>,
) -> StorageResult<PhotoCluster> {
    let changed = conn
        .execute(
            "UPDATE photo_clusters SET name = ?3, confirmed = 1 WHERE id = ?1 AND library_id = ?2",
            vec![
                id(cluster.into_uuid()),
                library_value(library),
                name.map_or(Value::Null, |name| Value::Text(name.to_string())),
            ],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    require_cluster(conn, library, cluster).await
}

pub(crate) async fn set_cluster_hidden(
    conn: &Connection,
    library: LibraryId,
    cluster: PhotoClusterId,
    hidden: bool,
) -> StorageResult<PhotoCluster> {
    let changed = conn
        .execute(
            "UPDATE photo_clusters SET hidden = ?3, confirmed = 1 WHERE id = ?1 AND library_id = ?2",
            vec![
                id(cluster.into_uuid()),
                library_value(library),
                Value::Integer(i64::from(hidden)),
            ],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    require_cluster(conn, library, cluster).await
}

pub(crate) async fn merge_clusters(
    conn: &Connection,
    library: LibraryId,
    target: PhotoClusterId,
    sources: &[PhotoClusterId],
) -> StorageResult<PhotoCluster> {
    let (kind, _) = cluster_row(conn, library, target).await?;
    for source in sources {
        if *source == target {
            continue;
        }
        if cluster_row(conn, library, *source).await?.0 != kind {
            return Err(StorageError::InvalidInput(
                "a person and a pet can't be merged".into(),
            ));
        }
        // Merging says they're one: what was said against the target no
        // longer holds for what joins it.
        conn.execute(
            "UPDATE photo_detections SET cluster_id = ?2 WHERE cluster_id = ?1",
            vec![id(source.into_uuid()), id(target.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
        // A partner share limited to the one is limited to the other now.
        conn.execute(
            "INSERT OR IGNORE INTO partner_share_people (owner_id, cluster_id) \
             SELECT owner_id, ?2 FROM partner_share_people WHERE cluster_id = ?1",
            vec![id(source.into_uuid()), id(target.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
        conn.execute(
            "DELETE FROM photo_clusters WHERE id = ?1",
            vec![id(source.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    conn.execute(
        "UPDATE photo_clusters SET confirmed = 1 WHERE id = ?1",
        vec![id(target.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    super::photo_clustering::clear_centroids(conn, &[target.into_uuid()]).await?;
    require_cluster(conn, library, target).await
}

pub(crate) async fn split_cluster(
    conn: &Connection,
    library: LibraryId,
    members: &[PhotoDetectionId],
) -> StorageResult<PhotoCluster> {
    let mut kind = None;
    for member in members {
        let found = detections(
            conn,
            "d.id = ?1 AND d.library_id = ?2",
            vec![id(member.into_uuid()), library_value(library)],
        )
        .await?;
        let detection = found.first().ok_or(StorageError::NotFound)?;
        if kind.is_some_and(|kind| kind != detection.kind) {
            return Err(StorageError::InvalidInput(
                "a person and a pet can't be one".into(),
            ));
        }
        kind = Some(detection.kind);
    }
    let kind = kind.ok_or_else(|| StorageError::InvalidInput("nothing to split off".into()))?;
    let mut left = HashSet::new();
    for member in members {
        left.extend(cluster_of(conn, member.into_uuid()).await?);
    }
    let left: Vec<uuid::Uuid> = left.into_iter().collect();
    super::photo_clustering::clear_centroids(conn, &left).await?;
    let cluster = PhotoClusterId::new();
    create_cluster(conn, library, kind, cluster, true).await?;
    for member in members {
        conn.execute(
            "UPDATE photo_detections SET cluster_id = ?2, by_user = 1 WHERE id = ?1",
            vec![id(member.into_uuid()), id(cluster.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    require_cluster(conn, library, cluster).await
}

async fn require_detection(
    conn: &Connection,
    library: LibraryId,
    detection: PhotoDetectionId,
) -> StorageResult<PhotoDetection> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT {DETECTION_COLUMNS} FROM photo_detections d \
                 JOIN photo_assets a ON a.work_id = d.work_id \
                 WHERE d.id = ?1 AND d.library_id = ?2 AND {ANALYSABLE}"
            ),
            vec![id(detection.into_uuid()), library_value(library)],
        )
        .await
        .map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or(StorageError::NotFound)?;
    detection_from_row(&row)
}

pub(crate) async fn reject_detection(
    conn: &Connection,
    library: LibraryId,
    detection: PhotoDetectionId,
) -> StorageResult<PhotoDetection> {
    let found = require_detection(conn, library, detection).await?;
    if let Some(cluster) = found.cluster_id {
        conn.execute(
            "INSERT OR IGNORE INTO photo_detection_rejections (detection_id, cluster_id) \
             VALUES (?1, ?2)",
            vec![id(detection.into_uuid()), id(cluster.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
        conn.execute(
            "UPDATE photo_clusters SET confirmed = 1 WHERE id = ?1",
            vec![id(cluster.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
        super::photo_clustering::clear_centroids(conn, &[cluster.into_uuid()]).await?;
    }
    conn.execute(
        "UPDATE photo_detections SET cluster_id = NULL, by_user = 1 WHERE id = ?1",
        vec![id(detection.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    require_detection(conn, library, detection).await
}

pub(crate) async fn assign_detection(
    conn: &Connection,
    library: LibraryId,
    detection: PhotoDetectionId,
    cluster: PhotoClusterId,
) -> StorageResult<PhotoDetection> {
    let found = require_detection(conn, library, detection).await?;
    let (kind, _) = cluster_row(conn, library, cluster).await?;
    if kind != found.kind {
        return Err(StorageError::InvalidInput(
            "a person and a pet can't be one".into(),
        ));
    }
    conn.execute(
        "DELETE FROM photo_detection_rejections WHERE detection_id = ?1 AND cluster_id = ?2",
        vec![id(detection.into_uuid()), id(cluster.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "UPDATE photo_detections SET cluster_id = ?2, by_user = 1 WHERE id = ?1",
        vec![id(detection.into_uuid()), id(cluster.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "UPDATE photo_clusters SET confirmed = 1 WHERE id = ?1",
        vec![id(cluster.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    let changed: Vec<uuid::Uuid> = found
        .cluster_id
        .map(PhotoClusterId::into_uuid)
        .into_iter()
        .chain([cluster.into_uuid()])
        .collect();
    super::photo_clustering::clear_centroids(conn, &changed).await?;
    require_detection(conn, library, detection).await
}

// ---- Places ------------------------------------------------------------

/// A place tag's depth, from how its slug is made: `FR`, `FR.11`,
/// `geonames:2988507`.
fn place_level(slug: &str) -> u32 {
    if slug.starts_with("geonames:") {
        2
    } else if slug.contains('.') {
        1
    } else {
        0
    }
}

/// Every place `library`'s listed photos were taken at, the most photos
/// first, countries before regions before towns.
///
/// Two reads, each one pass, merged here: the library's listed photos down
/// its timeline, and every place's photos from its own tag. Joined in SQL,
/// Turso looks a photo up once for each of its places and reads the
/// library again for each place's cover.
pub(crate) async fn places(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Vec<PhotoPlace>> {
    let mut taken: HashMap<uuid::Uuid, String> = HashMap::new();
    let mut rows = conn
        .query(
            &format!(
                "SELECT a.work_id, a.taken_at FROM photo_assets a \
                 INDEXED BY photo_assets_timeline WHERE a.library_id = ?1 AND {LISTED}"
            ),
            vec![library_value(library)],
        )
        .await
        .map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        taken.insert(
            uuid_at(&row, 0)?,
            col_text(&row.get_value(1).map_err(map_turso)?)?.to_string(),
        );
    }
    drop(rows);
    // Each place's count and newest photo, which covers it as its page
    // opens: newest by time, then by id.
    let mut found: HashMap<uuid::Uuid, (u32, (&str, uuid::Uuid))> = HashMap::new();
    let mut rows = conn
        .query(
            "SELECT tag_id, target_id FROM tag_assignments \
             WHERE tag_id IN (SELECT id FROM tags WHERE namespace = ?1) AND target_kind = 'work'",
            vec![Value::Text(PLACE_TAG_NAMESPACE.into())],
        )
        .await
        .map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let work = uuid_at(&row, 1)?;
        let Some(at) = taken.get(&work) else {
            continue;
        };
        let newest = (at.as_str(), work);
        let place = found.entry(uuid_at(&row, 0)?).or_insert((0, newest));
        place.0 += 1;
        place.1 = place.1.max(newest);
    }
    drop(rows);
    let tags: Vec<uuid::Uuid> = found.keys().copied().collect();
    let mut out = Vec::with_capacity(tags.len());
    for chunk in tags.chunks(500) {
        let placeholders = (1..=chunk.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut rows = conn
            .query(
                &format!(
                    "SELECT id, display, parent_id, slug FROM tags WHERE id IN ({placeholders})"
                ),
                chunk.iter().map(|tag| id(*tag)).collect::<Vec<_>>(),
            )
            .await
            .map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let tag = uuid_at(&row, 0)?;
            let Some(&(asset_count, (_, cover))) = found.get(&tag) else {
                continue;
            };
            let slug = row.get_value(3).map_err(map_turso)?;
            let level = place_level(col_text(&slug)?);
            out.push(PhotoPlace {
                tag_id: TagId::from_uuid(tag),
                name: col_text(&row.get_value(1).map_err(map_turso)?)?.to_string(),
                parent_id: opt_uuid_at(&row, 2)?.map(TagId::from_uuid),
                level,
                asset_count,
                cover_id: WorkId::from_uuid(cover),
            });
        }
    }
    out.sort_by(|a, b| {
        (a.level, std::cmp::Reverse(a.asset_count), &a.name).cmp(&(
            b.level,
            std::cmp::Reverse(b.asset_count),
            &b.name,
        ))
    });
    Ok(out)
}

pub(crate) async fn place_of(
    conn: &Connection,
    library: LibraryId,
    work: WorkId,
) -> StorageResult<Vec<(u32, String)>> {
    let mut rows = conn
        .query(
            "SELECT t.slug, t.display FROM tags t \
             JOIN tag_assignments ta ON ta.tag_id = t.id AND ta.target_kind = 'work' \
             JOIN photo_assets a ON a.work_id = ta.target_id \
             WHERE t.namespace = ?2 AND a.library_id = ?1 AND a.work_id = ?3 AND a.locked = 0",
            vec![
                library_value(library),
                Value::Text(PLACE_TAG_NAMESPACE.into()),
                id(work.into_uuid()),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let slug = col_text(&row.get_value(0).map_err(map_turso)?)?.to_string();
        let name = col_text(&row.get_value(1).map_err(map_turso)?)?.to_string();
        out.push((place_level(&slug), name));
    }
    out.sort();
    Ok(out)
}

pub(crate) async fn place_assets(
    conn: &Connection,
    library: LibraryId,
    place: TagId,
    limit: u32,
    offset: u32,
) -> StorageResult<Vec<PhotoAsset>> {
    let mut rows = conn
        .query(
            "SELECT 1 FROM tags WHERE id = ?1 AND namespace = ?2",
            vec![
                id(place.into_uuid()),
                Value::Text(PLACE_TAG_NAMESPACE.into()),
            ],
        )
        .await
        .map_err(map_turso)?;
    if rows.next().await.map_err(map_turso)?.is_none() {
        return Ok(Vec::new());
    }
    drop(rows);
    member_page(conn, library, Members::Place(place), limit, offset).await
}

pub(crate) async fn map_points(
    conn: &Connection,
    library: LibraryId,
    limit: u32,
) -> StorageResult<Vec<PhotoMapPoint>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT a.work_id, a.latitude, a.longitude FROM photo_assets a \
                 INDEXED BY photo_assets_timeline \
                 WHERE a.library_id = ?1 AND {LISTED} AND a.latitude IS NOT NULL \
                 AND a.longitude IS NOT NULL ORDER BY a.taken_at DESC, a.work_id DESC LIMIT ?2"
            ),
            vec![
                library_value(library),
                Value::Integer(i64::from(limit.max(1))),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let degrees = |index: usize| -> StorageResult<f64> {
            match row.get_value(index).map_err(map_turso)? {
                Value::Real(v) => Ok(v),
                Value::Integer(v) => Ok(v as f64),
                _ => Err(StorageError::Backend("expected a number".into())),
            }
        };
        out.push(PhotoMapPoint {
            work_id: WorkId::from_uuid(uuid_at(&row, 0)?),
            latitude: degrees(1)?,
            longitude: degrees(2)?,
        });
    }
    Ok(out)
}

// ---- Duplicates --------------------------------------------------------

pub(crate) async fn dismissals(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Vec<(WorkId, WorkId)>> {
    let mut rows = conn
        .query(
            "SELECT work_a, work_b FROM photo_duplicate_dismissals WHERE library_id = ?1",
            vec![library_value(library)],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push((
            WorkId::from_uuid(uuid_at(&row, 0)?),
            WorkId::from_uuid(uuid_at(&row, 1)?),
        ));
    }
    Ok(out)
}

pub(crate) async fn dismiss(
    conn: &Connection,
    library: LibraryId,
    works: &[WorkId],
) -> StorageResult<()> {
    let mine = assets_in(conn, library, works).await?;
    if mine.len() != works.len() {
        return Err(StorageError::NotFound);
    }
    for (index, a) in works.iter().enumerate() {
        for b in &works[index + 1..] {
            let (low, high) = if a.into_uuid() <= b.into_uuid() {
                (a, b)
            } else {
                (b, a)
            };
            conn.execute(
                "INSERT OR IGNORE INTO photo_duplicate_dismissals (library_id, work_a, work_b) \
                 VALUES (?1, ?2, ?3)",
                vec![
                    library_value(library),
                    id(low.into_uuid()),
                    id(high.into_uuid()),
                ],
            )
            .await
            .map_err(map_turso)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_levels_follow_the_slug() {
        assert_eq!(place_level("FR"), 0);
        assert_eq!(place_level("FR.11"), 1);
        assert_eq!(place_level("geonames:2988507"), 2);
    }

    #[test]
    fn like_patterns_escape_their_wildcards() {
        assert_eq!(like_escape(r"50%_\"), r"50\%\_\\");
    }
}
