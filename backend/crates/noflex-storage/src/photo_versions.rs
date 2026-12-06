// SPDX-License-Identifier: AGPL-3.0-only

//! The version an owner's photo URLs carry (`?v=`), so a client keeps what
//! they serve for good. It names every path the asset's files and pictures
//! are stored at, and no path is ever written twice, so while a URL's
//! version is current it serves the same bytes; anything made, replaced,
//! moved or discarded makes a new one. Whoever else sees the photo gets no
//! version, as taking back a share must stop kept copies being shown.

use std::collections::HashMap;

use noflex_core::WorkId;

use crate::photos::PhotoAsset;

/// The version of an asset stored at `paths`, in any order; `None` when it
/// has nothing stored. FNV-1a over the sorted paths: it tells one set from
/// the next, and nothing depends on it being hard to forge, as the server
/// checks it against the set it reads.
pub fn photo_url_version<'a>(paths: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut paths: Vec<&str> = paths.into_iter().collect();
    if paths.is_empty() {
        return None;
    }
    paths.sort_unstable();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for path in paths {
        for byte in path.bytes().chain([0]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    Some(format!("{hash:016x}"))
}

/// Batches the versions of a page of assets' URLs: one query for all of
/// them. An asset with nothing stored is absent.
pub struct PhotoVersionLoader {
    storage: std::sync::Arc<dyn crate::Storage>,
}

impl PhotoVersionLoader {
    /// Loads through `storage`; holds no cache across requests.
    pub fn new(storage: std::sync::Arc<dyn crate::Storage>) -> Self {
        Self { storage }
    }
}

impl async_graphql::dataloader::Loader<WorkId> for PhotoVersionLoader {
    type Value = String;
    type Error = String;

    async fn load(&self, keys: &[WorkId]) -> Result<HashMap<WorkId, String>, Self::Error> {
        let mut paths: HashMap<WorkId, Vec<String>> = HashMap::new();
        for (work, path) in self
            .storage
            .photo_stored_paths(keys)
            .await
            .map_err(|e| e.to_string())?
        {
            paths.entry(work).or_default().push(path);
        }
        Ok(paths
            .into_iter()
            .filter_map(|(work, paths)| {
                photo_url_version(paths.iter().map(String::as_str)).map(|v| (work, v))
            })
            .collect())
    }
}

/// The version `asset`'s URLs carry for the caller: only its owner's, and
/// never a Locked Folder photo's, whose bytes aren't kept at all.
pub(crate) async fn owner_version(
    ctx: &async_graphql::Context<'_>,
    asset: &PhotoAsset,
) -> async_graphql::Result<Option<String>> {
    let viewer = crate::access::request_user(ctx)?;
    if asset.locked || viewer.user_id != asset.owner_id {
        return Ok(None);
    }
    match ctx.data_opt::<async_graphql::dataloader::DataLoader<PhotoVersionLoader>>() {
        Some(loader) => loader
            .load_one(asset.work_id)
            .await
            .map_err(async_graphql::Error::new),
        None => {
            let paths = crate::domain::complex_storage(ctx)?
                .photo_stored_paths(&[asset.work_id])
                .await
                .map_err(|e| async_graphql::Error::new(e.to_string()))?;
            Ok(photo_url_version(
                paths.iter().map(|(_, path)| path.as_str()),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::photo_url_version;

    #[test]
    fn a_version_names_the_set_of_paths() {
        assert_eq!(photo_url_version([]), None);
        let one = photo_url_version(["a/1.sealed", "a/2.sealed"]);
        assert_eq!(one, photo_url_version(["a/2.sealed", "a/1.sealed"]));
        assert_ne!(one, photo_url_version(["a/1.sealed"]));
        assert_ne!(one, photo_url_version(["a/1.sealed", "a/3.sealed"]));
        // Paths are told apart, not run together.
        assert_ne!(
            photo_url_version(["ab", "c"]),
            photo_url_version(["a", "bc"])
        );
        assert_eq!(one.expect("a version").len(), 16);
    }
}
