// SPDX-License-Identifier: AGPL-3.0-only

//! Storage-shape types for whether a Photos library's files are encrypted
//! on disk, and for converting a library from one to the other.

use async_graphql::SimpleObject;
use serde::{Deserialize, Serialize};

/// What a sealed file under a library's data key ends with.
pub const SEALED_SUFFIX: &str = ".sealed";
/// What a file sealed under a Locked Folder's key ends with.
pub const LOCKED_SUFFIX: &str = ".locked";

/// How a Photos file is kept on disk, which its path says: every file's
/// name ends [`SEALED_SUFFIX`] or [`LOCKED_SUFFIX`] when it's sealed, and
/// a plain one's ends in its own extension. So a library part way through
/// converting is read a file at a time, and a file's form moves with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileForm {
    /// Its bytes as they are.
    Plain,
    /// Sealed under its library's data key.
    Sealed,
    /// Sealed under its library's Locked Folder key.
    Locked,
}

impl FileForm {
    /// The form of the file at `path`.
    pub fn of(path: &str) -> Self {
        if path.ends_with(LOCKED_SUFFIX) {
            Self::Locked
        } else if path.ends_with(SEALED_SUFFIX) {
            Self::Sealed
        } else {
            Self::Plain
        }
    }

    /// What a file of this form's name ends with.
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Sealed => SEALED_SUFFIX,
            Self::Locked => LOCKED_SUFFIX,
        }
    }

    pub fn sealed(self) -> bool {
        self != Self::Plain
    }

    /// `path` without the suffix its form gave it.
    pub fn strip(path: &str) -> &str {
        let form = Self::of(path);
        &path[..path.len() - form.suffix().len()]
    }
}

/// How far a library's files are from how its setting says they're kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoConversion {
    /// Files outside the Locked Folder.
    pub total: u64,
    /// Those still to convert.
    pub remaining: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_names_its_form() {
        assert_eq!(FileForm::of("/p/l/2024/a.jpg"), FileForm::Plain);
        assert_eq!(FileForm::of("/p/l/2024/a.jpg.sealed"), FileForm::Sealed);
        assert_eq!(FileForm::of("/p/l/2024/a.jpg.locked"), FileForm::Locked);
        assert_eq!(FileForm::strip("/p/a.jpg.sealed"), "/p/a.jpg");
        assert_eq!(FileForm::strip("/p/a.jpg"), "/p/a.jpg");
    }
}
