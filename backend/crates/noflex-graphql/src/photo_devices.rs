// SPDX-License-Identifier: AGPL-3.0-only

//! What a device backing up its camera roll asks about its own copies: its
//! ids for photos the library has, and whether the library keeps a file's
//! exact bytes before the device deletes its copy.

use std::sync::Arc;

use async_graphql::{Context, Object};
use noflex_storage::{Storage, photo_saver::PhotoHeldOriginal};

use crate::{
    access,
    error::gql_err,
    photos::{MAX_CHECKSUMS, is_checksum},
};

/// The most ids one `photoDeviceAssetsPresent` asks about.
const MAX_DEVICE_ASSET_IDS: usize = 1000;

/// The longest id `beginPhotoUpload` keeps, so nothing longer can be present.
const MAX_DEVICE_ASSET_ID_BYTES: usize = 512;

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

#[derive(Default)]
pub struct PhotoDevicesQuery;

#[Object]
impl PhotoDevicesQuery {
    /// Which of `deviceAssetIds` the caller's library already has a photo
    /// for, so a device skips hashing them again. At most 1000 a call. Empty
    /// without a library.
    async fn photo_device_assets_present(
        &self,
        ctx: &Context<'_>,
        device_asset_ids: Vec<String>,
    ) -> async_graphql::Result<Vec<String>> {
        if device_asset_ids.len() > MAX_DEVICE_ASSET_IDS {
            return Err(async_graphql::Error::new(format!(
                "ask about at most {MAX_DEVICE_ASSET_IDS} device ids at once"
            )));
        }
        if device_asset_ids
            .iter()
            .any(|id| id.len() > MAX_DEVICE_ASSET_ID_BYTES)
        {
            return Err(async_graphql::Error::new(format!(
                "a device's id for a file is at most {MAX_DEVICE_ASSET_ID_BYTES} bytes"
            )));
        }
        let storage = storage(ctx)?;
        let Some(library) = storage
            .photo_library_of(access::user(ctx)?)
            .await
            .map_err(gql_err)?
        else {
            return Ok(Vec::new());
        };
        storage
            .photo_device_assets_present(library.library_id, &device_asset_ids)
            .await
            .map_err(gql_err)
    }

    /// Which of `checksums` (SHA-256, hex) the caller's library keeps right
    /// now exactly as uploaded, outside the Locked Folder and the trash, and
    /// how each is kept. A device asks just before deleting its own copies:
    /// one absent here may not be safe to delete, and an `OPTIMIZED` one
    /// keeps only the storage saver's copy once its original goes. At most
    /// 1000 a call. Empty without a library.
    async fn photo_originals_held(
        &self,
        ctx: &Context<'_>,
        checksums: Vec<String>,
    ) -> async_graphql::Result<Vec<PhotoHeldOriginal>> {
        if checksums.len() > MAX_CHECKSUMS {
            return Err(async_graphql::Error::new(format!(
                "ask about at most {MAX_CHECKSUMS} checksums at once"
            )));
        }
        let checksums: Vec<String> = checksums
            .into_iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if !checksums.iter().all(|c| is_checksum(c)) {
            return Err(async_graphql::Error::new("a checksum is 64 hex digits"));
        }
        let storage = storage(ctx)?;
        let Some(library) = storage
            .photo_library_of(access::user(ctx)?)
            .await
            .map_err(gql_err)?
        else {
            return Ok(Vec::new());
        };
        storage
            .photo_originals_held(library.library_id, &checksums)
            .await
            .map_err(gql_err)
    }
}
