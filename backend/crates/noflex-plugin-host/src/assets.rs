// SPDX-License-Identifier: AGPL-3.0-only

//! Where `host-assets` and `host-inference` find the files plugins name:
//! model weights and tokenizers.

use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;

/// Why a name didn't resolve to a file.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    #[error("no such asset")]
    NotFound,
    /// The name, followed through links, leaves the assets directory.
    #[error("asset escapes the assets directory")]
    Escapes,
    /// Empty, absolute, or with `..` or a backslash in it.
    #[error("invalid asset name")]
    Invalid,
    /// The file is on its way, or can't come without an administrator;
    /// the message says which, for the plugin's error.
    #[error("{0}")]
    Unavailable(String),
    #[error(transparent)]
    Io(std::io::Error),
}

/// Turns a plugin's asset name (`dir/file`) into the file to read. The
/// server's implementation knows the pinned models and downloads them.
#[async_trait]
pub trait AssetSource: Send + Sync {
    async fn resolve(&self, name: &str) -> Result<PathBuf, AssetError>;
}

/// The assets a plugin reads, shared by every plugin.
pub type Assets = Arc<dyn AssetSource>;

/// Names resolved under one directory, never leaving it.
#[derive(Debug, Clone)]
pub struct AssetsDir(pub PathBuf);

#[async_trait]
impl AssetSource for AssetsDir {
    async fn resolve(&self, name: &str) -> Result<PathBuf, AssetError> {
        resolve_under(&self.0, name).await
    }
}

/// `name` under `root`, refusing any name that would leave it, through a
/// link included.
pub async fn resolve_under(root: &Path, name: &str) -> Result<PathBuf, AssetError> {
    if name.is_empty() || name.contains('\\') {
        return Err(AssetError::Invalid);
    }
    let mut lexical = root.to_path_buf();
    for component in Path::new(name).components() {
        match component {
            Component::Normal(part) => lexical.push(part),
            _ => return Err(AssetError::Invalid),
        }
    }
    let canonical = |path| async move {
        tokio::fs::canonicalize(path)
            .await
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => AssetError::NotFound,
                _ => AssetError::Io(e),
            })
    };
    let canonical_root = canonical(root.to_path_buf()).await?;
    let canonical_path = canonical(lexical).await?;
    if !canonical_path.starts_with(&canonical_root) {
        return Err(AssetError::Escapes);
    }
    Ok(canonical_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn accepts_relative_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("models");
        tokio::fs::create_dir_all(root.join("potion"))
            .await
            .unwrap();
        tokio::fs::write(root.join("potion/base.bin"), b"model")
            .await
            .unwrap();
        assert_eq!(
            resolve_under(&root, "potion/base.bin").await.unwrap(),
            root.canonicalize().unwrap().join("potion/base.bin")
        );
    }

    #[tokio::test]
    async fn rejects_lexical_and_symlink_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("models");
        tokio::fs::create_dir(&root).await.unwrap();
        assert!(resolve_under(&root, "../secret").await.is_err());
        assert!(resolve_under(&root, "./model.bin").await.is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let outside = dir.path().join("secret");
            std::fs::write(&outside, b"secret").unwrap();
            symlink(&outside, root.join("final-link")).unwrap();
            assert!(matches!(
                resolve_under(&root, "final-link").await.unwrap_err(),
                AssetError::Escapes
            ));

            let outside_dir = dir.path().join("outside");
            std::fs::create_dir(&outside_dir).unwrap();
            std::fs::write(outside_dir.join("nested"), b"secret").unwrap();
            symlink(&outside_dir, root.join("dir-link")).unwrap();
            assert!(matches!(
                resolve_under(&root, "dir-link/nested").await.unwrap_err(),
                AssetError::Escapes
            ));
        }
    }
}
