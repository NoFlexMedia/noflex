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

/// A sealed file sealed again, under another key, at a new path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResealedFile {
    pub from: String,
    pub to: String,
}
