// SPDX-License-Identifier: AGPL-3.0-only

//! Bringing photos into a library from elsewhere: Google Takeout archives
//! its owner sends, and folders on the server an administrator attaches.
//!
//! Every photo comes in as an upload would: sealed as it's read, checked
//! against what the library has by checksum, held to the owner's quota
//! (a Takeout; an attached folder is the administrator's call), landed and
//! pictured. Takeout's sidecars fill in what a photo doesn't say itself.
//! An attached folder is only ever read: its files stay as they are, and
//! the library keeps sealed copies, so encryption at rest holds for
//! everything in a library.

use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path as FsPath, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use futures::StreamExt as _;
use noflex_auth::Principal;
use noflex_core::{MediaFileId, PhotoImportId, WorkId};
use noflex_graphql::photos::{PhotoCaller, PhotoVaultError};
use noflex_photos::takeout::{Sidecar, TakeoutJson, pair_sidecars, parse_json};
use noflex_plugin_host::{BackgroundGate, BackgroundStep, PressureHandle, pressure::Resource};
use noflex_storage::{
    ImportedPhotoDetails, PhotoEditRecipe, PhotoImport, PhotoImportArchive, PhotoImportSource,
    PhotoImportState, PhotoLocation, PhotoMedia, PhotoUpload, StorageError, UploadStart,
};
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;

use super::{
    files::{FileKey, Reader, Sink, arrived_so_far, form_of},
    ingest::IngestError,
    routes::{BATCH, content_start, offset_headers},
    vault::{PhotoVault, storage_error},
};
use crate::{
    file_serve::RootCapability,
    stream::{TokenQuery, byte_route_principal},
};

/// The most archives one Takeout import takes.
pub const MAX_ARCHIVES: usize = 200;
/// The largest archive taken, in bytes: Takeout splits at 50 GB at most.
pub const MAX_ARCHIVE_BYTES: u64 = 64 << 30;
/// How long an archive's URL works, and so how long an import waits for
/// its archives before it's given up on and they're removed.
const ARCHIVE_TOKEN_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The largest JSON file read for a sidecar; real ones are a few KB.
const MAX_JSON_BYTES: u64 = 1 << 20;
/// The largest single photo or video taken, as an upload's.
const MAX_ITEM_BYTES: u64 = 64 << 30;
/// How often an import's progress is written down.
const PROGRESS_EVERY: Duration = Duration::from_secs(1);

/// Token target for sending an import's archives.
pub fn import_token_target(import: &str) -> String {
    format!("photo-import:{import}")
}

fn archive_file_id(import: PhotoImportId, position: u32) -> Vec<u8> {
    format!("{import}:archive:{position}").into_bytes()
}

/// A Takeout archive the caller may send: its import must be theirs and
/// still waiting for archives.
async fn owned_archive(
    vault: &PhotoVault,
    principal: &Principal,
    import_id: &str,
    position: u32,
    token: Option<&str>,
) -> Result<(PhotoImport, PhotoImportArchive), StatusCode> {
    let (principal, _) = byte_route_principal(
        vault.storage.as_ref(),
        principal,
        &vault.jwt,
        token,
        &import_token_target(import_id),
    )
    .await?;
    let id = uuid::Uuid::parse_str(import_id)
        .map(PhotoImportId::from_uuid)
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let internal = |_| StatusCode::INTERNAL_SERVER_ERROR;
    let import = vault
        .storage
        .get_photo_import(id)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let owner = vault
        .storage
        .get_photo_library(import.library_id)
        .await
        .map_err(internal)?
        .map(|library| library.owner_id);
    if owner != Some(principal.user_id) {
        return Err(StatusCode::NOT_FOUND);
    }
    if import.state != PhotoImportState::Receiving {
        return Err(StatusCode::GONE);
    }
    let archive = vault
        .storage
        .photo_import_archives(id)
        .await
        .map_err(internal)?
        .into_iter()
        .find(|archive| archive.position == position)
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok((import, archive))
}

pub(super) async fn head_archive(
    State(vault): State<Arc<PhotoVault>>,
    axum::Extension(principal): axum::Extension<Principal>,
    Path((import_id, position)): Path<(String, u32)>,
    Query(query): Query<TokenQuery>,
) -> Response {
    let (_, archive) = match owned_archive(
        &vault,
        &principal,
        &import_id,
        position,
        query.token.as_deref(),
    )
    .await
    {
        Ok(found) => found,
        Err(status) => return status.into_response(),
    };
    match arrived_so_far(FsPath::new(&archive.path)).await {
        Ok(offset) => (
            StatusCode::NO_CONTENT,
            offset_headers(offset, archive.size_bytes),
        )
            .into_response(),
        Err(error) => {
            tracing::error!(%error, "photos: reading an import archive failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Releases an archive's claim on being written when its `PUT` ends.
struct Receiving<'a>(&'a PhotoVault, (PhotoImportId, u32));

impl Drop for Receiving<'_> {
    fn drop(&mut self) {
        self.0
            .receiving
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.1);
    }
}

/// `PUT /photos/imports/{id}/archives/{n}`: one Takeout archive, sealed as
/// it arrives and resumable the way an upload is. The import starts once
/// its last archive is whole.
pub(super) async fn put_archive(
    State(vault): State<Arc<PhotoVault>>,
    axum::Extension(principal): axum::Extension<Principal>,
    Path((import_id, position)): Path<(String, u32)>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let (import, archive) = match owned_archive(
        &vault,
        &principal,
        &import_id,
        position,
        query.token.as_deref(),
    )
    .await
    {
        Ok(found) => found,
        Err(status) => return status.into_response(),
    };
    let claim = (import.id, position);
    if !vault
        .receiving
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(claim)
    {
        return (StatusCode::CONFLICT, "this archive is already being sent").into_response();
    }
    let _receiving = Receiving(&vault, claim);
    match receive_archive(&vault, &import, &archive, &headers, body).await {
        Ok(response) => response,
        Err(error) => {
            tracing::error!(import = %import.id, %error, "photos: receiving an import archive failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn receive_archive(
    vault: &PhotoVault,
    import: &PhotoImport,
    archive: &PhotoImportArchive,
    headers: &HeaderMap,
    body: Body,
) -> Result<Response, IngestError> {
    let size = archive.size_bytes;
    let Ok(start) = content_start(headers, size) else {
        return Ok((
            StatusCode::BAD_REQUEST,
            "Content-Range must be bytes {start}-*/{size}",
        )
            .into_response());
    };
    let path = PathBuf::from(&archive.path);
    let offset = arrived_so_far(&path).await?;
    if start > offset {
        return Ok((StatusCode::CONFLICT, offset_headers(offset, size)).into_response());
    }
    let key = vault
        .ingest
        .key_writing(import.library_id, form_of(&path))
        .await?;
    let file_id = archive_file_id(import.id, archive.position);
    let (mut sink, offset) = {
        let (path, key, file_id) = (path.clone(), key.clone(), file_id.clone());
        tokio::task::spawn_blocking(move || Sink::open(&path, &key, &file_id))
            .await
            .map_err(std::io::Error::other)??
    };
    if start > offset {
        return Ok((StatusCode::CONFLICT, offset_headers(offset, size)).into_response());
    }
    let mut skip = offset - start;
    let mut received = offset;
    let mut batch = Vec::with_capacity(BATCH);
    let mut stream = body.into_data_stream();
    let mut cut_short = false;
    while let Some(chunk) = stream.next().await {
        let Ok(chunk): Result<Bytes, _> = chunk else {
            cut_short = true;
            break;
        };
        let mut chunk = &chunk[..];
        if skip > 0 {
            let dropped = (skip as usize).min(chunk.len());
            chunk = &chunk[dropped..];
            skip -= dropped as u64;
        }
        received += chunk.len() as u64;
        if received > size {
            drop(sink);
            let _ = tokio::fs::remove_file(&path).await;
            return Ok((
                StatusCode::PAYLOAD_TOO_LARGE,
                "more arrived than the archive declared; send it again from the start",
            )
                .into_response());
        }
        batch.extend_from_slice(chunk);
        if batch.len() >= BATCH {
            sink = sink.write(std::mem::take(&mut batch)).await?;
        }
    }
    if !batch.is_empty() {
        sink = sink.write(batch).await?;
    }
    if received < size || cut_short {
        let sealed = sink.pause().await?;
        return Ok((StatusCode::ACCEPTED, offset_headers(sealed, size)).into_response());
    }
    sink.finish().await?;
    if all_archives_arrived(vault, import, &key).await? {
        let mut queued = import.clone();
        queued.state = PhotoImportState::Queued;
        if vault.storage.update_photo_import(&queued).await? == PhotoImportState::Queued {
            vault.emit_import(import.library_id);
            vault.imports_queued.notify_one();
        }
    }
    Ok(StatusCode::CREATED.into_response())
}

/// Whether every archive of `import` is whole.
async fn all_archives_arrived(
    vault: &PhotoVault,
    import: &PhotoImport,
    key: &FileKey,
) -> Result<bool, IngestError> {
    for archive in vault.storage.photo_import_archives(import.id).await? {
        let (path, key, id) = (
            PathBuf::from(&archive.path),
            key.clone(),
            archive_file_id(import.id, archive.position),
        );
        // A sealed file cut short has no last segment, and won't open.
        let whole = tokio::task::spawn_blocking(move || key.open(&path, &id).map(|r| r.len()))
            .await
            .map_err(std::io::Error::other)?;
        if whole.ok() != Some(archive.size_bytes) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Where an item's bytes are.
#[derive(Debug, Clone)]
enum Origin {
    /// An entry of one of the import's archives.
    Entry { archive: usize, index: usize },
    /// A file under the attached folder.
    File(PathBuf),
}

/// A photo or video an import found.
#[derive(Debug, Clone)]
struct Item {
    origin: Origin,
    /// Its name, as it lands.
    name: String,
    sidecar: Option<Sidecar>,
    /// The albums it goes in, by title.
    albums: Vec<String>,
}

/// An album folder's own details, from its `metadata.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AlbumDetails {
    title: String,
    description: Option<String>,
}

/// What an import found: its photos, and the albums its folders are, by
/// folder name.
#[derive(Debug, Default)]
struct Planned {
    items: Vec<Item>,
    albums: BTreeMap<String, AlbumDetails>,
}

impl Planned {
    /// Add a folder's plan, named `folder` by its last part.
    fn add(&mut self, folder: &str, (items, album): (Vec<Item>, Option<AlbumDetails>)) {
        self.items.extend(items);
        if let Some(album) = album {
            let name = folder.rsplit('/').next().unwrap_or(folder).to_string();
            self.albums.entry(name).or_insert(album);
        }
    }

    /// Put each photo a NoFlex export's sidecar names albums for in them, by
    /// the titles their folders' `metadata.json` give.
    fn finish(mut self) -> Self {
        for item in &mut self.items {
            let Some(noflex) = item.sidecar.as_ref().and_then(|s| s.noflex.as_ref()) else {
                continue;
            };
            for folder in &noflex.albums {
                let title = self
                    .albums
                    .get(folder)
                    .map_or(folder.as_str(), |album| album.title.as_str());
                if !item.albums.iter().any(|a| a == title) {
                    item.albums.push(title.to_string());
                }
            }
        }
        self
    }
}

/// A file found in a folder of an import, before pairing.
#[derive(Debug, Clone)]
struct Found {
    origin: Origin,
    name: String,
    size: u64,
}

type Archives = Vec<zip::ZipArchive<Reader>>;

/// What a folder's files come to: its photos with their sidecars, and the
/// album it is, if it's one. `read_json` reads a small JSON file.
///
/// A NoFlex export's sidecar lists the files beside its photo: an edit's
/// picture and Top Shot frames are left out, as the edit and the original
/// make them again, and so is a photo that was in the Locked Folder.
fn plan_folder(
    files: &[Found],
    mut read_json: impl FnMut(&Origin) -> Option<Vec<u8>>,
) -> (Vec<Item>, Option<AlbumDetails>) {
    let mut album = None;
    let mut sidecars: Vec<(String, Sidecar)> = Vec::new();
    let mut media = Vec::new();
    for file in files {
        let lower = file.name.to_ascii_lowercase();
        if lower.ends_with(".json") {
            if file.size > MAX_JSON_BYTES {
                continue;
            }
            match read_json(&file.origin).map(|bytes| parse_json(&bytes)) {
                Some(TakeoutJson::Sidecar(sidecar)) => sidecars.push((file.name.clone(), sidecar)),
                Some(TakeoutJson::Album { title, description }) => {
                    album = Some(AlbumDetails { title, description });
                }
                _ => {}
            }
        } else if noflex_photos::formats::format_of(&file.name).is_some() {
            media.push(file);
        }
    }
    let made_again: std::collections::HashSet<String> = sidecars
        .iter()
        .filter_map(|(_, sidecar)| sidecar.noflex.as_ref())
        .flat_map(|noflex| &noflex.companions)
        .filter(|companion| matches!(companion.kind.as_str(), "edited" | "frame"))
        .map(|companion| companion.name.to_lowercase())
        .collect();
    media.retain(|file| !made_again.contains(&file.name.to_lowercase()));
    let names: Vec<&str> = media.iter().map(|file| file.name.as_str()).collect();
    let keyed: Vec<(&str, Option<&str>)> = sidecars
        .iter()
        .map(|(name, sidecar)| (name.as_str(), sidecar.title.as_deref()))
        .collect();
    let pairs = pair_sidecars(&names, &keyed);
    let items = media
        .into_iter()
        .zip(pairs)
        .filter_map(|(file, pair)| {
            let sidecar = pair.map(|index| sidecars[index].1.clone());
            // What Takeout kept from the bin isn't brought back, nor what a
            // NoFlex export took from the Locked Folder.
            if sidecar
                .as_ref()
                .is_some_and(|s| s.trashed || s.noflex.as_ref().is_some_and(|n| n.locked))
            {
                return None;
            }
            Some(Item {
                origin: file.origin.clone(),
                name: landing_name(&file.name, sidecar.as_ref()),
                sidecar,
                albums: album
                    .iter()
                    .map(|album: &AlbumDetails| album.title.clone())
                    .collect(),
            })
        })
        .collect();
    (items, album)
}

/// The name to land a file under: the full name its sidecar keeps, where
/// Takeout cut the file's own short and it's the same kind of file.
fn landing_name(name: &str, sidecar: Option<&Sidecar>) -> String {
    let extension = |name: &str| {
        name.rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase())
    };
    match sidecar.and_then(|s| s.title.as_deref()) {
        Some(title)
            if title.len() > name.len()
                && title.len() <= 255
                && !title.contains(['/', '\\', '\0'])
                && extension(title) == extension(name)
                && noflex_photos::formats::format_of(title).is_some() =>
        {
            title.to_string()
        }
        _ => name.to_string(),
    }
}

/// Group `files` (with their full paths) by folder.
fn by_folder(files: Vec<(String, Found)>) -> BTreeMap<String, Vec<Found>> {
    let mut folders: BTreeMap<String, Vec<Found>> = BTreeMap::new();
    for (path, found) in files {
        let folder = path
            .rsplit_once('/')
            .map_or(String::new(), |(folder, _)| folder.to_string());
        folders.entry(folder).or_default().push(found);
    }
    folders
}

fn read_entry_json(archives: &mut Archives, origin: &Origin) -> Option<Vec<u8>> {
    let Origin::Entry { archive, index } = origin else {
        return None;
    };
    let mut entry = archives.get_mut(*archive)?.by_index(*index).ok()?;
    let mut bytes = Vec::new();
    (&mut entry)
        .take(MAX_JSON_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// Open `archives` and plan what they hold. Takeout splits one export over
/// several archives without regard to folders, so a photo and its sidecar
/// can be in different ones: everything is gathered before pairing.
fn plan_takeout(archives: &mut Archives) -> Planned {
    let mut files = Vec::new();
    for (archive_index, archive) in archives.iter_mut().enumerate() {
        for index in 0..archive.len() {
            let Ok(entry) = archive.by_index_raw(index) else {
                continue;
            };
            if entry.is_dir() {
                continue;
            }
            let Some(path) = entry.enclosed_name() else {
                continue;
            };
            let path = path.to_string_lossy().replace('\\', "/");
            let Some(name) = path.rsplit('/').next().map(str::to_string) else {
                continue;
            };
            files.push((
                path.clone(),
                Found {
                    origin: Origin::Entry {
                        archive: archive_index,
                        index,
                    },
                    name,
                    size: entry.size(),
                },
            ));
        }
    }
    let mut planned = Planned::default();
    for (name, folder) in by_folder(files) {
        planned.add(
            &name,
            plan_folder(&folder, |origin| read_entry_json(archives, origin)),
        );
    }
    planned.finish()
}

/// Plan what the folder at `root` holds, without following links out of it.
fn plan_tree(root: &FsPath) -> std::io::Result<Planned> {
    let mut files = Vec::new();
    for entry in walkdir::WalkDir::new(root).follow_links(false) {
        let entry = entry.map_err(std::io::Error::other)?;
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(relative) = entry.path().strip_prefix(root) else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        // Hidden files are a desktop's own (`.DS_Store`, `._IMG_1.jpg`).
        if name.starts_with('.') {
            continue;
        }
        files.push((
            relative.to_string_lossy().replace('\\', "/"),
            Found {
                origin: Origin::File(entry.path().to_path_buf()),
                name,
                size: entry.metadata().map(|m| m.len()).unwrap_or_default(),
            },
        ));
    }
    let mut planned = Planned::default();
    for (name, folder) in by_folder(files) {
        planned.add(
            &name,
            plan_folder(&folder, |origin| match origin {
                Origin::File(path) => {
                    let mut bytes = Vec::new();
                    std::fs::File::open(path)
                        .ok()?
                        .take(MAX_JSON_BYTES)
                        .read_to_end(&mut bytes)
                        .ok()?;
                    Some(bytes)
                }
                Origin::Entry { .. } => None,
            }),
        );
    }
    Ok(planned.finish())
}

/// Write `reader` to `path` with `key` as upload `id`, returning its
/// SHA-256 and size.
///
/// # Errors
/// [`std::io::ErrorKind::QuotaExceeded`] once more than `room` bytes come,
/// so an entry that inflates past what the library has left isn't written
/// out in full first.
fn seal_and_hash(
    reader: &mut impl Read,
    path: &FsPath,
    key: &FileKey,
    id: MediaFileId,
    room: Option<u64>,
) -> std::io::Result<(String, u64)> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut writer = key.create(path, id.into_uuid().as_bytes())?;
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > MAX_ITEM_BYTES {
            return Err(std::io::Error::other("larger than a photo or video may be"));
        }
        if room.is_some_and(|room| size > room) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::QuotaExceeded,
                "larger than the library has room for",
            ));
        }
        hasher.update(&buffer[..n]);
        std::io::Write::write_all(&mut writer, &buffer[..n])?;
    }
    writer.finish()?.sync_all()?;
    Ok((hex::encode(hasher.finalize()), size))
}

/// How one item went.
enum Outcome {
    Imported,
    Skipped,
    Failed,
    /// The library is full; the import stops.
    Full(String),
}

/// An import under way.
struct Run<'a> {
    vault: &'a PhotoVault,
    import: PhotoImport,
    key: FileKey,
    quota: Option<u64>,
    last_report: Instant,
    /// Held back between files while the host is under pressure.
    gate: Option<BackgroundGate>,
}

impl Run<'_> {
    /// Write down how far it's got, returning whether to carry on.
    async fn report(&mut self, force: bool) -> bool {
        if !force && self.last_report.elapsed() < PROGRESS_EVERY {
            return true;
        }
        self.last_report = Instant::now();
        match self.vault.storage.update_photo_import(&self.import).await {
            Ok(state) => {
                self.import.state = state;
                self.vault.emit_import(self.import.library_id);
                state != PhotoImportState::Cancelled
            }
            Err(error) => {
                tracing::warn!(import = %self.import.id, %error, "photos: recording import progress failed");
                true
            }
        }
    }

    /// What the library has left under its quota, if it has one.
    async fn room(&self) -> Option<u64> {
        let quota = self.quota?;
        match self.vault.storage.photo_usage(self.import.library_id).await {
            Ok(usage) => Some(quota.saturating_sub(usage.total())),
            Err(error) => {
                tracing::warn!(import = %self.import.id, %error, "photos: reading a library's usage failed");
                Some(0)
            }
        }
    }

    /// Land what's sealed at upload `id`.
    async fn land(&self, id: MediaFileId, checksum: String, size: u64, item: &Item) -> Outcome {
        let ingest = &self.vault.ingest;
        let storage = &self.vault.storage;
        let discard = || async {
            let _ = tokio::fs::remove_file(ingest.upload_path(id, self.key.writes())).await;
        };
        if size == 0 {
            discard().await;
            return Outcome::Failed;
        }
        let upload = PhotoUpload {
            id,
            library_id: self.import.library_id,
            file_name: item.name.clone(),
            size_bytes: size,
            checksum,
            device_asset_id: None,
            fidelity: None,
            taken_at_hint: item.sidecar.as_ref().and_then(|s| s.taken_at),
            created_at: OffsetDateTime::now_utc(),
            locked: false,
            sealed: self.key.writes().sealed(),
            restores: None,
        };
        let work = match storage.begin_photo_upload(&upload, self.quota).await {
            // Landed as begun: one the library keeps only as its optimized
            // copy brings its original back.
            Ok(UploadStart::New(started)) => match ingest.land(&started, &self.key).await {
                Ok(work) => Ok(work),
                Err(IngestError::Duplicate) => return Outcome::Skipped,
                Err(error) => {
                    tracing::warn!(import = %self.import.id, %error, "photos: landing an imported photo failed");
                    let _ = ingest.abandon(id).await;
                    return Outcome::Failed;
                }
            },
            Ok(UploadStart::Existing(work)) => {
                discard().await;
                Err(work)
            }
            Ok(UploadStart::Resume(_)) => {
                discard().await;
                return Outcome::Skipped;
            }
            Ok(UploadStart::OverQuota { quota_bytes, .. }) => {
                discard().await;
                return Outcome::Full(format!("the library reached its {quota_bytes}-byte quota"));
            }
            Err(error) => {
                discard().await;
                tracing::warn!(import = %self.import.id, %error, "photos: starting an imported photo failed");
                return Outcome::Failed;
            }
        };
        let (work, outcome) = match work {
            Ok(work) => (work, Outcome::Imported),
            // Already there: it may still be in another album.
            Err(work) => (work, Outcome::Skipped),
        };
        self.record_details(work, item).await;
        outcome
    }

    async fn record_details(&self, work: WorkId, item: &Item) {
        let sidecar = item.sidecar.as_ref();
        let details = ImportedPhotoDetails {
            location: sidecar.and_then(|s| s.location).map(|p| PhotoLocation {
                latitude: p.latitude,
                longitude: p.longitude,
                altitude: p.altitude,
            }),
            description: sidecar.and_then(|s| s.description.clone()),
            favorite: sidecar.is_some_and(|s| s.favorite),
            archived: sidecar.is_some_and(|s| s.archived),
            albums: item.albums.clone(),
        };
        if details != ImportedPhotoDetails::default()
            && let Err(error) = self
                .vault
                .storage
                .record_imported_photo_details(work, &details)
                .await
        {
            tracing::warn!(%work, %error, "photos: recording what Takeout said failed");
        }
        if let Some(recipe) = sidecar
            .and_then(|s| s.noflex.as_ref())
            .and_then(|n| n.edit.clone())
        {
            self.restore_edit(work, recipe).await;
        }
    }

    /// Edit `work` as a NoFlex export's sidecar says it was, unless it has
    /// an edit of its own already. Its picture is made by the edit renderer
    /// on its next round.
    async fn restore_edit(&self, work: WorkId, recipe: serde_json::Value) {
        let storage = &self.vault.storage;
        let Ok(recipe) = serde_json::from_value::<PhotoEditRecipe>(recipe) else {
            return;
        };
        let asset = match storage.get_photo_asset(work).await {
            Ok(Some(asset)) if asset.edit.is_none() => asset,
            Ok(_) => return,
            Err(error) => {
                tracing::warn!(%work, %error, "photos: reading an imported photo failed");
                return;
            }
        };
        let video = asset.media == PhotoMedia::Video;
        let changes = if video {
            recipe.trim.is_some()
        } else {
            recipe.changes_pixels()
        };
        if !changes || recipe.validate(video).is_err() {
            return;
        }
        if let Err(error) = storage
            .save_photo_edit(work, &recipe, OffsetDateTime::now_utc())
            .await
        {
            tracing::warn!(%work, %error, "photos: restoring an imported edit failed");
        }
    }

    /// Give the library owner's albums of these titles the descriptions
    /// their folders say, where they have none.
    async fn describe_albums(&self, albums: &BTreeMap<String, AlbumDetails>) {
        let storage = &self.vault.storage;
        let owner = match storage.get_photo_library(self.import.library_id).await {
            Ok(Some(library)) => library.owner_id,
            _ => return,
        };
        let Ok(existing) = storage.photo_albums_for(owner).await else {
            return;
        };
        for album in existing.into_iter().filter(|a| a.owner_id == owner) {
            if album.description.is_some() {
                continue;
            }
            let Some(description) = albums
                .values()
                .find(|details| details.title == album.title)
                .and_then(|details| details.description.clone())
            else {
                continue;
            };
            if let Err(error) = storage
                .update_photo_album(&noflex_storage::PhotoAlbum {
                    description: Some(description),
                    ..album
                })
                .await
            {
                tracing::warn!(%error, "photos: describing an imported album failed");
            }
        }
    }
}

impl PhotoVault {
    pub(super) async fn begin_takeout(
        &self,
        caller: PhotoCaller,
        archives: &[(String, u64)],
    ) -> Result<(PhotoImport, Vec<String>), PhotoVaultError> {
        if archives.is_empty() || archives.len() > MAX_ARCHIVES {
            return Err(PhotoVaultError::Invalid(format!(
                "an import takes 1 to {MAX_ARCHIVES} archives"
            )));
        }
        if archives
            .iter()
            .any(|(_, size)| *size == 0 || *size > MAX_ARCHIVE_BYTES)
        {
            return Err(PhotoVaultError::Invalid(
                "an archive is 1 byte to 64 GiB".into(),
            ));
        }
        // Archives are kept as the library keeps its files as they begin.
        let form = self
            .ingest
            .library_form(caller.library)
            .await
            .map_err(|error| PhotoVaultError::Internal(Box::new(error)))?;
        let import = PhotoImport {
            id: PhotoImportId::new(),
            library_id: caller.library,
            source: PhotoImportSource::Takeout,
            folder_id: None,
            state: PhotoImportState::Receiving,
            total: None,
            imported: 0,
            skipped: 0,
            failed: 0,
            error: None,
            created_at: OffsetDateTime::now_utc(),
            finished_at: None,
        };
        let records: Vec<PhotoImportArchive> = archives
            .iter()
            .enumerate()
            .map(|(position, (name, size))| PhotoImportArchive {
                import_id: import.id,
                position: position as u32,
                file_name: name.chars().take(255).collect(),
                size_bytes: *size,
                path: self
                    .ingest
                    .import_path(import.id, position as u32, form)
                    .to_string_lossy()
                    .into_owned(),
            })
            .collect();
        let quota = self
            .storage
            .get_photo_policy(caller.user)
            .await
            .map_err(storage_error)?
            .and_then(|policy| policy.quota_bytes);
        match self
            .storage
            .create_photo_import(&import, &records, quota)
            .await
        {
            Ok(()) => self.emit_import(caller.library),
            Err(StorageError::Conflict(why)) => return Err(PhotoVaultError::Invalid(why)),
            Err(error) => return Err(storage_error(error)),
        }
        let target = import_token_target(&import.id.to_string());
        let urls = records
            .iter()
            .map(|archive| {
                self.signed(
                    caller,
                    &format!(
                        "/photos/imports/{}/archives/{}",
                        import.id, archive.position
                    ),
                    &target,
                    ARCHIVE_TOKEN_TTL,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok((import, urls))
    }

    pub(super) async fn cancel_import(
        &self,
        id: PhotoImportId,
    ) -> Result<PhotoImport, PhotoVaultError> {
        let mut import = self
            .storage
            .get_photo_import(id)
            .await
            .map_err(storage_error)?
            .ok_or(PhotoVaultError::NotFound)?;
        if import.state.is_finished() {
            return Ok(import);
        }
        let running = import.state == PhotoImportState::Running;
        import.state = PhotoImportState::Cancelled;
        import.finished_at = Some(OffsetDateTime::now_utc());
        self.storage
            .update_photo_import(&import)
            .await
            .map_err(storage_error)?;
        self.emit_import(import.library_id);
        // A running import stops at its next report and clears up itself.
        if !running {
            self.remove_archives(id).await;
        }
        Ok(import)
    }

    async fn remove_archives(&self, import: PhotoImportId) {
        let paths: Vec<String> = match self.storage.photo_import_archives(import).await {
            Ok(archives) => archives.into_iter().map(|a| a.path).collect(),
            Err(error) => {
                tracing::warn!(%import, %error, "photos: listing an import's archives failed");
                return;
            }
        };
        if paths.is_empty() {
            return;
        }
        if let Err(error) = self.storage.queue_photo_file_removals(&paths).await {
            tracing::warn!(%import, %error, "photos: queueing an import's archives failed");
            return;
        }
        self.remove_orphaned_files().await;
    }

    pub(super) async fn run_imports(self: Arc<Self>, pressure: PressureHandle) {
        match self.storage.requeue_running_photo_imports().await {
            Ok(0) => {}
            Ok(requeued) => {
                tracing::info!(requeued, "photos: carrying on imports a stop cut short")
            }
            Err(error) => tracing::warn!(%error, "photos: requeueing imports failed"),
        }
        loop {
            self.give_up_on_stale_imports(OffsetDateTime::now_utc())
                .await;
            match self.storage.next_queued_photo_import().await {
                Ok(Some(import)) => {
                    self.run_import_with(
                        import,
                        Some(pressure.gate(&[Resource::Cpu, Resource::Disk])),
                    )
                    .await
                }
                Ok(None) => {
                    let _ = tokio::time::timeout(
                        Duration::from_secs(600),
                        self.imports_queued.notified(),
                    )
                    .await;
                }
                Err(error) => {
                    tracing::warn!(%error, "photos: finding the next import failed");
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
            }
        }
    }

    /// Run `import` to the end, or until it's cancelled or fails.
    pub async fn run_import(&self, import: PhotoImport) {
        self.run_import_with(import, None).await;
    }

    /// [`run_import`](Self::run_import), admitting each file through `gate`.
    async fn run_import_with(&self, mut import: PhotoImport, gate: Option<BackgroundGate>) {
        let guard = self.imports_task.start();
        guard.step(BackgroundStep::ListingPhotos, None);
        import.state = PhotoImportState::Running;
        let key = match self.ingest.library_key(import.library_id).await {
            Ok(key) => key,
            Err(error) => {
                tracing::error!(import = %import.id, %error, "photos: no key for an import");
                return self
                    .finish_import(import, Some("internal error".into()))
                    .await;
            }
        };
        let quota = match import.source {
            // An administrator attached the folder: what it holds is theirs to
            // give, whatever the quota.
            PhotoImportSource::Folder => None,
            PhotoImportSource::Takeout => {
                let owner = match self.storage.get_photo_library(import.library_id).await {
                    Ok(Some(library)) => library.owner_id,
                    _ => {
                        return self
                            .finish_import(import, Some("the library is gone".into()))
                            .await;
                    }
                };
                match self.storage.get_photo_policy(owner).await {
                    Ok(policy) => policy.and_then(|p| p.quota_bytes),
                    Err(_) => {
                        return self
                            .finish_import(import, Some("internal error".into()))
                            .await;
                    }
                }
            }
        };
        let mut run = Run {
            vault: self,
            import,
            key,
            quota,
            last_report: Instant::now(),
            gate,
        };
        if !run.report(true).await {
            return self.finish_import(run.import, None).await;
        }
        let failure = match run.import.source {
            PhotoImportSource::Takeout => self.run_takeout(&mut run, &guard).await,
            PhotoImportSource::Folder => self.run_folder(&mut run, &guard).await,
        };
        let import = run.import;
        self.finish_import(import, failure).await;
    }

    /// Give up on imports whose archives didn't all arrive while their URLs
    /// worked, removing what did: until then they hold their size against
    /// the quota and keep their owner from starting another.
    pub async fn give_up_on_stale_imports(&self, now: OffsetDateTime) {
        let before = now - ARCHIVE_TOKEN_TTL;
        let stale = match self.storage.stale_photo_imports(before).await {
            Ok(stale) => stale,
            Err(error) => {
                tracing::warn!(%error, "photos: listing stale imports failed");
                return;
            }
        };
        for import in stale {
            self.finish_import(
                import,
                Some("its archives didn't all arrive within a week".into()),
            )
            .await;
        }
    }

    async fn finish_import(&self, mut import: PhotoImport, failure: Option<String>) {
        if import.state != PhotoImportState::Cancelled {
            import.state = if failure.is_some() {
                PhotoImportState::Failed
            } else {
                PhotoImportState::Done
            };
        }
        import.error = failure;
        import.finished_at = Some(OffsetDateTime::now_utc());
        if let Err(error) = self.storage.update_photo_import(&import).await {
            tracing::warn!(import = %import.id, %error, "photos: recording an import's end failed");
        } else {
            self.emit_import(import.library_id);
        }
        self.remove_archives(import.id).await;
        tracing::info!(
            import = %import.id,
            imported = import.imported,
            skipped = import.skipped,
            failed = import.failed,
            "photos: import finished"
        );
    }

    /// Work through `items`, reading each with `open`. Returns why it
    /// stopped short, if it did.
    async fn import_items<S: Send + 'static>(
        &self,
        run: &mut Run<'_>,
        guard: &noflex_plugin_host::RunGuard<'_>,
        items: Vec<Item>,
        mut source: S,
        open: for<'a> fn(&'a mut S, &Origin) -> std::io::Result<Box<dyn Read + 'a>>,
    ) -> Option<String> {
        run.import.total = Some(u32::try_from(items.len()).unwrap_or(u32::MAX));
        guard.step(BackgroundStep::ImportingPhotos, run.import.total);
        if !run.report(true).await {
            return None;
        }
        for item in items {
            if let Some(gate) = run.gate.as_mut() {
                guard.admit(gate).await;
            }
            let id = MediaFileId::new();
            let path = self.ingest.upload_path(id, run.key.writes());
            let staged = path.clone();
            let key = run.key.clone();
            let origin = item.origin.clone();
            let room = run.room().await;
            let (back, sealed) = match tokio::task::spawn_blocking(move || {
                let sealed = open(&mut source, &origin)
                    .and_then(|mut reader| seal_and_hash(&mut reader, &path, &key, id, room));
                (source, sealed)
            })
            .await
            {
                Ok(done) => done,
                Err(error) => {
                    tracing::error!(%error, "photos: an import's reader stopped");
                    return Some("internal error".into());
                }
            };
            source = back;
            let outcome = match sealed {
                Ok((checksum, size)) => run.land(id, checksum, size, &item).await,
                Err(error) if error.kind() == std::io::ErrorKind::QuotaExceeded => {
                    let _ = tokio::fs::remove_file(&staged).await;
                    Outcome::Full("the library reached its quota".into())
                }
                Err(error) => {
                    tracing::info!(import = %run.import.id, name = item.name, %error, "photos: an imported file couldn't be read");
                    let _ = tokio::fs::remove_file(&staged).await;
                    Outcome::Failed
                }
            };
            match outcome {
                Outcome::Imported => run.import.imported += 1,
                Outcome::Skipped => run.import.skipped += 1,
                Outcome::Failed => run.import.failed += 1,
                Outcome::Full(why) => return Some(why),
            }
            guard.finished(!matches!(outcome, Outcome::Failed));
            if !run.report(false).await {
                return None;
            }
        }
        run.report(true).await;
        None
    }

    async fn run_takeout(
        &self,
        run: &mut Run<'_>,
        guard: &noflex_plugin_host::RunGuard<'_>,
    ) -> Option<String> {
        let archives = match self.storage.photo_import_archives(run.import.id).await {
            Ok(archives) => archives,
            Err(error) => {
                tracing::warn!(%error, "photos: listing an import's archives failed");
                return Some("internal error".into());
            }
        };
        let key = run.key.clone();
        let import = run.import.id;
        let opened = tokio::task::spawn_blocking(move || {
            let mut opened: Archives = Vec::with_capacity(archives.len());
            for archive in &archives {
                let reader = key.open(
                    FsPath::new(&archive.path),
                    &archive_file_id(import, archive.position),
                )?;
                let zip = zip::ZipArchive::new(reader).map_err(|error| {
                    std::io::Error::other(format!("{} isn't a zip: {error}", archive.file_name))
                })?;
                opened.push(zip);
            }
            let planned = plan_takeout(&mut opened);
            Ok::<_, std::io::Error>((opened, planned))
        })
        .await;
        let (archives, Planned { items, albums }) = match opened {
            Ok(Ok(found)) => found,
            Ok(Err(error)) => {
                tracing::info!(%import, %error, "photos: a Takeout couldn't be read");
                return Some("an archive isn't a zip Takeout made".into());
            }
            Err(error) => {
                tracing::error!(%error, "photos: reading a Takeout stopped");
                return Some("internal error".into());
            }
        };
        let stopped = self
            .import_items(run, guard, items, archives, |archives, origin| {
                let Origin::Entry { archive, index } = origin else {
                    return Err(std::io::Error::other("not an archive entry"));
                };
                let zip = archives
                    .get_mut(*archive)
                    .ok_or_else(|| std::io::Error::other("no such archive"))?;
                let entry = zip.by_index(*index).map_err(std::io::Error::other)?;
                Ok(Box::new(entry) as Box<dyn Read>)
            })
            .await;
        run.describe_albums(&albums).await;
        stopped
    }

    async fn run_folder(
        &self,
        run: &mut Run<'_>,
        guard: &noflex_plugin_host::RunGuard<'_>,
    ) -> Option<String> {
        let folder = match run.import.folder_id {
            Some(folder) => self.storage.get_attached_photo_folder(folder).await,
            None => Ok(None),
        };
        let Ok(Some(folder)) = folder else {
            return Some("the folder was detached".into());
        };
        let root = match RootCapability::new(&folder.path).await {
            Ok(root) => root,
            Err(error) => {
                tracing::info!(path = folder.path, %error, "photos: an attached folder can't be read");
                return Some("the folder can't be read".into());
            }
        };
        let base = root.path().to_path_buf();
        let Planned { items, albums } = match tokio::task::spawn_blocking(move || plan_tree(&base))
            .await
        {
            Ok(Ok(planned)) => planned,
            Ok(Err(error)) => {
                tracing::info!(path = folder.path, %error, "photos: listing an attached folder failed");
                return Some("the folder can't be read".into());
            }
            Err(_) => return Some("internal error".into()),
        };
        // Files are opened through the folder's capability, so a link swapped
        // in after listing can't lead out of it.
        let handle = tokio::runtime::Handle::current();
        let stopped = self
            .import_items(
                run,
                guard,
                items,
                (root, handle),
                |(root, handle), origin| {
                    let Origin::File(path) = origin else {
                        return Err(std::io::Error::other("not a file"));
                    };
                    let opened = handle
                        .block_on(root.open(path))
                        .map_err(std::io::Error::other)?;
                    let file = handle.block_on(opened.into_file().into_std());
                    Ok(Box::new(file) as Box<dyn Read>)
                },
            )
            .await;
        run.describe_albums(&albums).await;
        stopped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, size: u64) -> Found {
        Found {
            origin: Origin::File(PathBuf::from(name)),
            name: name.to_string(),
            size,
        }
    }

    #[test]
    fn a_folder_pairs_its_sidecars_and_names_its_album() {
        let files = vec![
            found("IMG_1.jpg", 10),
            found("IMG_1.jpg.json", 10),
            found("binned.jpg", 10),
            found("binned.jpg.json", 10),
            found("a much longer name that takeout cut down.jpg", 10),
            found("a much longer name that takeout cut down.jpg.json", 10),
            found("metadata.json", 10),
            found("notes.txt", 10),
        ];
        let json = |name: &str| -> Option<Vec<u8>> {
            Some(match name {
                "IMG_1.jpg.json" => br#"{"title":"IMG_1.jpg","photoTakenTime":{"timestamp":"1690000000"},"favorited":true}"#.to_vec(),
                "binned.jpg.json" => br#"{"title":"binned.jpg","photoTakenTime":{"timestamp":"1"},"trashed":true}"#.to_vec(),
                "a much longer name that takeout cut down.jpg.json" => br#"{"title":"a much longer name that takeout cut down, all of it.jpg","photoTakenTime":{"timestamp":"5"}}"#.to_vec(),
                "metadata.json" => br#"{"title":"Road trip","date":{"timestamp":"1"}}"#.to_vec(),
                _ => return None,
            })
        };
        let (items, album) = plan_folder(&files, |origin| match origin {
            Origin::File(path) => json(&path.to_string_lossy()),
            Origin::Entry { .. } => None,
        });
        assert_eq!(album.map(|a| a.title), Some("Road trip".into()));
        let summary: Vec<(String, bool, Vec<String>)> = items
            .iter()
            .map(|item| {
                (
                    item.name.clone(),
                    item.sidecar.as_ref().is_some_and(|s| s.favorite),
                    item.albums.clone(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("IMG_1.jpg".into(), true, vec!["Road trip".into()]),
                (
                    "a much longer name that takeout cut down, all of it.jpg".into(),
                    false,
                    vec!["Road trip".into()]
                ),
            ],
            "what Takeout kept from the bin stays out, and a cut name is made whole"
        );
    }

    #[test]
    fn an_export_brings_back_its_albums_and_leaves_out_what_is_made_again() {
        let year = vec![
            found("IMG_1.jpg", 10),
            found("IMG_1 (edited).jpg", 10),
            found("IMG_1.jpg.json", 10),
            found("IMG_2.jpg", 10),
            found("IMG_2.jpg.json", 10),
        ];
        let album = vec![found("metadata.json", 10)];
        let json = |name: &str| -> Option<Vec<u8>> {
            Some(match name {
                "IMG_1.jpg.json" => br#"{"title":"IMG_1.jpg","photoTakenTime":{"timestamp":"5"},
                    "noflex":{"albums":["Trip (1)"],"companions":[{"name":"IMG_1 (edited).jpg","kind":"edited"}]}}"#.to_vec(),
                "IMG_2.jpg.json" => br#"{"title":"IMG_2.jpg","photoTakenTime":{"timestamp":"5"},"noflex":{"locked":true}}"#.to_vec(),
                "metadata.json" => br#"{"title":"Trip","description":"Spring"}"#.to_vec(),
                _ => return None,
            })
        };
        let read = |origin: &Origin| match origin {
            Origin::File(path) => json(&path.to_string_lossy()),
            Origin::Entry { .. } => None,
        };
        let mut planned = Planned::default();
        planned.add("Photos from 2024", plan_folder(&year, read));
        planned.add("Export/Trip (1)", plan_folder(&album, read));
        let planned = planned.finish();
        let items: Vec<(&str, &[String])> = planned
            .items
            .iter()
            .map(|item| (item.name.as_str(), item.albums.as_slice()))
            .collect();
        assert_eq!(
            items,
            vec![("IMG_1.jpg", ["Trip".to_string()].as_slice())],
            "the edit's picture is made again and the locked photo stays out"
        );
        assert_eq!(
            planned.albums["Trip (1)"].description.as_deref(),
            Some("Spring")
        );
    }

    #[test]
    fn sealing_stops_once_past_the_room_left() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("upload.sealed");
        let key = FileKey::library(noflex_crypto::SecretKey::generate().expect("key"));
        let mut inflating = std::io::repeat(0).take(10 << 20);
        let error = seal_and_hash(
            &mut inflating,
            &path,
            &key,
            MediaFileId::new(),
            Some(1 << 20),
        )
        .expect_err("past the room left");
        assert_eq!(error.kind(), std::io::ErrorKind::QuotaExceeded);
        assert!(std::fs::metadata(&path).expect("sealed").len() < 3 << 20);
    }

    #[test]
    fn a_name_from_a_sidecar_must_be_the_same_kind_of_file() {
        let sidecar = |title: &str| Sidecar {
            title: Some(title.into()),
            ..Sidecar::default()
        };
        assert_eq!(
            landing_name("IMG_1.MP4", Some(&sidecar("IMG_1.HEIC"))),
            "IMG_1.MP4"
        );
        assert_eq!(
            landing_name("cut.jpg", Some(&sidecar("cut/../x.jpg"))),
            "cut.jpg"
        );
        assert_eq!(
            landing_name("cut.jpg", Some(&sidecar("cut but longer.jpg"))),
            "cut but longer.jpg"
        );
    }
}
