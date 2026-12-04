// SPDX-License-Identifier: AGPL-3.0-only

use std::path::{Path, PathBuf};

/// The folders plugins load from, in order. When two plugins share a
/// `plugin_id`, the one in the **later** folder wins, so a user's build shadows
/// the system's. The server's `plugin.search_path` config supplies the list.
#[derive(Debug, Clone)]
pub struct SearchPath {
    dirs: Vec<PathBuf>,
}

impl SearchPath {
    /// A search path over `paths`, in order.
    pub fn from_explicit<I, P>(paths: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        Self {
            dirs: paths.into_iter().map(Into::into).collect(),
        }
    }

    /// Enumerate `.wasm` files in every folder, in search order.
    /// Missing or non-directory paths are silently skipped (initial-scan
    /// tolerance).
    pub fn discover_wasm_files(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for dir in &self.dirs {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if is_wasm_file(&p) {
                    out.push(p);
                }
            }
        }
        out
    }

    /// Iterator over the directory paths configured for watching by [`crate::watcher`].
    pub fn directories(&self) -> impl Iterator<Item = &Path> {
        self.dirs.iter().map(PathBuf::as_path)
    }
}

fn is_wasm_file(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("wasm"))
        && p.is_file()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::*;

    #[test]
    fn discovers_wasm_files_in_explicit_dir() {
        let tmp = tempdir().unwrap();
        let wasm_path = tmp.path().join("test.wasm");
        let ignored = tmp.path().join("readme.txt");
        fs::write(&wasm_path, b"\0asm\x01\0\0\0").unwrap();
        fs::write(&ignored, b"hello").unwrap();

        let sp = SearchPath::from_explicit([tmp.path()]);
        let found = sp.discover_wasm_files();
        assert_eq!(found.len(), 1);
        assert_eq!(found, [wasm_path]);
    }

    #[test]
    fn discovery_tolerates_missing_dirs() {
        let sp = SearchPath::from_explicit(["/nonexistent/path/that/should/not/exist"]);
        assert!(sp.discover_wasm_files().is_empty());
    }
}
