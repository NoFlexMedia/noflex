// SPDX-License-Identifier: AGPL-3.0-only

//! Storage-shape types for a Photos library's Locked Folder.

use crate::{domain::MediaFile, photos::PhotoDerivative};

/// Every sealed file an asset keeps: its media files and the pictures made
/// from them.
#[derive(Debug, Clone, Default)]
pub struct PhotoAssetFiles {
    pub media: Vec<MediaFile>,
    pub derivatives: Vec<PhotoDerivative>,
}

impl PhotoAssetFiles {
    /// Every path, media files first.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.media
            .iter()
            .map(|m| m.path.as_str())
            .chain(self.derivatives.iter().map(|d| d.path.as_str()))
    }
}

/// The key the sealed files a write records were sealed under. The store
/// records them only while their asset's files are still under that key,
/// so nothing it keeps is sealed under a key the asset left or a Locked
/// Folder reset retired.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealedUnder {
    /// The library's data key: the asset is out of the Locked Folder.
    Library,
    /// A Locked Folder's key, named by its check value (as given to
    /// [`create_photo_locked_folder`](crate::Storage::create_photo_locked_folder)):
    /// the asset is in that folder.
    Folder([u8; 32]),
}

impl SealedUnder {
    pub fn locked(self) -> bool {
        matches!(self, Self::Folder(_))
    }
}

/// A sealed file sealed again, under another key, at a new path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResealedFile {
    pub from: String,
    pub to: String,
}
