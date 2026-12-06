// SPDX-License-Identifier: AGPL-3.0-only
//
// Accelerator packs: ONNX Runtime execution providers built as plugins, which
// load into the runtime the server already has. Pinned in
// `packaging/accelerators.toml`; each is its vendor's Python wheel, of which only
// the package directory is kept.
//
// A pack is found, in order, in the system's packs folder (`inference.packs_dir`,
// which a NixOS host fills), in a release bundle's `onnxruntime/accelerators/`,
// or in `<data_dir>/accelerators/`, where an administrator's downloads land.
// Downloads go only to the pinned URL, are hashed as they stream, unpacked into
// a staging folder and renamed into place whole.

use std::{
    collections::HashMap,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::{io::AsyncWriteExt, task::JoinHandle};

use crate::hardware::{DeviceKind, Vendor};

/// Where a downloaded pack records the wheel it came from.
const STAMP: &str = ".pack-sha256";

/// One accelerator pack, as pinned for the target the server was built for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pack {
    /// Stable: `webgpu`, `openvino`, `nv-tensorrt-rtx`. Also the name its
    /// library is registered under.
    pub id: String,
    pub name: String,
    pub summary: String,
    /// Whose devices it drives.
    pub vendors: Vec<Vendor>,
    pub kinds: Vec<DeviceKind>,
    /// Lower is tried first.
    pub rank: u32,
    pub license: String,
    /// Terms to read before downloading, when they're more than an open license.
    pub terms: Option<String>,
    /// Library basenames to load before the provider, which names them without
    /// a path.
    pub preload: Vec<String>,
    pub url: String,
    pub sha256: String,
    /// Bytes to download, and on disk once unpacked.
    pub size: u64,
    pub unpacked: u64,
    /// The provider library, inside the pack's folder.
    pub library: String,
    /// The release bundle carries it.
    pub bundled: bool,
    /// The wheel's package directory, which becomes the pack's folder.
    wheel_dir: String,
}

#[derive(Deserialize)]
struct Pins {
    pack: Vec<PackPin>,
}

#[derive(Deserialize)]
struct PackPin {
    id: String,
    name: String,
    summary: String,
    vendors: Vec<String>,
    kinds: Vec<String>,
    rank: u32,
    license: String,
    terms: Option<String>,
    dir: String,
    #[serde(default)]
    preload: Vec<String>,
    build: Vec<BuildPin>,
}

#[derive(Deserialize)]
struct BuildPin {
    target: String,
    url: String,
    sha256: String,
    size: u64,
    unpacked: u64,
    library: String,
    #[serde(default)]
    bundled: bool,
}

/// The packs pinned for `target`, from the pins file's text.
///
/// # Panics
/// On a malformed pins file, which the tests catch before a build ships.
pub fn catalog_for(pins: &str, target: &str) -> Vec<Pack> {
    let pins: Pins = toml::from_str(pins).expect("packaging/accelerators.toml is malformed");
    let mut packs: Vec<Pack> = pins
        .pack
        .into_iter()
        .filter_map(|pin| {
            let build = pin.build.into_iter().find(|b| b.target == target)?;
            Some(Pack {
                vendors: pin
                    .vendors
                    .iter()
                    .map(|v| match v.as_str() {
                        "nvidia" => Vendor::Nvidia,
                        "amd" => Vendor::Amd,
                        "intel" => Vendor::Intel,
                        "apple" => Vendor::Apple,
                        "qualcomm" => Vendor::Qualcomm,
                        other => panic!("unknown pack vendor `{other}`"),
                    })
                    .collect(),
                kinds: pin
                    .kinds
                    .iter()
                    .map(|k| match k.as_str() {
                        "gpu" => DeviceKind::Gpu,
                        "npu" => DeviceKind::Npu,
                        other => panic!("unknown pack kind `{other}`"),
                    })
                    .collect(),
                id: pin.id,
                name: pin.name,
                summary: pin.summary,
                rank: pin.rank,
                license: pin.license,
                terms: pin.terms,
                preload: pin.preload,
                url: build.url,
                sha256: build.sha256.to_ascii_lowercase(),
                size: build.size,
                unpacked: build.unpacked,
                library: build.library,
                bundled: build.bundled,
                wheel_dir: pin.dir,
            })
        })
        .collect();
    packs.sort_by_key(|pack| pack.rank);
    packs
}

/// The packs pinned for the target this server was built for.
pub fn catalog() -> &'static [Pack] {
    static CATALOG: LazyLock<Vec<Pack>> = LazyLock::new(|| {
        catalog_for(
            include_str!(concat!(env!("OUT_DIR"), "/accelerators.toml")),
            env!("NOFLEX_TARGET"),
        )
    });
    &CATALOG
}

/// Where a pack present on this host came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackSource {
    /// The host's packs folder, as a NixOS configuration provides.
    System,
    /// Inside the release bundle.
    Bundled,
    /// An administrator downloaded it.
    Downloaded,
}

/// A pack's download, while one is running or after it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallPhase {
    Downloading,
    Unpacking,
    Failed,
}

#[derive(Debug, Clone)]
pub struct Install {
    pub phase: InstallPhase,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub error: Option<String>,
}

/// Why an administrator's request about a pack was refused.
#[derive(Debug, Clone, thiserror::Error)]
pub enum PackError {
    #[error("no accelerator pack `{0}` is available for this server's platform")]
    Unknown(String),
    #[error("accelerator packs can't be downloaded without a data directory")]
    NoDirectory,
    #[error("{0} is already being downloaded")]
    Busy(String),
    #[error("{0} comes with the server and can't be removed here")]
    NotRemovable(String),
    #[error("{0} isn't installed")]
    NotInstalled(String),
    #[error("could not download the pack: {0}")]
    Download(String),
    #[error("the pack arrived corrupted (its checksum doesn't match)")]
    Corrupt,
    #[error("the pack has no `{0}` in it")]
    Incomplete(String),
    #[error("{0}")]
    Io(String),
}

impl From<std::io::Error> for PackError {
    fn from(e: std::io::Error) -> Self {
        PackError::Io(e.to_string())
    }
}

struct Job {
    state: Arc<Mutex<Install>>,
    task: Option<JoinHandle<()>>,
}

/// The pack folders and the downloads feeding them.
pub struct PackStore {
    catalog: Vec<Pack>,
    system_dir: Option<PathBuf>,
    bundled_dir: Option<PathBuf>,
    download_dir: Option<PathBuf>,
    client: reqwest::Client,
    jobs: Mutex<HashMap<String, Job>>,
}

impl std::fmt::Debug for PackStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PackStore")
            .field("system_dir", &self.system_dir)
            .field("bundled_dir", &self.bundled_dir)
            .field("download_dir", &self.download_dir)
            .finish_non_exhaustive()
    }
}

impl PackStore {
    /// The store over the built-in catalog: `system_dir` from the
    /// configuration, the bundle's packs, and downloads into `download_dir`.
    pub fn new(system_dir: Option<PathBuf>, download_dir: Option<PathBuf>) -> Self {
        Self::with_catalog(
            catalog().to_vec(),
            system_dir,
            noflex_core::bundle::dir("onnxruntime").map(|dir| dir.join("accelerators")),
            download_dir,
        )
    }

    /// A store over any catalog and folders, as tests build one.
    pub fn with_catalog(
        catalog: Vec<Pack>,
        system_dir: Option<PathBuf>,
        bundled_dir: Option<PathBuf>,
        download_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            catalog,
            system_dir,
            bundled_dir,
            download_dir,
            client: reqwest::Client::builder()
                .user_agent(concat!("noflex/", env!("CARGO_PKG_VERSION")))
                .build()
                .unwrap_or_default(),
            jobs: Mutex::default(),
        }
    }

    pub fn catalog(&self) -> &[Pack] {
        &self.catalog
    }

    pub fn pack(&self, id: &str) -> Result<&Pack, PackError> {
        self.catalog
            .iter()
            .find(|pack| pack.id == id)
            .ok_or_else(|| PackError::Unknown(id.to_string()))
    }

    /// Where `pack` is on this host, and how it got there.
    pub fn locate(&self, pack: &Pack) -> Option<(PathBuf, PackSource)> {
        let present = |root: &Option<PathBuf>| {
            let dir = root.as_ref()?.join(&pack.id);
            dir.join(&pack.library).is_file().then_some(dir)
        };
        if let Some(dir) = present(&self.system_dir) {
            return Some((dir, PackSource::System));
        }
        if let Some(dir) = present(&self.bundled_dir) {
            return Some((dir, PackSource::Bundled));
        }
        // A download counts only if it's the pinned wheel's: after an upgrade
        // pins another, the old one is offered for replacement.
        let dir = present(&self.download_dir)?;
        let stamp = std::fs::read_to_string(dir.join(STAMP)).ok()?;
        (stamp.trim() == pack.sha256).then_some((dir, PackSource::Downloaded))
    }

    /// The download of `id` in progress or last ended badly, if any.
    pub fn install(&self, id: &str) -> Option<Install> {
        self.jobs
            .lock()
            .expect("pack mutex poisoned")
            .get(id)
            .map(|job| job.state.lock().expect("pack mutex poisoned").clone())
    }

    fn is_running(&self, id: &str) -> bool {
        self.install(id)
            .is_some_and(|install| install.phase != InstallPhase::Failed)
    }

    /// Start downloading `id`; `then` runs once it's in place, to load it.
    ///
    /// # Errors
    /// An unknown pack, no data directory, or one already downloading.
    pub fn start_install(
        self: &Arc<Self>,
        id: &str,
        then: impl FnOnce() + Send + 'static,
    ) -> Result<Install, PackError> {
        let pack = self.pack(id)?.clone();
        let root = self.download_dir.clone().ok_or(PackError::NoDirectory)?;
        let mut jobs = self.jobs.lock().expect("pack mutex poisoned");
        if jobs.get(id).is_some_and(|job| {
            job.state.lock().expect("pack mutex poisoned").phase != InstallPhase::Failed
        }) {
            return Err(PackError::Busy(pack.name));
        }
        let state = Arc::new(Mutex::new(Install {
            phase: InstallPhase::Downloading,
            bytes_done: 0,
            bytes_total: pack.size,
            error: None,
        }));
        let this = Arc::clone(self);
        let job_state = Arc::clone(&state);
        let task = tokio::spawn(async move {
            match this.download(&pack, &root, &job_state).await {
                Ok(()) => {
                    this.jobs
                        .lock()
                        .expect("pack mutex poisoned")
                        .remove(&pack.id);
                    tracing::info!(pack = %pack.id, "inference: accelerator pack installed");
                    then();
                }
                Err(e) => {
                    tracing::warn!(pack = %pack.id, error = %e, "inference: accelerator pack download failed");
                    let _ = tokio::fs::remove_dir_all(staging(&root, &pack.id)).await;
                    let mut state = job_state.lock().expect("pack mutex poisoned");
                    state.phase = InstallPhase::Failed;
                    state.error = Some(e.to_string());
                }
            }
        });
        jobs.insert(
            id.to_string(),
            Job {
                state: Arc::clone(&state),
                task: Some(task),
            },
        );
        tracing::info!(pack = id, "inference: accelerator pack download started");
        let snapshot = state.lock().expect("pack mutex poisoned").clone();
        Ok(snapshot)
    }

    /// Stop the download of `id`, discarding what it fetched. Whether one was
    /// running.
    pub async fn cancel_install(&self, id: &str) -> bool {
        let task = {
            let mut jobs = self.jobs.lock().expect("pack mutex poisoned");
            match jobs.remove(id) {
                Some(mut job) => job.task.take(),
                None => return false,
            }
        };
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        if let Some(root) = &self.download_dir {
            let _ = tokio::fs::remove_dir_all(staging(root, id)).await;
        }
        tracing::info!(pack = id, "inference: accelerator pack download cancelled");
        true
    }

    /// Delete a downloaded pack. A library already loaded stays in memory until
    /// the server restarts; nothing uses it from now on.
    ///
    /// # Errors
    /// A pack that isn't downloaded, or that's downloading.
    pub async fn remove(&self, id: &str) -> Result<(), PackError> {
        let pack = self.pack(id)?;
        if self.is_running(id) {
            return Err(PackError::Busy(pack.name.clone()));
        }
        match self.locate(pack) {
            Some((dir, PackSource::Downloaded)) => {
                tokio::fs::remove_dir_all(dir).await?;
                tracing::info!(pack = id, "inference: accelerator pack removed");
                Ok(())
            }
            Some(_) => Err(PackError::NotRemovable(pack.name.clone())),
            None => Err(PackError::NotInstalled(pack.name.clone())),
        }
    }

    async fn download(
        &self,
        pack: &Pack,
        root: &Path,
        state: &Mutex<Install>,
    ) -> Result<(), PackError> {
        let staging = staging(root, &pack.id);
        let _ = tokio::fs::remove_dir_all(&staging).await;
        tokio::fs::create_dir_all(&staging).await?;
        let wheel = staging.join("pack.whl");
        let mut response = self
            .client
            .get(&pack.url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| PackError::Download(e.without_url().to_string()))?;
        let mut out = tokio::fs::File::create(&wheel).await?;
        let mut hash = Sha256::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| PackError::Download(e.without_url().to_string()))?
        {
            hash.update(&chunk);
            out.write_all(&chunk).await?;
            state.lock().expect("pack mutex poisoned").bytes_done += chunk.len() as u64;
        }
        out.flush().await?;
        drop(out);
        if hex::encode(hash.finalize()) != pack.sha256 {
            return Err(PackError::Corrupt);
        }
        state.lock().expect("pack mutex poisoned").phase = InstallPhase::Unpacking;
        let unpacked = staging.join("pack");
        let (wheel_dir, library, from) =
            (pack.wheel_dir.clone(), pack.library.clone(), wheel.clone());
        let into = unpacked.clone();
        tokio::task::spawn_blocking(move || unpack(&from, &wheel_dir, &into))
            .await
            .map_err(|e| PackError::Io(e.to_string()))??;
        if !unpacked.join(&library).is_file() {
            return Err(PackError::Incomplete(library));
        }
        tokio::fs::write(unpacked.join(STAMP), &pack.sha256).await?;
        let target = root.join(&pack.id);
        let _ = tokio::fs::remove_dir_all(&target).await;
        tokio::fs::rename(&unpacked, &target).await?;
        tokio::fs::remove_dir_all(&staging).await?;
        Ok(())
    }
}

fn staging(root: &Path, id: &str) -> PathBuf {
    root.join(format!(".{id}.partial"))
}

/// Unpacks the files under `wheel_dir/` in the wheel at `wheel` into `into`,
/// leaving out the Python that loads them in a wheel's own use.
fn unpack(wheel: &Path, wheel_dir: &str, into: &Path) -> Result<(), PackError> {
    let file = std::fs::File::open(wheel)?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| PackError::Io(format!("not a wheel: {e}")))?;
    let prefix = format!("{wheel_dir}/");
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|e| PackError::Io(e.to_string()))?;
        let name = entry
            .name()
            .map_err(|e| PackError::Io(e.to_string()))?
            .into_owned();
        let Some(relative) = name.strip_prefix(&prefix) else {
            continue;
        };
        if entry.is_dir()
            || relative.is_empty()
            || relative.ends_with(".py")
            || relative.contains("__pycache__")
        {
            continue;
        }
        let relative = Path::new(relative);
        if !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        {
            return Err(PackError::Io(format!(
                "the wheel names an unsafe path `{name}`"
            )));
        }
        let to = into.join(relative);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&to)?;
        let mut buffer = vec![0u8; 1 << 16];
        loop {
            let read = entry.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            std::io::Write::write_all(&mut out, &buffer[..read])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pinned_catalog_parses_for_every_platform() {
        let pins = include_str!(concat!(env!("OUT_DIR"), "/accelerators.toml"));
        let linux = catalog_for(pins, "x86_64-unknown-linux-gnu");
        let ids: Vec<_> = linux.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["nv-tensorrt-rtx", "openvino", "webgpu"]);
        assert!(linux.iter().find(|p| p.id == "webgpu").unwrap().bundled);
        assert!(
            linux
                .iter()
                .all(|p| p.sha256.len() == 64 && p.url.starts_with("https://"))
        );

        let windows = catalog_for(pins, "x86_64-pc-windows-msvc");
        assert!(windows.iter().all(|p| p.library.ends_with(".dll")));
        assert!(!windows.iter().any(|p| p.id == "webgpu"));

        let mac = catalog_for(pins, "aarch64-apple-darwin");
        assert_eq!(mac.len(), 1);
        assert!(mac[0].bundled && mac[0].library.ends_with(".dylib"));
        assert!(catalog_for(pins, "riscv64gc-unknown-linux-gnu").is_empty());
    }
}
