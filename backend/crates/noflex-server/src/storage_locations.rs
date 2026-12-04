// SPDX-License-Identifier: AGPL-3.0-only
//
// Moving where the server keeps its data and caches from the admin UI.
// Changes go to the user-tier config file, which the environment outranks, so
// a location the environment sets (the NixOS module, a container) or a file
// the server can't write is reported as locked, with where to change it.
//
// A new data folder is filled at the next start, however that start comes:
// `set` leaves a marker in it naming the folder to move from, and
// `relocate_data` carries it out before anything opens the database. A server
// restarted by its service manager can never come up on an empty folder while
// its data sits in the old one.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use noflex_graphql::storage_locations::{
    ConfigSource, StorageFolder, StorageFolderError, StorageFolderKey, StorageFolderService,
    StorageSettings,
};
use tokio::sync::Notify;

use crate::config::Config;

/// Left in a new data folder, holding the path of the folder to move from.
pub const MOVE_MARKER: &str = ".noflex-move-from";

const KEYS: [StorageFolderKey; 3] = [
    StorageFolderKey::Data,
    StorageFolderKey::Cache,
    StorageFolderKey::Transcode,
];

/// Where a key lives in the TOML (its tables, then its name), and which
/// variable overrides it.
struct Spec {
    tables: &'static [&'static str],
    name: &'static str,
    env: &'static str,
}

fn spec(key: StorageFolderKey) -> Spec {
    match key {
        StorageFolderKey::Data => Spec {
            tables: &[],
            name: "data_dir",
            env: "NOFLEX_DATA_DIR",
        },
        StorageFolderKey::Cache => Spec {
            tables: &[],
            name: "cache_dir",
            env: "NOFLEX_CACHE_DIR",
        },
        StorageFolderKey::Transcode => Spec {
            tables: &["cache"],
            name: "transcode_dir",
            env: "NOFLEX_CACHE_TRANSCODE_DIR",
        },
    }
}

fn resolved(config: &Config, key: StorageFolderKey) -> PathBuf {
    match key {
        StorageFolderKey::Data => config.data_dir.clone(),
        StorageFolderKey::Cache => config.cache_dir.clone(),
        StorageFolderKey::Transcode => config.transcode_dir(),
    }
}

/// The server's [`StorageFolderService`], for one run of it.
pub struct ServerStorageLocations {
    running: Config,
    user_file: PathBuf,
    system_file: PathBuf,
    restart: Arc<Notify>,
    last_error: Option<String>,
    /// Serializes writes to the config file.
    writing: Mutex<()>,
}

impl ServerStorageLocations {
    /// `running` is the configuration this run started with; `restart` is
    /// what the serve loop waits on; `last_error` is why this start couldn't
    /// move the data folder, if it couldn't.
    pub fn new(running: Config, restart: Arc<Notify>, last_error: Option<String>) -> Self {
        Self {
            running,
            user_file: Config::user_config_path(),
            system_file: noflex_core::system_dirs::config().join("config.toml"),
            restart,
            last_error,
            writing: Mutex::new(()),
        }
    }

    /// The configuration the next start reads.
    fn pending(&self) -> Config {
        Config::load_from(&self.user_file).unwrap_or_else(|_| self.running.clone())
    }

    fn source(&self, key: StorageFolderKey) -> ConfigSource {
        let spec = spec(key);
        if std::env::var_os(spec.env).is_some_and(|value| !value.is_empty()) {
            ConfigSource::Environment
        } else if file_sets(&self.user_file, &spec) {
            ConfigSource::ConfigFile
        } else if file_sets(&self.system_file, &spec) {
            ConfigSource::SystemFile
        } else {
            ConfigSource::Default
        }
    }

    fn locked_reason(&self, key: StorageFolderKey, writable: bool) -> Option<String> {
        let env = spec(key).env;
        if self.source(key) == ConfigSource::Environment {
            Some(format!(
                "Set by {env} in the server’s environment. Change it where the server is \
                 started — the NixOS module, the container or the service — then restart it."
            ))
        } else if !writable {
            Some(format!(
                "The server can’t write {}. On NixOS it’s part of the system configuration: \
                 change it there.",
                self.user_file.display()
            ))
        } else {
            None
        }
    }

    fn write(&self, key: StorageFolderKey, value: Option<&Path>) -> io::Result<()> {
        let spec = spec(key);
        let text = match fs::read_to_string(&self.user_file) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        let mut document: toml_edit::DocumentMut = text
            .parse()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        match value {
            Some(value) => {
                let mut item = document.as_item_mut();
                for table in spec.tables {
                    item = &mut item[table];
                }
                item[spec.name] = toml_edit::value(value.display().to_string());
            }
            None => {
                let mut table = Some(document.as_table_mut() as &mut dyn toml_edit::TableLike);
                for name in spec.tables {
                    table = table
                        .and_then(|table| table.get_mut(name))
                        .and_then(|item| item.as_table_like_mut());
                }
                if let Some(table) = table {
                    table.remove(spec.name);
                }
            }
        }
        if let Some(parent) = self.user_file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&self.user_file, document.to_string())
    }
}

impl StorageFolderService for ServerStorageLocations {
    fn settings(&self) -> StorageSettings {
        let pending = self.pending();
        let defaults = Config::default();
        let writable = writable(&self.user_file);
        let locations: Vec<_> = KEYS
            .into_iter()
            .map(|key| {
                let default_path = match key {
                    // Follows the cache folder, wherever that's going.
                    StorageFolderKey::Transcode => pending.cache_dir.join("transcode"),
                    _ => resolved(&defaults, key),
                };
                let locked_reason = self.locked_reason(key, writable);
                StorageFolder {
                    key,
                    path: resolved(&self.running, key).display().to_string(),
                    pending: resolved(&pending, key).display().to_string(),
                    default_path: default_path.display().to_string(),
                    source: self.source(key),
                    editable: locked_reason.is_none(),
                    locked_reason,
                }
            })
            .collect();
        StorageSettings {
            config_file: self.user_file.display().to_string(),
            config_writable: writable,
            restart_required: locations
                .iter()
                .any(|location| location.path != location.pending),
            locations,
            last_error: self.last_error.clone(),
        }
    }

    fn set(
        &self,
        key: StorageFolderKey,
        path: Option<String>,
    ) -> Result<StorageSettings, StorageFolderError> {
        let _writing = self
            .writing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(reason) = self.locked_reason(key, writable(&self.user_file)) {
            return Err(StorageFolderError::Locked(reason));
        }
        let path = match path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
        {
            Some(path) => Some(usable(key, Path::new(path), &self.running)?),
            None => None,
        };
        if key == StorageFolderKey::Data {
            // A move this replaces mustn't be carried out at the next start.
            let pending = self.pending().data_dir;
            if pending != self.running.data_dir && Some(&pending) != path.as_ref() {
                let _ = fs::remove_file(pending.join(MOVE_MARKER));
            }
            let target = path.clone().unwrap_or_else(|| Config::default().data_dir);
            if target != self.running.data_dir {
                fs::create_dir_all(&target)
                    .and_then(|()| {
                        fs::write(
                            target.join(MOVE_MARKER),
                            self.running.data_dir.display().to_string(),
                        )
                    })
                    .map_err(|error| {
                        tracing::warn!(%error, target = %target.display(), "can't mark data move");
                        StorageFolderError::Invalid(format!(
                            "The server can’t write to {}.",
                            target.display()
                        ))
                    })?;
            }
        }
        self.write(key, path.as_deref())
            .map_err(StorageFolderError::Write)?;
        tracing::info!(?key, path = ?path, "storage location saved; applies at the next start");
        Ok(self.settings())
    }

    fn restart(&self) {
        self.restart.notify_one();
    }
}

/// `path` as `key` would use it, once the server has made sure it can.
fn usable(
    key: StorageFolderKey,
    path: &Path,
    running: &Config,
) -> Result<PathBuf, StorageFolderError> {
    if !path.is_absolute() {
        return Err(StorageFolderError::Invalid(
            "Use an absolute path, as the server sees it.".into(),
        ));
    }
    let path = std::path::absolute(path)
        .map_err(|_| StorageFolderError::Invalid("That path can’t be used.".into()))?;
    if key == StorageFolderKey::Data && path != running.data_dir {
        if path.starts_with(&running.data_dir) || running.data_dir.starts_with(&path) {
            return Err(StorageFolderError::Invalid(
                "The data folder can’t move inside itself, or into a folder that holds it.".into(),
            ));
        }
        let occupied = fs::read_dir(&path).is_ok_and(|mut entries| {
            entries.any(|entry| entry.is_ok_and(|entry| entry.file_name() != MOVE_MARKER))
        });
        if occupied {
            return Err(StorageFolderError::Invalid(
                "Choose an empty folder: the data folder moves into it whole.".into(),
            ));
        }
    }
    let probe = path.join(".noflex-write-probe");
    fs::create_dir_all(&path)
        .and_then(|()| fs::write(&probe, b""))
        .and_then(|()| fs::remove_file(&probe))
        .map_err(|error| {
            tracing::debug!(%error, path = %path.display(), "storage location unusable");
            StorageFolderError::Invalid(format!(
                "The server can’t create or write to {}. Check it exists and the server’s \
                 user may write there.",
                path.display()
            ))
        })?;
    Ok(path)
}

/// Whether `file` has a non-empty value where `spec` says.
fn file_sets(file: &Path, spec: &Spec) -> bool {
    let Ok(text) = fs::read_to_string(file) else {
        return false;
    };
    let Ok(table) = text.parse::<toml::Table>() else {
        return false;
    };
    let mut table = &table;
    for name in spec.tables {
        match table.get(*name).and_then(toml::Value::as_table) {
            Some(next) => table = next,
            None => return false,
        }
    }
    table
        .get(spec.name)
        .and_then(toml::Value::as_str)
        .is_some_and(|value| !value.is_empty())
}

/// Whether the server can write `file`, or create it. Read-only where a
/// system manages it, as a NixOS store path is.
fn writable(file: &Path) -> bool {
    if file.exists() {
        return fs::OpenOptions::new().append(true).open(file).is_ok();
    }
    let Some(mut dir) = file.parent() else {
        return false;
    };
    while !dir.exists() {
        match dir.parent() {
            Some(parent) => dir = parent,
            None => return false,
        }
    }
    let probe = dir.join(".noflex-write-probe");
    let ok = fs::write(&probe, b"").is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// Fills `config.data_dir` from the folder its marker names, if it has one.
/// On failure the old folder is left whole, `config.data_dir` goes back to
/// it for this run, and the reason is returned; the next start tries again.
pub fn relocate_data(config: &mut Config) -> Option<String> {
    let target = config.data_dir.clone();
    let marker = target.join(MOVE_MARKER);
    let source = PathBuf::from(fs::read_to_string(&marker).ok()?.trim());
    if !source.is_dir() {
        tracing::warn!(source = %source.display(), "data move: source gone; using the new folder");
        let _ = fs::remove_file(&marker);
        return None;
    }
    tracing::info!(from = %source.display(), to = %target.display(), "moving the data folder");
    match move_contents(&source, &target) {
        Ok(()) => {
            let _ = fs::remove_file(&marker);
            tracing::info!(to = %target.display(), "data folder moved");
            None
        }
        Err(error) => {
            tracing::error!(%error, from = %source.display(), to = %target.display(), "data move failed; staying put");
            config.data_dir = source;
            Some(format!(
                "Moving the data folder to {} failed ({error}), so it stayed where it was.",
                target.display()
            ))
        }
    }
}

/// Moves everything in `from` into `to`: renamed where one filesystem holds
/// both, else copied whole before any original is removed. Leaves `from`
/// as it was on failure.
fn move_contents(from: &Path, to: &Path) -> io::Result<()> {
    let entries: Vec<PathBuf> = fs::read_dir(from)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<_>>()?;
    let mut renamed = Vec::new();
    for entry in &entries {
        let destination = to.join(entry.file_name().unwrap_or_default());
        if fs::rename(entry, &destination).is_err() {
            for (source, moved) in renamed.into_iter().rev() {
                fs::rename(moved, source)?;
            }
            return copy_then_remove(&entries, to);
        }
        renamed.push((entry.clone(), destination));
    }
    Ok(())
}

fn copy_then_remove(entries: &[PathBuf], to: &Path) -> io::Result<()> {
    let mut copied = Vec::new();
    for entry in entries {
        let destination = to.join(entry.file_name().unwrap_or_default());
        copied.push(destination.clone());
        if let Err(error) = copy_all(entry, &destination) {
            for copy in copied {
                let _ = remove_all(&copy);
            }
            return Err(error);
        }
    }
    for entry in entries {
        remove_all(entry)?;
    }
    Ok(())
}

fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(from)?.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_all(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to).map(drop)
    }
}

fn remove_all(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_everything_and_leaves_the_source_empty() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("old"), root.path().join("new"));
        fs::create_dir_all(from.join("optimized")).unwrap();
        fs::write(from.join("noflex.db"), b"db").unwrap();
        fs::write(from.join("optimized/a.mp4"), b"video").unwrap();
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join(MOVE_MARKER), from.display().to_string()).unwrap();

        let mut config = Config {
            data_dir: to.clone(),
            ..Config::default()
        };
        assert_eq!(relocate_data(&mut config), None);
        assert_eq!(config.data_dir, to);
        assert_eq!(fs::read(to.join("noflex.db")).unwrap(), b"db");
        assert_eq!(fs::read(to.join("optimized/a.mp4")).unwrap(), b"video");
        assert!(!to.join(MOVE_MARKER).exists());
        assert_eq!(fs::read_dir(&from).unwrap().count(), 0);
    }

    #[test]
    fn a_failed_copy_leaves_the_source_whole() {
        let root = tempfile::tempdir().unwrap();
        let from = root.path().join("old");
        fs::create_dir_all(from.join("recordings")).unwrap();
        fs::write(from.join("noflex.db"), b"db").unwrap();
        // A file where the copy needs a folder makes it fail partway.
        let to = root.path().join("new");
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join("recordings"), b"in the way").unwrap();

        let entries = vec![from.join("noflex.db"), from.join("recordings")];
        assert!(copy_then_remove(&entries, &to).is_err());
        assert_eq!(fs::read(from.join("noflex.db")).unwrap(), b"db");
        assert!(from.join("recordings").is_dir());
        assert!(!to.join("noflex.db").exists());
    }
}
