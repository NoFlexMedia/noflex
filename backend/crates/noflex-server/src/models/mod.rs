// SPDX-License-Identifier: AGPL-3.0-only

//! The pinned models the server runs, downloaded the first time something
//! needs them: Photos' analysis once a Photos library exists, music's once a
//! music library does, or a plugin reading one of their files.
//!
//! A model is in place when every file of it is in `<assets>/<dir>/` with
//! its pinned hash (a Nix deployment, or an operator placing them by hand),
//! or in `<models_dir>/pinned/<dir>/`, where downloads land. Pre-placed files
//! are hashed once a process; a download is hashed as it streams, renamed
//! into place only when it matches, and stamped with the hash it matched,
//! so it's trusted from then on. One task downloads a model however many
//! ask for it, and nothing waits on it: what needs a model that isn't here
//! carries on without it.
//!
//! Downloads go only to the pinned hosts, or a mirror, and carry nothing
//! about the server or its users. A model whose terms don't let it be
//! shipped (`redistribute = false`) downloads only once an administrator
//! accepts them, and until then its files in the downloads folder don't
//! count either: they may be another server's, copied over with its data.
//! Files an operator places in the assets folder are theirs to answer for.

pub mod catalog;
mod fetch;

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

use async_trait::async_trait;
pub use catalog::{Feature, Model, ModelFile, catalog};
use noflex_plugin_host::{AssetError, AssetSource, resolve_under};
use noflex_storage::Storage;
use tokio::sync::watch;

/// How long a model whose download failed waits before the next need
/// tries it again. An administrator can retry sooner.
const RETRY_AFTER: Duration = Duration::from_secs(30 * 60);
/// Waits between attempts at one file before the download counts as failed.
const BACKOFF: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(5 * 60),
];

/// What the operator configured (`[models]`).
#[derive(Debug, Clone, Default)]
pub struct ModelSettings {
    /// Download a model when it's first needed. Off, only an
    /// administrator's request downloads one.
    pub download: bool,
    /// Fetch `<mirror>/<dir>/<file>` in place of each pin's URL.
    pub mirror: Option<String>,
}

/// Where one model stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelState {
    /// Not here. Nothing has needed it yet, or it can't come by itself.
    Missing,
    /// Its files are being looked for and hashed.
    Checking,
    /// Bytes in hand, and the model's size when the hosts said it.
    Downloading {
        bytes: u64,
        total: Option<u64>,
    },
    /// In place, in this folder.
    Ready(PathBuf),
    Failed(String),
}

/// One model as [`ModelStore::statuses`] has it.
#[derive(Debug, Clone)]
pub struct ModelStatus {
    pub model: &'static Model,
    pub state: ModelState,
    /// Whether it downloads by itself when it's needed.
    pub automatic: bool,
    /// Whether an administrator accepted its terms; only asked of a model
    /// that isn't `redistribute`.
    pub accepted: bool,
}

/// Why an administrator's request to download a model was refused.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("no model is pinned by that name")]
    Unknown,
    #[error("that model comes only with the server's assets")]
    NotDownloadable,
    #[error(transparent)]
    Storage(#[from] noflex_storage::error::StorageError),
}

/// How hard a caller wants a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// Use it if it's here; download nothing.
    Look,
    /// Something needs it: download it if the settings allow.
    Need,
    /// An administrator asked: download it now.
    Now,
}

/// Size and modification time of each of a model's pre-placed files.
type Placed = Vec<(u64, Option<SystemTime>)>;

struct Entry {
    state: ModelState,
    /// Whether its folders have been looked through since the start.
    looked: bool,
    /// Download once the look in progress finds nothing.
    then_download: bool,
    failed_at: Option<Instant>,
    /// Pre-placed files that didn't match their pins, so they aren't
    /// hashed again until they change.
    rejected: Option<Placed>,
}

impl Default for Entry {
    fn default() -> Self {
        Self {
            state: ModelState::Missing,
            looked: false,
            then_download: false,
            failed_at: None,
            rejected: None,
        }
    }
}

#[derive(Default)]
struct Inner {
    entries: HashMap<&'static str, Entry>,
    accepted: HashSet<String>,
}

/// The models, where they are, and their downloads. See the module docs.
pub struct ModelStore {
    catalog: &'static [Model],
    assets: Option<PathBuf>,
    dir: PathBuf,
    settings: ModelSettings,
    client: reqwest::Client,
    storage: Option<Arc<dyn Storage>>,
    backoff: Vec<Duration>,
    retry_after: Duration,
    inner: Mutex<Inner>,
    changed: watch::Sender<u64>,
}

impl ModelStore {
    /// `assets` is where models may be pre-placed (`plugin.assets_dir`);
    /// `dir` is where downloads land, `pinned/` in the models directory.
    pub fn new(
        assets: Option<PathBuf>,
        dir: PathBuf,
        settings: ModelSettings,
    ) -> reqwest::Result<Self> {
        let mirror_host = settings
            .mirror
            .as_deref()
            .and_then(|mirror| reqwest::Url::parse(mirror).ok())
            .and_then(|url| url.host_str().map(str::to_string));
        Ok(Self {
            catalog: catalog(),
            assets,
            dir,
            settings,
            client: fetch::client(mirror_host)?,
            storage: None,
            backoff: BACKOFF.to_vec(),
            retry_after: RETRY_AFTER,
            inner: Mutex::default(),
            changed: watch::channel(0).0,
        })
    }

    /// Keep administrators' acceptances in `storage`, starting from
    /// `accepted`, what it held at start.
    pub fn with_storage(mut self, storage: Arc<dyn Storage>, accepted: Vec<String>) -> Self {
        self.storage = Some(storage);
        self.lock().accepted = accepted.into_iter().collect();
        self
    }

    /// The configured assets folder, where models may be pre-placed.
    pub fn assets_dir(&self) -> Option<&Path> {
        self.assets.as_deref()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn notify(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Changes whenever a model's state does, though not with each byte
    /// a download brings.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// The pinned model and file `name` (`dir/file`) names.
    fn pinned(&self, name: &str) -> Option<(&'static Model, &'static ModelFile)> {
        let (dir, file) = name.split_once('/')?;
        let model = self.model(dir)?;
        Some((model, model.file(file)?))
    }

    fn model(&self, dir: &str) -> Option<&'static Model> {
        self.catalog.iter().find(|m| m.dir == dir)
    }

    fn state(&self, model: &Model) -> ModelState {
        self.lock()
            .entries
            .get(model.dir.as_str())
            .map_or(ModelState::Missing, |entry| entry.state.clone())
    }

    /// The file `name` (`<dir>/<file>`, as `cargo xtask model-fetch` lays
    /// them out) when its model is in place. Looks for a model not seen
    /// yet, or newly placed, without waiting or downloading it. A name no
    /// pin has is looked for in the assets folder.
    pub fn path(self: &Arc<Self>, name: &str) -> Option<PathBuf> {
        let Some((model, file)) = self.pinned(name) else {
            return self
                .assets
                .as_ref()
                .map(|assets| assets.join(name))
                .filter(|path| path.is_file());
        };
        self.ask(model, Ask::Look);
        match self.state(model) {
            ModelState::Ready(root) => Some(root.join(&file.name)),
            _ => None,
        }
    }

    /// Something needs `dir`: download it if it isn't here and the
    /// settings allow. Returns at once.
    pub fn want(self: &Arc<Self>, dir: &str) {
        if let Some(model) = self.model(dir) {
            self.ask(model, Ask::Need);
        }
    }

    /// `feature` needs its models: each downloads if the settings allow.
    pub fn want_all(self: &Arc<Self>, feature: Feature) {
        for model in self.catalog.iter().filter(|m| m.feature == feature) {
            self.ask(model, Ask::Need);
        }
    }

    /// An administrator asked for `dir`: accept its terms where they need
    /// that, and download it now, whatever the settings, or try a failed
    /// download again.
    pub async fn download_now(self: &Arc<Self>, dir: &str) -> Result<(), ModelError> {
        let model = self.model(dir).ok_or(ModelError::Unknown)?;
        if !model.fetchable() {
            return Err(ModelError::NotDownloadable);
        }
        if !model.redistribute {
            let accepted = {
                let mut inner = self.lock();
                inner.accepted.insert(model.dir.clone());
                let mut accepted: Vec<_> = inner.accepted.iter().cloned().collect();
                accepted.sort();
                accepted
            };
            if let Some(storage) = &self.storage {
                storage.set_enabled_models(accepted).await?;
            }
        }
        self.ask(model, Ask::Now);
        Ok(())
    }

    /// Every pinned model as it stands.
    pub fn statuses(&self) -> Vec<ModelStatus> {
        self.catalog
            .iter()
            .map(|model| ModelStatus {
                model,
                state: self.state(model),
                automatic: self.allowed(model),
                accepted: self.lock().accepted.contains(&model.dir),
            })
            .collect()
    }

    /// Wait until `dir` is no longer being looked for or downloaded, and
    /// say where it ended up.
    pub async fn settled(&self, dir: &str) -> ModelState {
        let Some(model) = self.model(dir) else {
            return ModelState::Missing;
        };
        self.wait_while(model, |state| {
            matches!(state, ModelState::Checking | ModelState::Downloading { .. })
        })
        .await
    }

    async fn wait_while(&self, model: &Model, busy: fn(&ModelState) -> bool) -> ModelState {
        let mut changes = self.subscribe();
        loop {
            let state = self.state(model);
            if !busy(&state) || changes.changed().await.is_err() {
                return state;
            }
        }
    }

    /// Whether `model` downloads by itself when needed.
    fn allowed(&self, model: &Model) -> bool {
        self.settings.download
            && model.fetchable()
            && (model.redistribute || self.lock().accepted.contains(&model.dir))
    }

    fn ask(self: &Arc<Self>, model: &'static Model, ask: Ask) {
        let download = match ask {
            Ask::Look => false,
            Ask::Need => self.allowed(model),
            Ask::Now => true,
        };
        let placed = self.placed(model);
        let mut inner = self.lock();
        let entry = inner.entries.entry(model.dir.as_str()).or_default();
        // Files placed since the last look, or changed since they were refused.
        let newly_placed = placed.is_some_and(|placed| entry.rejected.as_ref() != Some(&placed));
        let start = match &entry.state {
            ModelState::Ready(_) | ModelState::Downloading { .. } => false,
            ModelState::Checking => {
                entry.then_download |= download;
                false
            }
            ModelState::Failed(_) => {
                newly_placed
                    || download
                        && (ask == Ask::Now
                            || entry
                                .failed_at
                                .is_none_or(|at| at.elapsed() >= self.retry_after))
            }
            ModelState::Missing => !entry.looked || download || newly_placed,
        };
        if start {
            entry.state = ModelState::Checking;
            entry.then_download = download;
            drop(inner);
            self.notify();
            tokio::spawn(self.clone().settle(model));
        }
    }

    /// Size and modification time of `model`'s files in the assets folder,
    /// when every one of them is there.
    fn placed(&self, model: &Model) -> Option<Placed> {
        let root = self.assets.as_ref()?.join(&model.dir);
        model
            .files
            .iter()
            .map(|file| {
                let meta = std::fs::metadata(root.join(&file.name)).ok()?;
                meta.is_file().then(|| (meta.len(), meta.modified().ok()))
            })
            .collect()
    }

    /// Look for `model`, then download it if it wasn't found and that was
    /// asked for meanwhile.
    async fn settle(self: Arc<Self>, model: &'static Model) {
        let (rejected, accepted) = {
            let inner = self.lock();
            let rejected = inner
                .entries
                .get(model.dir.as_str())
                .and_then(|entry| entry.rejected.clone());
            (rejected, inner.accepted.contains(&model.dir))
        };
        let placed = self.placed(model);
        let assets = self.assets.clone();
        let downloads = (model.redistribute || accepted).then(|| self.dir.clone());
        let found = tokio::task::spawn_blocking(move || {
            locate(
                assets.as_deref(),
                downloads.as_deref(),
                model,
                placed,
                rejected,
            )
        })
        .await
        .unwrap_or_else(|e| Located::Missing {
            rejected: None,
            error: Some(e.to_string()),
        });
        let download = {
            let mut inner = self.lock();
            let entry = inner.entries.entry(model.dir.as_str()).or_default();
            entry.looked = true;
            match found {
                Located::Here(root) => {
                    tracing::info!(model = %model.dir, path = %root.display(), "models: in place");
                    entry.state = ModelState::Ready(root);
                    false
                }
                Located::Missing { rejected, error } => {
                    entry.rejected = rejected;
                    if let Some(error) = error {
                        entry.state = ModelState::Failed(error);
                        entry.failed_at = Some(Instant::now());
                        false
                    } else if entry.then_download {
                        entry.state = ModelState::Downloading {
                            bytes: 0,
                            total: None,
                        };
                        true
                    } else {
                        entry.state = ModelState::Missing;
                        false
                    }
                }
            }
        };
        self.notify();
        if download {
            self.download(model).await;
        }
    }

    fn url(&self, model: &Model, file: &ModelFile) -> Option<String> {
        match &self.settings.mirror {
            Some(mirror) => Some(format!(
                "{}/{}/{}",
                mirror.trim_end_matches('/'),
                model.dir,
                file.name
            )),
            None => file.url.clone(),
        }
    }

    fn set_state(&self, model: &'static Model, state: ModelState) {
        let mut inner = self.lock();
        let entry = inner.entries.entry(model.dir.as_str()).or_default();
        if matches!(state, ModelState::Failed(_)) {
            entry.failed_at = Some(Instant::now());
        }
        entry.state = state;
    }

    async fn download(&self, model: &'static Model) {
        let root = self.dir.join(&model.dir);
        let total = self.size(model).await;
        let mut done = 0;
        tracing::info!(model = %model.dir, bytes = ?total, "models: downloading");
        for file in &model.files {
            let dest = root.join(&file.name);
            if !stamped(&dest, &file.sha256) {
                let Some(url) = self.url(model, file) else {
                    self.set_state(model, ModelState::Failed("not downloadable".into()));
                    self.notify();
                    return;
                };
                let progress = |bytes| {
                    self.set_state(
                        model,
                        ModelState::Downloading {
                            bytes: done + bytes,
                            total,
                        },
                    )
                };
                let mut attempt = 0;
                loop {
                    match fetch::fetch(&self.client, &url, &file.sha256, &dest, &progress).await {
                        Ok(()) => break,
                        Err(error) if attempt < self.backoff.len() => {
                            tracing::warn!(model = %model.dir, file = %file.name, %error, "models: download failed; trying again");
                            tokio::time::sleep(self.backoff[attempt]).await;
                            attempt += 1;
                        }
                        Err(error) => {
                            tracing::warn!(model = %model.dir, file = %file.name, %error, "models: download failed");
                            self.set_state(model, ModelState::Failed(error.to_string()));
                            self.notify();
                            return;
                        }
                    }
                }
            }
            done += tokio::fs::metadata(&dest).await.map_or(0, |m| m.len());
        }
        tracing::info!(model = %model.dir, "models: downloaded");
        self.set_state(model, ModelState::Ready(root));
        self.notify();
    }

    /// The model's size, from the hosts, when every file's is known.
    async fn size(&self, model: &Model) -> Option<u64> {
        let mut total = 0;
        for file in &model.files {
            let url = self.url(model, file)?;
            let response = self.client.head(&url).send().await.ok()?;
            total += response
                .headers()
                .get(reqwest::header::CONTENT_LENGTH)?
                .to_str()
                .ok()?
                .parse::<u64>()
                .ok()?;
        }
        Some(total)
    }
}

/// Where a look for a model's files ended.
enum Located {
    Here(PathBuf),
    Missing {
        /// The pre-placed files, when they didn't match their pins.
        rejected: Option<Placed>,
        /// Why the folders couldn't be read.
        error: Option<String>,
    },
}

/// Whether `dest` was downloaded against `sha256`.
fn stamped(dest: &Path, sha256: &str) -> bool {
    dest.is_file()
        && std::fs::read_to_string(fetch::stamp_of(dest)).is_ok_and(|stamp| stamp.trim() == sha256)
}

/// `model` in the assets folder, hashed unless these files were refused
/// before, or else in `downloads`, when given. Blocking.
fn locate(
    assets: Option<&Path>,
    downloads: Option<&Path>,
    model: &Model,
    placed: Option<Placed>,
    rejected: Option<Placed>,
) -> Located {
    let mut refused = rejected.clone();
    if let (Some(assets), Some(placed)) = (assets, placed)
        && rejected.as_ref() != Some(&placed)
    {
        let root = assets.join(&model.dir);
        let matches = model.files.iter().all(|file| {
            let path = root.join(&file.name);
            match fetch::hash_file(&path) {
                Ok(got) if got == file.sha256 => true,
                Ok(got) => {
                    tracing::warn!(model = %model.dir, file = %file.name, %got, want = %file.sha256, "models: a pre-placed file doesn't match its pin");
                    false
                }
                Err(error) => {
                    tracing::warn!(model = %model.dir, file = %file.name, %error, "models: reading a pre-placed file failed");
                    false
                }
            }
        });
        if matches {
            return Located::Here(root);
        }
        refused = Some(placed);
    }
    if let Some(downloads) = downloads {
        let root = downloads.join(&model.dir);
        if model
            .files
            .iter()
            .all(|file| stamped(&root.join(&file.name), &file.sha256))
        {
            return Located::Here(root);
        }
    }
    Located::Missing {
        rejected: refused,
        error: None,
    }
}

/// [`ModelStore`] as plugins' `host-assets` and `host-inference` see it: a
/// pinned model's file once it's in place, needing it otherwise; any other
/// name under the assets folder.
pub struct PluginAssets(pub Arc<ModelStore>);

#[async_trait]
impl AssetSource for PluginAssets {
    async fn resolve(&self, name: &str) -> Result<PathBuf, AssetError> {
        let store = &self.0;
        let Some((model, file)) = store.pinned(name) else {
            return match &store.assets {
                Some(assets) => resolve_under(assets, name).await,
                None => Err(AssetError::Unavailable(
                    "asset store not configured on this host".into(),
                )),
            };
        };
        store.ask(model, Ask::Need);
        let state = store
            .wait_while(model, |state| matches!(state, ModelState::Checking))
            .await;
        let dir = &model.dir;
        match state {
            ModelState::Ready(root) => Ok(root.join(&file.name)),
            ModelState::Downloading { .. } | ModelState::Checking => Err(AssetError::Unavailable(
                format!("the model `{dir}` is downloading"),
            )),
            ModelState::Failed(error) => Err(AssetError::Unavailable(format!(
                "downloading the model `{dir}` failed: {error}"
            ))),
            ModelState::Missing => Err(AssetError::Unavailable(format!(
                "the model `{dir}` isn't installed, and isn't downloaded automatically"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use sha2::{Digest, Sha256};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    /// How the fixture answers one GET.
    #[derive(Clone, Copy)]
    enum Serve {
        Whole,
        /// Every byte flipped: the right length, the wrong hash.
        Wrong,
        /// The full length promised, this many bytes sent, then hung up.
        Cut(usize),
    }

    /// A plain HTTP/1.1 server for one file at `/<dir>/<name>`, answering
    /// GETs by `plan` in turn and wholly after it, ranges included.
    struct Fixture {
        base: String,
        gets: Arc<AtomicUsize>,
        ranges: Arc<Mutex<Vec<Option<String>>>>,
    }

    async fn fixture(body: Vec<u8>, plan: Vec<Serve>) -> Fixture {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let base = format!("http://{}", listener.local_addr().expect("addr"));
        let gets = Arc::new(AtomicUsize::new(0));
        let ranges = Arc::new(Mutex::new(Vec::new()));
        let (body, plan) = (Arc::new(body), Arc::new(plan));
        let (counted, seen) = (gets.clone(), ranges.clone());
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let (body, plan, gets, ranges) =
                    (body.clone(), plan.clone(), counted.clone(), seen.clone());
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buf = [0; 1024];
                    while !request.ends_with(b"\r\n\r\n") {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let request = String::from_utf8_lossy(&request).to_string();
                    let len = body.len();
                    if request.starts_with("HEAD") {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = socket.write_all(head.as_bytes()).await;
                        return;
                    }
                    let range = request
                        .lines()
                        .find_map(|line| {
                            line.strip_prefix("range: ")
                                .or(line.strip_prefix("Range: "))
                        })
                        .map(str::to_string);
                    ranges.lock().unwrap().push(range.clone());
                    let n = gets.fetch_add(1, Ordering::SeqCst);
                    let from = range
                        .as_deref()
                        .and_then(|r| r.strip_prefix("bytes="))
                        .and_then(|r| r.trim_end_matches('-').parse::<usize>().ok());
                    let (status, start) = match from {
                        Some(from) => (
                            format!(
                                "206 Partial Content\r\nContent-Range: bytes {from}-{}/{len}",
                                len - 1
                            ),
                            from,
                        ),
                        None => ("200 OK".to_string(), 0),
                    };
                    let mut sent = body[start..].to_vec();
                    let promised = sent.len();
                    match plan.get(n).copied().unwrap_or(Serve::Whole) {
                        Serve::Whole => {}
                        Serve::Wrong => sent.iter_mut().for_each(|b| *b = !*b),
                        Serve::Cut(k) => sent.truncate(k),
                    }
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {promised}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(&sent).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        Fixture { base, gets, ranges }
    }

    fn body() -> Vec<u8> {
        (0..200_000u32).map(|i| (i % 251) as u8).collect()
    }

    fn model(base: &str, body: &[u8], redistribute: bool) -> Model {
        Model {
            dir: "test-model".into(),
            feature: Feature::Photos,
            slot: Some("semantic".into()),
            license: "MIT".into(),
            source: "https://example.com".into(),
            redistribute,
            files: vec![ModelFile {
                name: "model.onnx".into(),
                url: Some(format!("{base}/test-model/model.onnx")),
                sha256: hex::encode(Sha256::digest(body)),
            }],
        }
    }

    fn store(model: Model, assets: Option<PathBuf>, dir: &Path, download: bool) -> Arc<ModelStore> {
        let mut store = ModelStore::new(
            assets,
            dir.to_path_buf(),
            ModelSettings {
                download,
                mirror: None,
            },
        )
        .expect("client");
        store.catalog = Vec::leak(vec![model]);
        store.backoff = vec![Duration::from_millis(10); 3];
        Arc::new(store)
    }

    #[tokio::test]
    async fn a_mismatched_download_is_refused_and_tried_again() {
        let body = body();
        let fx = fixture(body.clone(), vec![Serve::Wrong]).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store(model(&fx.base, &body, true), None, dir.path(), true);
        store.want("test-model");
        let root = dir.path().join("test-model");
        assert_eq!(
            store.settled("test-model").await,
            ModelState::Ready(root.clone())
        );
        assert_eq!(fx.gets.load(Ordering::SeqCst), 2);
        assert_eq!(std::fs::read(root.join("model.onnx")).expect("model"), body);
        assert!(!root.join(".model.onnx.part").exists());
    }

    #[tokio::test]
    async fn a_cut_download_resumes_where_it_stopped() {
        let body = body();
        let fx = fixture(body.clone(), vec![Serve::Cut(70_000)]).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store(model(&fx.base, &body, true), None, dir.path(), true);
        store.want("test-model");
        assert!(matches!(
            store.settled("test-model").await,
            ModelState::Ready(_)
        ));
        let ranges = fx.ranges.lock().unwrap().clone();
        assert_eq!(ranges.len(), 2);
        assert_eq!(ranges[0], None);
        let resumed_from: usize = ranges[1]
            .as_deref()
            .and_then(|r| r.strip_prefix("bytes="))
            .and_then(|r| r.trim_end_matches('-').parse().ok())
            .expect("a range");
        assert!(resumed_from > 0 && resumed_from <= 70_000, "{resumed_from}");
        let got = std::fs::read(dir.path().join("test-model/model.onnx")).expect("model");
        assert_eq!(got, body);
    }

    #[tokio::test]
    async fn concurrent_needs_share_one_download() {
        let body = body();
        let fx = fixture(body.clone(), Vec::new()).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store(model(&fx.base, &body, true), None, dir.path(), true);
        let assets = Arc::new(PluginAssets(store.clone()));
        let asks = (0..8).map(|i| {
            let (store, assets) = (store.clone(), assets.clone());
            tokio::spawn(async move {
                if i % 2 == 0 {
                    store.want("test-model");
                } else {
                    let _ = assets.resolve("test-model/model.onnx").await;
                }
            })
        });
        futures::future::join_all(asks).await;
        assert!(matches!(
            store.settled("test-model").await,
            ModelState::Ready(_)
        ));
        assert_eq!(fx.gets.load(Ordering::SeqCst), 1);
        let path = assets
            .resolve("test-model/model.onnx")
            .await
            .expect("in place");
        assert_eq!(path, dir.path().join("test-model/model.onnx"));
    }

    #[tokio::test]
    async fn a_pre_placed_model_is_used_when_it_matches_and_replaced_when_not() {
        let body = body();
        let fx = fixture(body.clone(), Vec::new()).await;
        let assets = tempfile::tempdir().expect("tempdir");
        let placed = assets.path().join("test-model");
        std::fs::create_dir_all(&placed).expect("mkdir");
        std::fs::write(placed.join("model.onnx"), &body).expect("place");
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store(
            model(&fx.base, &body, true),
            Some(assets.path().to_path_buf()),
            dir.path(),
            true,
        );
        store.want("test-model");
        assert_eq!(
            store.settled("test-model").await,
            ModelState::Ready(placed.clone())
        );
        assert_eq!(
            store.path("test-model/model.onnx"),
            Some(placed.join("model.onnx"))
        );
        assert_eq!(fx.gets.load(Ordering::SeqCst), 0);

        // A file that isn't what's pinned is downloaded over, beside it.
        std::fs::write(placed.join("model.onnx"), b"something else").expect("place");
        let other = tempfile::tempdir().expect("tempdir");
        let store = store_again(&fx, &body, assets.path(), other.path());
        store.want("test-model");
        assert_eq!(
            store.settled("test-model").await,
            ModelState::Ready(other.path().join("test-model"))
        );
        assert_eq!(fx.gets.load(Ordering::SeqCst), 1);
    }

    fn store_again(fx: &Fixture, body: &[u8], assets: &Path, dir: &Path) -> Arc<ModelStore> {
        store(
            model(&fx.base, body, true),
            Some(assets.to_path_buf()),
            dir,
            true,
        )
    }

    #[tokio::test]
    async fn nothing_downloads_while_downloading_is_off_until_an_administrator_asks() {
        let body = body();
        let fx = fixture(body.clone(), Vec::new()).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store(model(&fx.base, &body, true), None, dir.path(), false);
        store.want("test-model");
        store.want_all(Feature::Photos);
        assert_eq!(store.settled("test-model").await, ModelState::Missing);
        let refused = PluginAssets(store.clone())
            .resolve("test-model/model.onnx")
            .await;
        assert!(matches!(refused, Err(AssetError::Unavailable(_))));
        assert_eq!(fx.gets.load(Ordering::SeqCst), 0);
        assert!(!store.statuses()[0].automatic);

        store.download_now("test-model").await.expect("asked");
        assert!(matches!(
            store.settled("test-model").await,
            ModelState::Ready(_)
        ));
        assert_eq!(fx.gets.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_model_whose_terms_need_accepting_waits_for_an_administrator() {
        let body = body();
        let fx = fixture(body.clone(), Vec::new()).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store(model(&fx.base, &body, false), None, dir.path(), true);
        store.want_all(Feature::Photos);
        assert_eq!(store.settled("test-model").await, ModelState::Missing);
        assert_eq!(fx.gets.load(Ordering::SeqCst), 0);

        store.download_now("test-model").await.expect("accepted");
        assert!(matches!(
            store.settled("test-model").await,
            ModelState::Ready(_)
        ));
        assert!(store.statuses()[0].accepted);
    }

    #[tokio::test]
    async fn a_download_whose_terms_nobody_here_accepted_isnt_used() {
        let body = body();
        let fx = fixture(body.clone(), Vec::new()).await;
        let dir = tempfile::tempdir().expect("tempdir");
        // Another server's download, copied over with its data.
        let accepted = store(model(&fx.base, &body, false), None, dir.path(), true);
        accepted.download_now("test-model").await.expect("accepted");
        let root = dir.path().join("test-model");
        assert_eq!(
            accepted.settled("test-model").await,
            ModelState::Ready(root.clone())
        );

        let store = store(model(&fx.base, &body, false), None, dir.path(), true);
        store.want_all(Feature::Photos);
        assert_eq!(store.settled("test-model").await, ModelState::Missing);
        assert_eq!(store.path("test-model/model.onnx"), None);
        let refused = PluginAssets(store.clone())
            .resolve("test-model/model.onnx")
            .await;
        assert!(matches!(refused, Err(AssetError::Unavailable(_))));

        // Accepting it uses the files already there.
        store.download_now("test-model").await.expect("accepted");
        assert_eq!(store.settled("test-model").await, ModelState::Ready(root));
        assert_eq!(fx.gets.load(Ordering::SeqCst), 1);
    }
}
