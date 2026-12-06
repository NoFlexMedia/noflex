// SPDX-License-Identifier: AGPL-3.0-only
//
// The models directory: administrators' own embedding models, each a folder
// holding an ONNX graph and its tokenizer. A folder gets there by hand or by
// downloading a Hugging Face repository from Administration → Indexing. That
// download is egress the host performs itself rather than through a plugin's
// allowlist, like the embeddings API: the repository comes from an
// administrator, and nothing is fetched unless they ask.
//
// One download runs at a time. It stages into a hidden folder and moves the
// files into place only once every one has arrived, so a failed or cancelled
// download leaves nothing half-written behind.

use std::{
    collections::BTreeSet,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};

use async_graphql::{Enum, SimpleObject};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::{io::AsyncWriteExt, task::JoinHandle};

/// Where Hugging Face is, unless a test says otherwise.
const HUB_URL: &str = "https://huggingface.co";

/// Written into each downloaded folder, so it can say where it came from.
const PROVENANCE_FILE: &str = "noflex-model.json";

/// The tokenizer every model needs, at the repository's root.
const TOKENIZER_FILE: &str = "tokenizer.json";

/// How deep a folder is searched for ONNX graphs.
const MAX_DEPTH: usize = 3;

/// The folder the server downloads the models it pins into (Photos' and the
/// built-in embedding model), kept out of the listing: they aren't an
/// administrator's to choose or delete.
pub const PINNED_FOLDER: &str = "pinned";

/// A folder in the models directory.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct ModelFolder {
    pub name: String,
    /// The repository it was downloaded from, when it was.
    pub repo: Option<String>,
    pub revision: Option<String>,
    /// ONNX graphs in it, relative to it.
    pub model_files: Vec<String>,
    /// Its `tokenizer.json`, relative to it, if it has one.
    pub tokenizer_file: Option<String>,
    pub size_bytes: u64,
}

/// A Hugging Face repository at one commit, as far as embedding goes.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct HubRepo {
    pub repo: String,
    /// The commit the requested revision names now.
    pub revision: String,
    pub model_files: Vec<HubFile>,
    pub has_tokenizer: bool,
    /// The folder a download of it lands in.
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct HubFile {
    pub path: String,
    /// Null when the Hub doesn't say.
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum ModelDownloadPhase {
    Downloading,
    Done,
    Failed,
    Cancelled,
}

/// The download in progress, or the last one.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct ModelDownload {
    pub repo: String,
    pub revision: String,
    pub model_file: String,
    pub folder: String,
    pub phase: ModelDownloadPhase,
    pub bytes_done: u64,
    /// Grows once the graph says which weight files it needs.
    pub bytes_total: u64,
    pub error: Option<String>,
}

/// Why the models directory refused. Messages are for the administrator.
#[derive(Debug, Error)]
pub enum ModelStoreError {
    #[error("no models directory is configured")]
    NoDirectory,
    #[error("{0}")]
    BadInput(String),
    #[error("a download is already running")]
    Busy,
    #[error("could not reach Hugging Face: {0}")]
    Unreachable(String),
    #[error("Hugging Face answered {status}: {message}")]
    Rejected { status: u16, message: String },
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

struct Running {
    state: Arc<Mutex<ModelDownload>>,
    task: Option<JoinHandle<()>>,
}

/// The models directory and the download feeding it.
pub struct ModelStore {
    dir: Option<PathBuf>,
    hub: String,
    client: reqwest::Client,
    download: Mutex<Option<Running>>,
}

impl std::fmt::Debug for ModelStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelStore")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct RepoInfo {
    sha: String,
    #[serde(default)]
    siblings: Vec<Sibling>,
}

#[derive(Deserialize)]
struct Sibling {
    rfilename: String,
    size: Option<u64>,
    lfs: Option<Lfs>,
}

#[derive(Deserialize)]
struct Lfs {
    sha256: Option<String>,
    size: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct Provenance {
    repo: String,
    revision: String,
}

impl ModelStore {
    /// The store over `dir`; `None` refuses everything.
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            hub: HUB_URL.to_string(),
            client: reqwest::Client::builder()
                .user_agent(concat!("noflex/", env!("CARGO_PKG_VERSION")))
                .build()
                .unwrap_or_default(),
            download: Mutex::default(),
        }
    }

    /// Download from `hub` instead of Hugging Face, as tests do.
    pub fn with_hub_url(mut self, hub: impl Into<String>) -> Self {
        self.hub = hub.into().trim_end_matches('/').to_string();
        self
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    fn require_dir(&self) -> Result<&Path, ModelStoreError> {
        self.dir.as_deref().ok_or(ModelStoreError::NoDirectory)
    }

    /// Every folder in the directory, by name. A missing directory has none.
    ///
    /// # Errors
    /// When the directory can't be read.
    pub async fn folders(&self) -> Result<Vec<ModelFolder>, ModelStoreError> {
        let Some(dir) = self.dir.clone() else {
            return Ok(Vec::new());
        };
        Ok(tokio::task::spawn_blocking(move || scan_folders(&dir))
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))??)
    }

    /// One folder, if it's there.
    ///
    /// # Errors
    /// A bad name, or the directory unreadable.
    pub async fn folder(&self, name: &str) -> Result<Option<ModelFolder>, ModelStoreError> {
        check_folder_name(name)?;
        Ok(self.folders().await?.into_iter().find(|f| f.name == name))
    }

    /// Delete a folder and everything in it.
    ///
    /// # Errors
    /// A bad name, or the folder can't be removed.
    pub async fn delete(&self, name: &str) -> Result<(), ModelStoreError> {
        check_folder_name(name)?;
        let path = self.require_dir()?.join(name);
        tokio::fs::remove_dir_all(&path).await?;
        tracing::info!(folder = name, "models: folder deleted");
        Ok(())
    }

    /// What `repo` holds at `revision`, without downloading it.
    ///
    /// # Errors
    /// A malformed name, or the Hub refusing or unreachable.
    pub async fn inspect(&self, repo: &str, revision: &str) -> Result<HubRepo, ModelStoreError> {
        let info = self.repo_info(repo, revision).await?;
        Ok(HubRepo {
            repo: repo.to_string(),
            folder: folder_for(repo, &info.sha),
            has_tokenizer: info.siblings.iter().any(|s| s.rfilename == TOKENIZER_FILE),
            model_files: info
                .siblings
                .iter()
                .filter(|s| is_graph(&s.rfilename))
                .map(|s| HubFile {
                    path: s.rfilename.clone(),
                    size_bytes: s.lfs.as_ref().and_then(|l| l.size).or(s.size),
                })
                .collect(),
            revision: info.sha,
        })
    }

    async fn repo_info(&self, repo: &str, revision: &str) -> Result<RepoInfo, ModelStoreError> {
        check_repo(repo)?;
        let revision = check_revision(revision)?;
        let mut url =
            url::Url::parse(&self.hub).map_err(|e| ModelStoreError::Unreachable(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|()| ModelStoreError::Unreachable("bad hub URL".to_string()))?
            .extend(["api", "models"])
            .extend(repo.split('/'))
            .extend(["revision", revision]);
        url.set_query(Some("blobs=true"));
        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| ModelStoreError::Unreachable(e.without_url().to_string()))?;
        let response = check_status(response, repo).await?;
        response
            .json::<RepoInfo>()
            .await
            .map_err(|e| ModelStoreError::Unreachable(e.without_url().to_string()))
    }

    /// The download in progress, or the last one since the server started.
    pub fn download(&self) -> Option<ModelDownload> {
        self.download
            .lock()
            .expect("model store mutex poisoned")
            .as_ref()
            .map(|running| {
                running
                    .state
                    .lock()
                    .expect("download mutex poisoned")
                    .clone()
            })
    }

    /// Start downloading `model_file` of `repo` at `revision`, with its
    /// tokenizer and whatever weight files the graph names, into a folder of
    /// the models directory. Progress is in [`Self::download`].
    ///
    /// # Errors
    /// Another download running, a bad name, a file the repository lacks, or
    /// the Hub refusing.
    pub async fn start_download(
        self: &Arc<Self>,
        repo: &str,
        revision: &str,
        model_file: &str,
    ) -> Result<ModelDownload, ModelStoreError> {
        let dir = self.require_dir()?.to_path_buf();
        if self.is_downloading() {
            return Err(ModelStoreError::Busy);
        }
        let info = self.repo_info(repo, revision).await?;
        let find = |name: &str| info.siblings.iter().find(|s| s.rfilename == name);
        let graph = find(model_file)
            .filter(|s| is_graph(&s.rfilename))
            .ok_or_else(|| {
                ModelStoreError::BadInput(format!("{repo} has no ONNX graph `{model_file}`"))
            })?;
        let tokenizer = find(TOKENIZER_FILE).ok_or_else(|| {
            ModelStoreError::BadInput(format!(
                "{repo} has no `{TOKENIZER_FILE}`; only models with a Hugging Face tokenizer work"
            ))
        })?;
        let first = vec![Fetch::from(graph), Fetch::from(tokenizer)];
        let available: Vec<Fetch> = info.siblings.iter().map(Fetch::from).collect();
        let folder = folder_for(repo, &info.sha);
        let state = Arc::new(Mutex::new(ModelDownload {
            repo: repo.to_string(),
            revision: info.sha.clone(),
            model_file: model_file.to_string(),
            folder: folder.clone(),
            phase: ModelDownloadPhase::Downloading,
            bytes_done: 0,
            bytes_total: first.iter().filter_map(|f| f.size).sum(),
            error: None,
        }));
        let mut guard = self.download.lock().expect("model store mutex poisoned");
        if guard.as_ref().is_some_and(Running::is_active) {
            return Err(ModelStoreError::Busy);
        }
        let job = Job {
            store: Arc::clone(self),
            dir,
            repo: repo.to_string(),
            revision: info.sha,
            folder,
            first,
            available,
            state: Arc::clone(&state),
        };
        let task = tokio::spawn(job.run());
        *guard = Some(Running {
            state: Arc::clone(&state),
            task: Some(task),
        });
        tracing::info!(repo, model_file, "models: download started");
        let snapshot = state.lock().expect("download mutex poisoned").clone();
        Ok(snapshot)
    }

    /// Stop the download in progress, if there is one, discarding what it fetched.
    pub async fn cancel_download(&self) -> bool {
        let (task, state, staging) = {
            let mut guard = self.download.lock().expect("model store mutex poisoned");
            let Some(running) = guard.as_mut().filter(|r| r.is_active()) else {
                return false;
            };
            let staging = self.dir.as_ref().map(|dir| {
                staging_dir(
                    dir,
                    &running
                        .state
                        .lock()
                        .expect("download mutex poisoned")
                        .folder,
                )
            });
            (running.task.take(), Arc::clone(&running.state), staging)
        };
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        if let Some(staging) = staging {
            let _ = tokio::fs::remove_dir_all(staging).await;
        }
        state.lock().expect("download mutex poisoned").phase = ModelDownloadPhase::Cancelled;
        tracing::info!("models: download cancelled");
        true
    }

    fn is_downloading(&self) -> bool {
        self.download
            .lock()
            .expect("model store mutex poisoned")
            .as_ref()
            .is_some_and(Running::is_active)
    }

    async fn fetch(
        &self,
        repo: &str,
        revision: &str,
        path: &str,
    ) -> Result<reqwest::Response, ModelStoreError> {
        let mut url =
            url::Url::parse(&self.hub).map_err(|e| ModelStoreError::Unreachable(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|()| ModelStoreError::Unreachable("bad hub URL".to_string()))?
            .extend(repo.split('/'))
            .extend(["resolve", revision])
            .extend(path.split('/'));
        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| ModelStoreError::Unreachable(e.without_url().to_string()))?;
        check_status(response, repo).await
    }
}

impl Running {
    fn is_active(&self) -> bool {
        self.state.lock().expect("download mutex poisoned").phase == ModelDownloadPhase::Downloading
    }
}

/// One file of a repository to fetch.
#[derive(Debug, Clone)]
struct Fetch {
    path: String,
    size: Option<u64>,
    sha256: Option<String>,
}

impl From<&Sibling> for Fetch {
    fn from(sibling: &Sibling) -> Self {
        Self {
            path: sibling.rfilename.clone(),
            size: sibling.lfs.as_ref().and_then(|l| l.size).or(sibling.size),
            sha256: sibling.lfs.as_ref().and_then(|l| l.sha256.clone()),
        }
    }
}

struct Job {
    store: Arc<ModelStore>,
    dir: PathBuf,
    repo: String,
    revision: String,
    folder: String,
    /// The graph, then the tokenizer.
    first: Vec<Fetch>,
    /// Every file in the repository, for the weights the graph names.
    available: Vec<Fetch>,
    state: Arc<Mutex<ModelDownload>>,
}

impl Job {
    async fn run(self) {
        let staging = staging_dir(&self.dir, &self.folder);
        match self.download_into(&staging).await {
            Ok(()) => {
                self.state.lock().expect("download mutex poisoned").phase =
                    ModelDownloadPhase::Done;
                tracing::info!(repo = %self.repo, folder = %self.folder, "models: download finished");
            }
            Err(e) => {
                tracing::warn!(repo = %self.repo, error = %e, "models: download failed");
                let _ = tokio::fs::remove_dir_all(&staging).await;
                let mut state = self.state.lock().expect("download mutex poisoned");
                state.phase = ModelDownloadPhase::Failed;
                state.error = Some(e.to_string());
            }
        }
    }

    async fn download_into(&self, staging: &Path) -> Result<(), ModelStoreError> {
        let _ = tokio::fs::remove_dir_all(staging).await;
        tokio::fs::create_dir_all(staging).await?;
        let mut fetched = Vec::new();
        for file in &self.first {
            self.fetch_file(staging, file).await?;
            fetched.push(file.path.clone());
        }
        // The graph may keep its weights in files beside it, which only it names.
        let graph = &self.first[0].path;
        let graph_path = staging.join(graph);
        let locations = tokio::task::spawn_blocking(move || external_data_locations(&graph_path))
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))??;
        let parent = Path::new(graph).parent().unwrap_or(Path::new(""));
        let mut weights = Vec::new();
        for location in locations {
            let path = repo_path(parent, &location).ok_or_else(|| {
                ModelStoreError::BadInput(format!("the graph names an unsafe file `{location}`"))
            })?;
            let file = self
                .available
                .iter()
                .find(|f| f.path == path)
                .cloned()
                .ok_or_else(|| {
                    ModelStoreError::BadInput(format!(
                        "the graph needs `{path}`, which {} doesn't have",
                        self.repo
                    ))
                })?;
            weights.push(file);
        }
        self.state
            .lock()
            .expect("download mutex poisoned")
            .bytes_total += weights.iter().filter_map(|f| f.size).sum::<u64>();
        for file in &weights {
            self.fetch_file(staging, file).await?;
            fetched.push(file.path.clone());
        }
        let provenance = serde_json::to_vec_pretty(&Provenance {
            repo: self.repo.clone(),
            revision: self.revision.clone(),
        })
        .map_err(std::io::Error::other)?;
        tokio::fs::write(staging.join(PROVENANCE_FILE), provenance).await?;
        fetched.push(PROVENANCE_FILE.to_string());

        let target = self.dir.join(&self.folder);
        for path in fetched {
            let to = target.join(&path);
            if let Some(parent) = to.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::rename(staging.join(&path), to).await?;
        }
        tokio::fs::remove_dir_all(staging).await?;
        Ok(())
    }

    async fn fetch_file(&self, staging: &Path, file: &Fetch) -> Result<(), ModelStoreError> {
        let to = staging.join(&file.path);
        if let Some(parent) = to.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let mut response = self
            .store
            .fetch(&self.repo, &self.revision, &file.path)
            .await?;
        let mut out = tokio::fs::File::create(&to).await?;
        let mut hash = Sha256::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| ModelStoreError::Unreachable(e.without_url().to_string()))?
        {
            hash.update(&chunk);
            out.write_all(&chunk).await?;
            self.state
                .lock()
                .expect("download mutex poisoned")
                .bytes_done += chunk.len() as u64;
        }
        out.flush().await?;
        if let Some(want) = &file.sha256 {
            let got = hex::encode(hash.finalize());
            if !got.eq_ignore_ascii_case(want) {
                return Err(ModelStoreError::BadInput(format!(
                    "`{}` arrived corrupted (its checksum doesn't match)",
                    file.path
                )));
            }
        }
        Ok(())
    }
}

async fn check_status(
    response: reqwest::Response,
    repo: &str,
) -> Result<reqwest::Response, ModelStoreError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let message = match status.as_u16() {
        // The Hub answers 401 for a repository that doesn't exist, too.
        401 | 403 | 404 => format!(
            "{repo} doesn't exist at that revision, or it's private or gated; only public \
             models can be downloaded"
        ),
        _ => response
            .text()
            .await
            .unwrap_or_default()
            .chars()
            .take(200)
            .collect(),
    };
    Err(ModelStoreError::Rejected {
        status: status.as_u16(),
        message,
    })
}

fn staging_dir(dir: &Path, folder: &str) -> PathBuf {
    dir.join(format!(".{folder}.partial"))
}

/// `owner/name` at commit `sha` lands in `owner--name--<sha7>`, so revisions sit
/// side by side and a model in use is never overwritten.
fn folder_for(repo: &str, sha: &str) -> String {
    let short: String = sha.chars().take(7).collect();
    format!("{}--{short}", repo.replace('/', "--"))
}

fn is_graph(path: &str) -> bool {
    // `_d256.onnx` siblings are fixed-length copies for NPUs, found on their own.
    path.ends_with(".onnx") && !path.ends_with("_d256.onnx")
}

fn check_repo(repo: &str) -> Result<(), ModelStoreError> {
    let valid_part = |part: &str| {
        !part.is_empty()
            && part.len() <= 96
            && !part.starts_with(['.', '-'])
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && !part.contains("..")
    };
    match repo.split_once('/') {
        Some((owner, name)) if valid_part(owner) && valid_part(name) => Ok(()),
        _ => Err(ModelStoreError::BadInput(
            "a repository is named like `owner/name`".to_string(),
        )),
    }
}

fn check_revision(revision: &str) -> Result<&str, ModelStoreError> {
    let revision = revision.trim();
    let revision = if revision.is_empty() {
        "main"
    } else {
        revision
    };
    if revision.len() > 128
        || revision.contains("..")
        || !revision
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
    {
        return Err(ModelStoreError::BadInput(
            "that isn't a branch, tag or commit".to_string(),
        ));
    }
    Ok(revision)
}

/// A folder name the directory can hold: one plain path component.
pub fn check_folder_name(name: &str) -> Result<(), ModelStoreError> {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None)
            if !name.starts_with('.') && !name.contains('\\') && name != PINNED_FOLDER =>
        {
            Ok(())
        }
        _ => Err(ModelStoreError::BadInput(format!("no folder `{name}`"))),
    }
}

/// `location` relative to the graph's directory `parent`, as a repository
/// path, or None when it would leave the repository.
fn repo_path(parent: &Path, location: &str) -> Option<String> {
    let mut path = parent.to_path_buf();
    for component in Path::new(location).components() {
        match component {
            Component::Normal(part) => path.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    let path = path.to_str()?.replace('\\', "/");
    (!path.is_empty()).then_some(path)
}

/// The files an ONNX graph keeps its weights in. Each such tensor carries a
/// `StringStringEntryProto { key: "location", value }`, which is a byte pattern
/// plain enough to find without parsing the protobuf: field 1 holding
/// "location", then field 2's length and value.
fn external_data_locations(graph: &Path) -> std::io::Result<BTreeSet<String>> {
    const KEY: &[u8] = b"\x0a\x08location\x12";
    /// Enough to hold a key, its length and any sane file name across a chunk
    /// boundary.
    const OVERLAP: usize = 1024;
    let mut file = std::fs::File::open(graph)?;
    let mut found = BTreeSet::new();
    let mut buffer = Vec::new();
    let mut chunk = vec![0u8; 8 << 20];
    loop {
        let read = file.read(&mut chunk)?;
        if read == 0 {
            scan(&buffer, KEY, &mut found);
            return Ok(found);
        }
        buffer.extend_from_slice(&chunk[..read]);
        scan(&buffer, KEY, &mut found);
        let keep = buffer.len().min(OVERLAP);
        buffer.drain(..buffer.len() - keep);
    }
}

fn scan(bytes: &[u8], key: &[u8], found: &mut BTreeSet<String>) {
    let mut at = 0;
    while let Some(offset) = bytes[at..].windows(key.len()).position(|w| w == key) {
        let start = at + offset + key.len();
        at = start;
        let Some(&length) = bytes.get(start) else {
            return;
        };
        // One-byte lengths only: a name of 128 bytes or more isn't a weight file.
        if length >= 0x80 {
            continue;
        }
        let Some(value) = bytes.get(start + 1..start + 1 + usize::from(length)) else {
            return;
        };
        if let Ok(name) = std::str::from_utf8(value) {
            found.insert(name.to_string());
        }
    }
}

fn scan_folders(dir: &Path) -> std::io::Result<Vec<ModelFolder>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut folders = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if name.starts_with('.') || name == PINNED_FOLDER || !entry.file_type()?.is_dir() {
            continue;
        }
        let root = entry.path();
        let mut files = Vec::new();
        walk(&root, Path::new(""), 0, &mut files)?;
        let provenance = std::fs::read(root.join(PROVENANCE_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Provenance>(&bytes).ok());
        let mut model_files: Vec<String> = files
            .iter()
            .map(|(path, _)| path.clone())
            .filter(|path| is_graph(path))
            .collect();
        model_files.sort();
        let tokenizer_file = files
            .iter()
            .map(|(path, _)| path)
            .filter(|path| path.rsplit('/').next() == Some(TOKENIZER_FILE))
            .min_by_key(|path| path.matches('/').count())
            .cloned();
        folders.push(ModelFolder {
            name,
            repo: provenance.as_ref().map(|p| p.repo.clone()),
            revision: provenance.map(|p| p.revision),
            model_files,
            tokenizer_file,
            size_bytes: files.iter().map(|(_, size)| size).sum(),
        });
    }
    folders.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(folders)
}

fn walk(
    root: &Path,
    relative: &Path,
    depth: usize,
    out: &mut Vec<(String, u64)>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(root.join(relative))? {
        let entry = entry?;
        let name = entry.file_name();
        let path = relative.join(&name);
        let kind = entry.file_type()?;
        if kind.is_dir() && depth < MAX_DEPTH {
            walk(root, &path, depth + 1, out)?;
        } else if kind.is_file()
            && let Some(path) = path.to_str()
        {
            out.push((path.replace('\\', "/"), entry.metadata()?.len()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_and_revision_names() {
        assert!(check_repo("BAAI/bge-small-en-v1.5").is_ok());
        for bad in ["bge", "a/b/c", "../x", "a/..", "a/.hidden", "a/b c", "/b"] {
            assert!(check_repo(bad).is_err(), "{bad}");
        }
        assert_eq!(check_revision("").unwrap(), "main");
        assert_eq!(check_revision("refs/pr/3").unwrap(), "refs/pr/3");
        assert!(check_revision("a/../b").is_err());
        assert!(check_revision("a b").is_err());
    }

    #[test]
    fn folder_names_are_one_plain_component() {
        assert!(check_folder_name("BAAI--bge-small-en-v1.5--5c38ec7").is_ok());
        for bad in ["", ".", "..", "a/b", ".hidden", "/abs", PINNED_FOLDER] {
            assert!(check_folder_name(bad).is_err(), "{bad}");
        }
        assert_eq!(
            folder_for(
                "BAAI/bge-small-en-v1.5",
                "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a"
            ),
            "BAAI--bge-small-en-v1.5--5c38ec7"
        );
    }

    #[test]
    fn weight_files_stay_inside_the_repository() {
        assert_eq!(
            repo_path(Path::new("onnx"), "model.onnx_data").as_deref(),
            Some("onnx/model.onnx_data")
        );
        assert_eq!(
            repo_path(Path::new(""), "./model.onnx_data").as_deref(),
            Some("model.onnx_data")
        );
        assert_eq!(repo_path(Path::new("onnx"), "../../etc/passwd"), None);
        assert_eq!(repo_path(Path::new("onnx"), "/etc/passwd"), None);
    }

    #[test]
    fn finds_external_data_locations_across_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let graph = dir.path().join("model.onnx");
        let entry = |name: &str| {
            let mut bytes = b"\x0a\x08location\x12".to_vec();
            bytes.push(name.len() as u8);
            bytes.extend_from_slice(name.as_bytes());
            bytes
        };
        let mut bytes = vec![7u8; (8 << 20) - 5];
        bytes.extend(entry("model.onnx_data")); // straddles the first chunk's end
        bytes.extend(vec![1u8; 100]);
        bytes.extend(entry("model.onnx_data"));
        bytes.extend(entry("model.onnx_data_1"));
        std::fs::write(&graph, bytes).unwrap();
        let found = external_data_locations(&graph).unwrap();
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            ["model.onnx_data", "model.onnx_data_1"]
        );
    }

    #[test]
    fn folders_list_graphs_tokenizer_and_provenance() {
        let dir = tempfile::tempdir().unwrap();
        let model = dir.path().join("BAAI--bge--abc1234");
        std::fs::create_dir_all(model.join("onnx")).unwrap();
        std::fs::write(model.join("onnx/model.onnx"), b"graph").unwrap();
        std::fs::write(model.join("onnx/model_d256.onnx"), b"npu").unwrap();
        std::fs::write(model.join("tokenizer.json"), b"{}").unwrap();
        std::fs::write(
            model.join(PROVENANCE_FILE),
            br#"{"repo":"BAAI/bge","revision":"abc1234"}"#,
        )
        .unwrap();
        std::fs::create_dir(dir.path().join(".staging.partial")).unwrap();
        std::fs::write(dir.path().join("stray.onnx"), b"").unwrap();
        let pinned = dir.path().join(PINNED_FOLDER).join("siglip2");
        std::fs::create_dir_all(&pinned).unwrap();
        std::fs::write(pinned.join("vision.onnx"), b"graph").unwrap();

        let folders = scan_folders(dir.path()).unwrap();
        assert_eq!(folders.len(), 1);
        let folder = &folders[0];
        assert_eq!(folder.name, "BAAI--bge--abc1234");
        assert_eq!(folder.repo.as_deref(), Some("BAAI/bge"));
        assert_eq!(folder.model_files, ["onnx/model.onnx"]);
        assert_eq!(folder.tokenizer_file.as_deref(), Some("tokenizer.json"));
        assert!(folder.size_bytes > 0);

        assert!(
            scan_folders(&dir.path().join("missing"))
                .unwrap()
                .is_empty()
        );
    }
}
