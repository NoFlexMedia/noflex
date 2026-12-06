// SPDX-License-Identifier: AGPL-3.0-only

//! Storage-shape types for a Photos library's Locked Folder.

use crate::{domain::MediaFile, photos::PhotoDerivative};

/// Every file an asset keeps: its media files and the pictures made from
/// them.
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

/// How the files a write records are kept: plain, or sealed under which
/// key. The store records them only while that still holds for their
/// asset, so nothing it keeps is sealed under a key the asset left, a
/// library released or a Locked Folder reset retired.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealedUnder {
    /// Not sealed: the asset is out of the Locked Folder.
    Plain,
    /// The library's data key, named by its check value (as given to
    /// [`init_photo_library_key`](crate::Storage::init_photo_library_key)):
    /// the asset is out of the Locked Folder.
    Library([u8; 32]),
    /// A Locked Folder's key, named by its check value (as given to
    /// [`create_photo_locked_folder`](crate::Storage::create_photo_locked_folder)):
    /// the asset is in that folder.
    Folder([u8; 32]),
}

impl SealedUnder {
    pub fn locked(self) -> bool {
        matches!(self, Self::Folder(_))
    }

    /// How files kept so are named.
    pub fn form(self) -> crate::photo_encryption::FileForm {
        use crate::photo_encryption::FileForm;
        match self {
            Self::Plain => FileForm::Plain,
            Self::Library(_) => FileForm::Sealed,
            Self::Folder(_) => FileForm::Locked,
        }
    }
}

/// A file written again, under another key or none, at a new path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResealedFile {
    pub from: String,
    pub to: String,
}
