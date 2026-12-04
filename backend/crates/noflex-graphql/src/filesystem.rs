// SPDX-License-Identifier: AGPL-3.0-only
//
// Browsing the server's folders, so an administrator choosing a
// library's folders can pick them rather than recall paths as the
// server sees them (often inside a container).

use std::{
    io,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use async_graphql::{Context, ErrorExtensions as _, Object, SimpleObject};
use noflex_storage::Storage;

use crate::access::require_admin;

/// Where media usually lives on a server: the container's media volume and
/// the usual mount points. Only the ones that exist are offered.
const USUAL_PLACES: &[&str] = &["/media", "/mnt", "/srv", "/Volumes"];

/// The most subfolders one listing returns; past it, `truncated` is set.
const MAX_ENTRIES: usize = 5000;

/// A folder on the server and the folders directly inside it.
#[derive(Debug, SimpleObject)]
pub struct DirectoryListing {
    /// The folder listed: absolute, without `.` or `..`, and with symlinks
    /// kept as named. Empty for the list of drives on Windows.
    pub path: String,
    /// The folder above, or null at the root. On Windows, empty above a
    /// drive: the list of drives.
    pub parent: Option<String>,
    /// Subfolders, symlinks to folders included, sorted by name ignoring
    /// case. Files and names that aren't UTF-8 are left out.
    pub entries: Vec<DirectoryEntry>,
    /// More than the listing's limit were found; the rest are left out.
    pub truncated: bool,
}

/// One subfolder in a directory listing.
#[derive(Debug, SimpleObject)]
pub struct DirectoryEntry {
    pub name: String,
    /// Absolute path, ready to use as a library folder.
    pub path: String,
    /// Its name starts with a dot. The scanner skips such folders inside a
    /// library, though one can still be a library's folder itself.
    pub hidden: bool,
}

#[derive(Default)]
pub struct FilesystemQuery;

#[Object]
impl FilesystemQuery {
    /// The folders inside `path` on the server, for choosing library folders.
    /// Without `path`, the filesystem's root (on Windows, its drives).
    /// Administrators only. Fails with `code` `NOT_FOUND`, `NOT_A_FOLDER`,
    /// `UNREADABLE` or `RELATIVE_PATH`.
    async fn directory_listing(
        &self,
        ctx: &Context<'_>,
        path: Option<String>,
        #[graphql(default = false)] show_hidden: bool,
    ) -> async_graphql::Result<DirectoryListing> {
        require_admin(ctx)?;
        let path = match path.as_deref().map(str::trim) {
            None | Some("") => return Ok(roots()),
            Some(path) => PathBuf::from(path),
        };
        if !path.is_absolute() {
            return Err(refusal(
                "RELATIVE_PATH",
                "Use an absolute path, as the server sees it.",
            ));
        }
        let path = normalize(&path);
        let listed = path.clone();
        tokio::task::spawn_blocking(move || list(&listed, show_hidden))
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "directory listing: task failed");
                async_graphql::Error::new("couldn't list this folder")
            })?
            .map_err(|e| {
                tracing::debug!(path = %path.display(), error = %e, "directory listing: unreadable");
                match e.kind() {
                    io::ErrorKind::NotFound => refusal("NOT_FOUND", "There's no folder here."),
                    io::ErrorKind::NotADirectory => refusal("NOT_A_FOLDER", "This is a file, not a folder."),
                    _ => refusal("UNREADABLE", "The server can't read this folder."),
                }
            })
    }

    /// Folders worth opening a folder picker at: where the existing
    /// libraries' folders sit, then the usual mount points that exist.
    /// Administrators only.
    async fn folder_places(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<DirectoryEntry>> {
        require_admin(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let libraries = storage.list_libraries().await.map_err(|e| {
            tracing::warn!(error = %e, "folder places: libraries unreadable");
            async_graphql::Error::new("couldn't read the libraries")
        })?;
        let mut candidates: Vec<PathBuf> = libraries
            .iter()
            .flat_map(|library| &library.paths)
            .filter_map(|path| Path::new(path).parent().map(Path::to_path_buf))
            .collect();
        candidates.extend(USUAL_PLACES.iter().map(PathBuf::from));
        tokio::task::spawn_blocking(move || places(candidates))
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "folder places: task failed");
                async_graphql::Error::new("couldn't list places")
            })
    }
}

/// The candidates that are folders, other than a root, once each.
fn places(candidates: Vec<PathBuf>) -> Vec<DirectoryEntry> {
    let mut places: Vec<DirectoryEntry> = Vec::new();
    for candidate in candidates {
        if candidate.parent().is_none() || !candidate.is_dir() {
            continue;
        }
        let path = candidate.to_string_lossy().into_owned();
        if places.iter().any(|place| place.path == path) {
            continue;
        }
        let name = candidate
            .file_name()
            .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
        places.push(DirectoryEntry {
            hidden: name.starts_with('.'),
            name,
            path,
        });
    }
    places
}

fn refusal(code: &'static str, message: &str) -> async_graphql::Error {
    async_graphql::Error::new(message).extend_with(|_, ext| ext.set("code", code))
}

/// `path` with `.` dropped and `..` taken back, never above its root.
/// Lexical, so a symlinked folder keeps the name it was reached by.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if out.parent().is_some() {
                    out.pop();
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn list(path: &Path, show_hidden: bool) -> io::Result<DirectoryListing> {
    if !std::fs::metadata(path)?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let mut entries = Vec::new();
    let mut truncated = false;
    for entry in std::fs::read_dir(path)? {
        let Ok(entry) = entry else { continue };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let hidden = name.starts_with('.');
        if hidden && !show_hidden {
            continue;
        }
        let entry_path = entry.path();
        let is_dir = match entry.file_type() {
            Ok(kind) if kind.is_symlink() => entry_path.is_dir(),
            Ok(kind) => kind.is_dir(),
            Err(_) => false,
        };
        if !is_dir {
            continue;
        }
        if entries.len() == MAX_ENTRIES {
            truncated = true;
            break;
        }
        let Some(entry_path) = entry_path.to_str().map(str::to_owned) else {
            continue;
        };
        entries.push(DirectoryEntry {
            name,
            path: entry_path,
            hidden,
        });
    }
    entries.sort_by_cached_key(|entry| (entry.name.to_lowercase(), entry.name.clone()));
    Ok(DirectoryListing {
        path: path.to_string_lossy().into_owned(),
        parent: parent(path),
        entries,
        truncated,
    })
}

#[cfg(not(windows))]
fn parent(path: &Path) -> Option<String> {
    path.parent()
        .map(|parent| parent.to_string_lossy().into_owned())
}

/// Above a drive is the list of drives, asked for with an empty path.
#[cfg(windows)]
fn parent(path: &Path) -> Option<String> {
    Some(
        path.parent()
            .map_or_else(String::new, |parent| parent.to_string_lossy().into_owned()),
    )
}

#[cfg(not(windows))]
fn roots() -> DirectoryListing {
    list(Path::new("/"), false).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "directory listing: root unreadable");
        DirectoryListing {
            path: "/".into(),
            parent: None,
            entries: Vec::new(),
            truncated: false,
        }
    })
}

#[cfg(windows)]
fn roots() -> DirectoryListing {
    let entries = (b'A'..=b'Z')
        .map(|letter| format!("{}:\\", letter as char))
        .filter(|drive| Path::new(drive).is_dir())
        .map(|drive| DirectoryEntry {
            name: drive.clone(),
            path: drive,
            hidden: false,
        })
        .collect();
    DirectoryListing {
        path: String::new(),
        parent: None,
        entries,
        truncated: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_resolves_dots_without_leaving_the_root() {
        assert_eq!(
            normalize(Path::new("/srv/./media/../films/")),
            Path::new("/srv/films")
        );
        assert_eq!(normalize(Path::new("/../..")), Path::new("/"));
    }
}
