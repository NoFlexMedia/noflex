// SPDX-License-Identifier: AGPL-3.0-only

//! Photos in and out in bulk: zip downloads, Google Takeout imports,
//! server folders an administrator attaches, and backing up the keys
//! without which none of it can be read.

use async_graphql::{Context, InputObject, Object, SimpleObject};
use noflex_core::{LibraryId, PhotoFolderId, PhotoImportId, UserId, WorkId};
use noflex_storage::{AttachedPhotoFolder, PhotoImport, PhotoImportSource};
use time::OffsetDateTime;

use super::{
    locked::{caller, storage, unlocked, vault},
    service::{PhotoCaller, PhotoDownloadOptions, PhotoStrip, ServerKeyExport, ServerKeyFile},
};
use crate::{access, error::gql_err};

/// The most photos one zip takes, but a whole library's.
const MAX_DOWNLOAD: usize = 10_000;

/// A zip of photos, ready to fetch.
#[derive(SimpleObject)]
pub struct PhotoDownload {
    /// Where to `GET` it, signed for ten minutes; it needs no other
    /// credential, so a plain link can fetch it.
    pub url: String,
    pub file_name: String,
    /// Photos and videos in it.
    pub count: u32,
}

#[derive(InputObject)]
pub struct TakeoutArchiveInput {
    /// Its name, as Takeout gave it.
    pub file_name: String,
    pub size_bytes: u64,
}

/// An import of Takeout archives, waiting for them.
#[derive(SimpleObject)]
pub struct TakeoutImportStart {
    pub import: PhotoImport,
    /// Where to `PUT` each archive, in the order given, signed for a week.
    /// `HEAD` says how much of one arrived, as an upload's does, and a `PUT`
    /// with `Content-Range` carries on from there. The import runs once the
    /// last arrives whole.
    pub upload_urls: Vec<String>,
}

fn is_month(month: &str) -> bool {
    month.len() == 7
        && month.as_bytes()[4] == b'-'
        && month[..4].bytes().all(|b| b.is_ascii_digit())
        && month[5..]
            .parse::<u8>()
            .is_ok_and(|m| (1..=12).contains(&m))
}

/// Of `works`, those the caller may download, in order: their own to see,
/// or in their Locked Folder while it's open.
async fn downloadable(
    ctx: &Context<'_>,
    caller: PhotoCaller,
    works: Vec<WorkId>,
) -> async_graphql::Result<Vec<WorkId>> {
    let storage = storage(ctx)?;
    let visible = storage
        .accessible_work_ids(caller.user, &works)
        .await
        .map_err(gql_err)?;
    let open = unlocked(ctx, caller);
    let mut allowed = Vec::with_capacity(works.len());
    for work in works {
        let locked_and_open = || async {
            Ok::<_, async_graphql::Error>(
                open && storage
                    .get_photo_asset(work)
                    .await
                    .map_err(gql_err)?
                    .is_some_and(|asset| asset.locked && asset.library_id == caller.library),
            )
        };
        if visible.contains(&work) || locked_and_open().await? {
            allowed.push(work);
        }
    }
    Ok(allowed)
}

#[derive(Default)]
pub struct PhotoTransferQuery;

#[Object]
impl PhotoTransferQuery {
    /// The caller's imports, newest first: the last twenty.
    async fn photo_imports(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<PhotoImport>> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let Some(library) = storage.photo_library_of(user).await.map_err(gql_err)? else {
            return Ok(Vec::new());
        };
        storage
            .photo_imports(library.library_id, 20)
            .await
            .map_err(gql_err)
    }

    /// Server folders attached to a user's Photos library, or to anyone's.
    /// Administrator only; it shows paths and counts, never what's in them.
    async fn attached_photo_folders(
        &self,
        ctx: &Context<'_>,
        user_id: Option<UserId>,
    ) -> async_graphql::Result<Vec<AttachedPhotoFolder>> {
        access::require_admin(ctx)?;
        let storage = storage(ctx)?;
        let library = match user_id {
            Some(user) => match storage.photo_library_of(user).await.map_err(gql_err)? {
                Some(library) => Some(library.library_id),
                None => return Ok(Vec::new()),
            },
            None => None,
        };
        storage
            .attached_photo_folders(library)
            .await
            .map_err(gql_err)
    }

    /// The key files the server can't run without, to back up somewhere
    /// apart from it. Administrator only.
    async fn server_key_files(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<ServerKeyFile>> {
        access::require_admin(ctx)?;
        Ok(vault(ctx)?.server_key_files())
    }
}

#[derive(Default)]
pub struct PhotoTransferMutation;

#[Object]
impl PhotoTransferMutation {
    /// Ready a zip of the caller's photos: `workIds`, a month of their
    /// timeline (`YYYY-MM`), or with `library` their whole library. Each is
    /// its original while it's kept, else its optimized copy, under the name
    /// it was uploaded with, made unique. Locked photos go in only while the
    /// Locked Folder is unlocked.
    ///
    /// `strip` leaves location, or every detail, out of the files, rewriting
    /// only their metadata as they stream. Photos shared without location
    /// come without it whatever `strip` says. A file whose details can't be
    /// removed in place (a RAW) comes as a JPEG of its picture instead.
    ///
    /// `library` takes every photo and video but the trash, with no limit,
    /// laid out like Google Takeout: `Photos from YYYY/` holds each with its
    /// companions (a Live Photo's clip, a RAW, Top Shot frames, the edited
    /// picture) and a sidecar JSON saying when and where it was taken, its
    /// description, whether it's a favorite or archived, and in a `noflex`
    /// block its albums, edit and companions; each album is a folder holding
    /// its `metadata.json`. Importing it as a Takeout brings it all back.
    async fn prepare_photo_download(
        &self,
        ctx: &Context<'_>,
        work_ids: Option<Vec<WorkId>>,
        month: Option<String>,
        #[graphql(default)] library: bool,
        strip: Option<PhotoStrip>,
    ) -> async_graphql::Result<PhotoDownload> {
        let storage = storage(ctx)?;
        // Photos shared with the caller download too, so one without a
        // library of their own may: a library no one has stands in for it,
        // as they have no locked photos.
        let user = access::user(ctx)?;
        let caller = PhotoCaller {
            user,
            session: noflex_storage::access::caller_session(ctx),
            library: storage
                .photo_library_of(user)
                .await
                .map_err(gql_err)?
                .map_or(LibraryId::from_uuid(uuid::Uuid::nil()), |library| {
                    library.library_id
                }),
        };
        let (works, file_name) = match (work_ids, month, library) {
            (Some(works), None, false) => {
                if works.len() > MAX_DOWNLOAD {
                    return Err(async_graphql::Error::new(format!(
                        "a download takes at most {MAX_DOWNLOAD} photos"
                    )));
                }
                let works = downloadable(ctx, caller, works).await?;
                let name = match works.as_slice() {
                    [one] => {
                        let title = storage
                            .get_work(*one)
                            .await
                            .map_err(gql_err)?
                            .map(|work| work.title)
                            .unwrap_or_default();
                        let stem = title.rsplit_once('.').map_or(title.as_str(), |(s, _)| s);
                        format!("{stem}.zip")
                    }
                    _ => format!("Photos ({}).zip", works.len()),
                };
                (works, name)
            }
            (None, Some(month), false) => {
                if !is_month(&month) {
                    return Err(async_graphql::Error::new("a month is written YYYY-MM"));
                }
                let works = storage
                    .photo_month_assets(caller.user, noflex_storage::PhotoScope::Timeline, &month)
                    .await
                    .map_err(gql_err)?
                    .into_iter()
                    .map(|asset| asset.work_id)
                    .collect();
                (works, format!("Photos {month}.zip"))
            }
            (None, None, true) => {
                let mut works: Vec<WorkId> = storage
                    .photo_library_assets(caller.library)
                    .await
                    .map_err(gql_err)?
                    .into_iter()
                    .map(|asset| asset.work_id)
                    .collect();
                if unlocked(ctx, caller) {
                    works.extend(
                        storage
                            .locked_photo_assets(caller.library)
                            .await
                            .map_err(gql_err)?
                            .into_iter()
                            .filter(|asset| asset.trashed_at.is_none())
                            .map(|asset| asset.work_id),
                    );
                }
                let today = OffsetDateTime::now_utc().date();
                (works, format!("Photos export {today}.zip"))
            }
            _ => {
                return Err(async_graphql::Error::new(
                    "name either photos, a month or the whole library to download",
                ));
            }
        };
        if works.is_empty() {
            return Err(async_graphql::Error::new("there's nothing to download"));
        }
        let count = u32::try_from(works.len()).unwrap_or(u32::MAX);
        let url = vault(ctx)?
            .photo_download_url(
                caller,
                works,
                &file_name,
                PhotoDownloadOptions {
                    strip,
                    export: library,
                },
            )
            .map_err(gql_err)?;
        Ok(PhotoDownload {
            url,
            file_name,
            count,
        })
    }

    /// Start importing a Google Takeout into the caller's library: name its
    /// archives (`.zip`, as Takeout split them), then send each to its URL.
    /// Photos are added as uploads are, counted against the quota, with
    /// what Takeout kept beside them: when and where each was taken, its
    /// description, whether it was a favorite, the albums it was in.
    async fn begin_takeout_import(
        &self,
        ctx: &Context<'_>,
        archives: Vec<TakeoutArchiveInput>,
    ) -> async_graphql::Result<TakeoutImportStart> {
        let caller = caller(ctx).await?;
        let archives: Vec<(String, u64)> = archives
            .into_iter()
            .map(|a| (a.file_name.trim().to_string(), a.size_bytes))
            .collect();
        if archives
            .iter()
            .any(|(name, _)| !name.to_ascii_lowercase().ends_with(".zip"))
        {
            return Err(async_graphql::Error::new(
                "a Takeout comes as .zip archives",
            ));
        }
        let (import, upload_urls) = vault(ctx)?
            .begin_takeout_import(caller, &archives)
            .await
            .map_err(gql_err)?;
        Ok(TakeoutImportStart {
            import,
            upload_urls,
        })
    }

    /// Stop an import. What it added stays. The caller's own, or an
    /// attached folder's for an administrator.
    async fn cancel_photo_import(
        &self,
        ctx: &Context<'_>,
        import_id: PhotoImportId,
    ) -> async_graphql::Result<PhotoImport> {
        let user = access::request_user(ctx)?;
        let storage = storage(ctx)?;
        let import = storage
            .get_photo_import(import_id)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("import not found"))?;
        let owner = storage
            .get_photo_library(import.library_id)
            .await
            .map_err(gql_err)?
            .map(|library| library.owner_id);
        let allowed = owner == Some(user.user_id)
            || (user.is_admin && import.source == PhotoImportSource::Folder);
        if !allowed {
            return Err(async_graphql::Error::new("import not found"));
        }
        vault(ctx)?
            .cancel_photo_import(import_id)
            .await
            .map_err(gql_err)
    }

    /// Attach a folder on the server to a user's Photos library and import
    /// what it holds. The folder is only read: the library keeps sealed
    /// copies, which count towards what it takes up but aren't held to its
    /// quota. Administrator only.
    async fn attach_photo_folder(
        &self,
        ctx: &Context<'_>,
        user_id: UserId,
        path: String,
    ) -> async_graphql::Result<AttachedPhotoFolder> {
        access::require_admin(ctx)?;
        let storage = storage(ctx)?;
        let library = storage
            .photo_library_of(user_id)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("they don't have a Photos library"))?;
        let path = std::path::PathBuf::from(path.trim());
        if !path.is_absolute() {
            return Err(async_graphql::Error::new("pick a folder on the server"));
        }
        if !tokio::fs::metadata(&path)
            .await
            .is_ok_and(|meta| meta.is_dir())
        {
            return Err(async_graphql::Error::new("that folder doesn't exist"));
        }
        let folder = AttachedPhotoFolder {
            id: PhotoFolderId::new(),
            library_id: library.library_id,
            path: path.to_string_lossy().into_owned(),
            attached_at: OffsetDateTime::now_utc(),
        };
        storage
            .attach_photo_folder(&folder)
            .await
            .map_err(gql_err)?;
        vault(ctx)?
            .import_photo_folder(&folder)
            .await
            .map_err(gql_err)?;
        Ok(folder)
    }

    /// Import what an attached folder holds that its library hasn't yet.
    /// Administrator only.
    async fn import_photo_folder(
        &self,
        ctx: &Context<'_>,
        folder_id: PhotoFolderId,
    ) -> async_graphql::Result<PhotoImport> {
        access::require_admin(ctx)?;
        let folder = storage(ctx)?
            .get_attached_photo_folder(folder_id)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("folder not found"))?;
        vault(ctx)?
            .import_photo_folder(&folder)
            .await
            .map_err(gql_err)
    }

    /// Detach a server folder; what it imported stays in the library.
    /// Administrator only.
    async fn detach_photo_folder(
        &self,
        ctx: &Context<'_>,
        folder_id: PhotoFolderId,
    ) -> async_graphql::Result<Option<AttachedPhotoFolder>> {
        access::require_admin(ctx)?;
        storage(ctx)?
            .detach_photo_folder(folder_id)
            .await
            .map_err(gql_err)
    }

    /// The server's key files, for backing up somewhere apart from the
    /// server: whoever has them and a copy of its disks can read every
    /// photo. Asks for the administrator's password again.
    async fn export_server_keys(
        &self,
        ctx: &Context<'_>,
        password: String,
    ) -> async_graphql::Result<Vec<ServerKeyExport>> {
        access::require_admin(ctx)?;
        let user_id = access::user(ctx)?;
        let user = storage(ctx)?
            .get_user(user_id)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("user not found"))?;
        crate::profile::confirm_password(ctx, &user, &password).await?;
        let keys = vault(ctx)?.export_server_keys().await.map_err(gql_err)?;
        tracing::warn!(user = %user_id, keys = keys.len(), "server keys exported");
        Ok(keys)
    }
}
