// SPDX-License-Identifier: AGPL-3.0-only

//! Model inference for every part of the server that runs a model: search's
//! text embeddings, Photos' vision models.
//!
//! ONNX Runtime is loaded from a shared library at runtime, and accelerator
//! packs (vendor providers built as plugins) load into it: a bundle's CPU-only
//! runtime reaches NVIDIA, AMD, Intel and Apple hardware without being
//! replaced ([`packs`]). Each kind of model is a [`Workload`] with its own
//! device setting, the CPU unless an administrator chooses otherwise; a
//! workload can need a GPU, and then never falls back to the CPU.

pub mod embed;
pub mod hardware;
pub mod packs;
mod runtime;
mod tensors;
pub mod workload;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub use hardware::{DeviceKind, Hardware, Vendor};
pub use noflex_core::tensor::{Tensor, TensorData};
pub use noflex_storage::domain::{EmbeddingPooling, InferenceDevice};
use ort::session::Session;
pub use packs::{Install, InstallPhase, Pack, PackError, PackSource, PackStore};
pub use runtime::Registration;
use runtime::{Candidate, How, Runtime};
use thiserror::Error;
pub use workload::{GIB, InUse, Needs, Workload, WorkloadError, WorkloadStatus, gigabytes};

use crate::embed::{Batch, Graph};

/// How long a model stays loaded with nothing to do. It holds over a gigabyte,
/// and a small server shouldn't pay that between a nightly scan and the next
/// search, which pays about a second to load it back.
const IDLE_UNLOAD: Duration = Duration::from_secs(15 * 60);

/// How to run models, fixed for the server's lifetime.
#[derive(Debug, Clone, Default)]
pub struct InferenceConfig {
    /// CPU threads per run; 0 uses half the physical cores, leaving the rest for
    /// whatever else the host is doing.
    pub threads: usize,
    /// The ONNX Runtime shared library. Unset looks in a release bundle's
    /// `onnxruntime/lib`, then wherever the system finds shared libraries.
    pub library: Option<PathBuf>,
    /// Accelerator packs the host provides, one folder each, as a NixOS
    /// configuration lays them out.
    pub packs_dir: Option<PathBuf>,
    /// Where an administrator's pack downloads go; `None` offers none.
    pub download_dir: Option<PathBuf>,
    /// Where providers keep what they compile for a device.
    pub cache_dir: Option<PathBuf>,
}

/// Why a model couldn't run. Messages hold no more than the model's own path.
#[derive(Debug, Clone, Error)]
pub enum InferenceError {
    #[error("ONNX Runtime is unavailable: {0}")]
    RuntimeUnavailable(String),
    #[error("could not load the model: {0}")]
    Load(String),
    #[error("no GPU could run it: {0}")]
    NoGpu(String),
    #[error("not enough memory to run it: {0}")]
    NotEnoughMemory(String),
    #[error("inference failed: {0}")]
    Run(String),
    #[error(transparent)]
    Workload(#[from] WorkloadError),
}

struct Loaded {
    session: Arc<Mutex<Session>>,
    /// Sequences must be exactly this long, one at a time.
    static_tokens: Option<usize>,
    last_used: Instant,
}

struct WorkloadState {
    workload: Workload,
    device: InferenceDevice,
    default_device: InferenceDevice,
    in_use: Option<InUse>,
    error: Option<String>,
}

/// A pack as an administrator sees it.
#[derive(Debug, Clone)]
pub struct PackStatus {
    pub pack: Pack,
    /// Where it is on this host; `None` when it isn't.
    pub source: Option<PackSource>,
    /// Its download, while one runs or after one failed.
    pub install: Option<Install>,
    /// What loading it into the runtime came to, once the runtime has loaded.
    pub registration: Option<Registration>,
    /// The host has hardware it drives, and it isn't here.
    pub recommended: bool,
}

/// Loaded models, shared by every caller. One run at a time per model: ONNX
/// Runtime already spreads a run across its threads, and a search waiting on an
/// indexing batch only waits for that one batch.
pub struct Inference {
    config: InferenceConfig,
    packs: Arc<PackStore>,
    /// In the order they were registered, which is the order they're shown.
    workloads: Mutex<Vec<WorkloadState>>,
    models: Mutex<HashMap<(String, PathBuf), Loaded>>,
    reaping: Mutex<bool>,
}

impl std::fmt::Debug for Inference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inference")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl Default for Inference {
    fn default() -> Self {
        Self::new(InferenceConfig::default())
    }
}

impl Inference {
    pub fn new(config: InferenceConfig) -> Self {
        let packs = PackStore::new(config.packs_dir.clone(), config.download_dir.clone());
        Self::with_packs(config, packs)
    }

    /// Over another pack store, as tests use.
    pub fn with_packs(config: InferenceConfig, packs: PackStore) -> Self {
        Self {
            config,
            packs: Arc::new(packs),
            workloads: Mutex::default(),
            models: Mutex::default(),
            reaping: Mutex::default(),
        }
    }

    /// Add a kind of model, running on `default` unless an administrator chooses
    /// otherwise (`None`: the CPU, or a GPU for one that needs it). Registering
    /// one again changes only its default.
    pub fn register_workload(&self, workload: Workload, default: Option<InferenceDevice>) {
        let default = default
            .filter(|device| workload.needs.allows(*device))
            .unwrap_or_else(|| workload.needs.default_device());
        let mut workloads = self.workloads.lock().expect("inference mutex poisoned");
        match workloads.iter_mut().find(|w| w.workload.id == workload.id) {
            Some(state) => {
                if state.device == state.default_device {
                    state.device = default;
                }
                state.default_device = default;
                state.workload = workload;
            }
            None => workloads.push(WorkloadState {
                workload,
                device: default,
                default_device: default,
                in_use: None,
                error: None,
            }),
        }
    }

    /// Add `workload` on its own default if nothing registered it yet, as a
    /// caller does before its first run.
    pub fn ensure_workload(&self, workload: Workload) {
        let mut workloads = self.workloads.lock().expect("inference mutex poisoned");
        if !workloads.iter().any(|w| w.workload.id == workload.id) {
            let default = workload.needs.default_device();
            workloads.push(WorkloadState {
                workload,
                device: default,
                default_device: default,
                in_use: None,
                error: None,
            });
        }
    }

    pub fn workloads(&self) -> Vec<WorkloadStatus> {
        self.workloads
            .lock()
            .expect("inference mutex poisoned")
            .iter()
            .map(WorkloadState::status)
            .collect()
    }

    pub fn workload(&self, id: &str) -> Option<WorkloadStatus> {
        self.workloads
            .lock()
            .expect("inference mutex poisoned")
            .iter()
            .find(|w| w.workload.id == id)
            .map(WorkloadState::status)
    }

    /// Run `id`'s models on `device` from now on, or on its default for `None`.
    /// Its models loaded elsewhere are dropped, so the next run loads them again
    /// there; a run in progress finishes where it is.
    ///
    /// # Errors
    /// An unknown workload, or a device it can't use.
    pub fn set_device(
        &self,
        id: &str,
        device: Option<InferenceDevice>,
    ) -> Result<WorkloadStatus, WorkloadError> {
        let mut workloads = self.workloads.lock().expect("inference mutex poisoned");
        let state = workloads
            .iter_mut()
            .find(|w| w.workload.id == id)
            .ok_or_else(|| WorkloadError::Unknown(id.to_string()))?;
        let device = device.unwrap_or(state.default_device);
        if !state.workload.needs.allows(device) {
            return Err(WorkloadError::NeedsGpu(state.workload.label));
        }
        let changed = std::mem::replace(&mut state.device, device) != device;
        if changed {
            state.in_use = None;
            state.error = None;
        }
        let status = state.status();
        // Sessions lock before workloads wherever both are held.
        drop(workloads);
        if changed {
            self.drop_sessions(|workload| workload == id);
            tracing::info!(workload = id, ?device, "inference: device changed");
        }
        Ok(status)
    }

    /// The device `id` is set to; the CPU for one never registered.
    pub fn device(&self, id: &str) -> InferenceDevice {
        self.workload(id).map_or(InferenceDevice::Cpu, |w| w.device)
    }

    /// One vector per token sequence, in order, from the embedding model at
    /// `model`: an ONNX graph taking `input_ids`, `attention_mask` and perhaps
    /// `token_type_ids`, read out by `pooling`. Vectors aren't normalized. Loads
    /// the model on first use, where `workload` is set to run and on hardware
    /// that meets `needs` as well as the workload's own. Must be called within a
    /// tokio runtime; the work happens on a blocking thread.
    ///
    /// # Errors
    /// [`InferenceError`] when the runtime or model can't load or a run fails. A
    /// later call tries again.
    pub async fn embed_tokens(
        self: &Arc<Self>,
        workload: &str,
        needs: Needs,
        model: &Path,
        tokens: Vec<Vec<u32>>,
        pooling: EmbeddingPooling,
    ) -> Result<Vec<Vec<f32>>, InferenceError> {
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let this = Arc::clone(self);
        let model = model.to_path_buf();
        let workload = workload.to_string();
        tokio::task::spawn_blocking(move || {
            let (session, static_tokens) = this.session(&workload, needs, &model)?;
            let mut session = session.lock().expect("inference mutex poisoned");
            let graph = Graph::of(&session);
            let readout = graph.readout(pooling)?;
            match static_tokens {
                Some(length) => tokens
                    .iter()
                    .map(|sequence| {
                        let batch = Batch::new(std::slice::from_ref(sequence), Some(length));
                        Ok(embed::run(&mut session, &graph, &readout, &batch)?.remove(0))
                    })
                    .collect(),
                None => embed::run(&mut session, &graph, &readout, &Batch::new(&tokens, None)),
            }
        })
        .await
        .map_err(|e| InferenceError::Run(e.to_string()))?
        .inspect(|_| self.schedule_unload())
    }

    /// Run the ONNX graph at `model` on named `inputs`, returning every output
    /// the graph has, by name. For models whose pre- and post-processing the
    /// caller owns; [`Self::embed_tokens`] is the text path. Loads the model on
    /// first use, where `workload` is set to run and on hardware that meets
    /// `needs` as well as the workload's own, and unloads it when idle like any
    /// other. Must be called within a tokio runtime; the work happens on a
    /// blocking thread.
    ///
    /// # Errors
    /// [`InferenceError`] when the runtime or model can't load, an input
    /// doesn't fit the graph, or an output isn't `f32`. A later call tries
    /// again.
    pub async fn run(
        self: &Arc<Self>,
        workload: &str,
        needs: Needs,
        model: &Path,
        inputs: Vec<(String, Tensor)>,
    ) -> Result<HashMap<String, Tensor>, InferenceError> {
        let this = Arc::clone(self);
        let model = model.to_path_buf();
        let workload = workload.to_string();
        tokio::task::spawn_blocking(move || {
            let (session, _) = this.session(&workload, needs, &model)?;
            let mut session = session.lock().expect("inference mutex poisoned");
            tensors::run(&mut session, &inputs)
        })
        .await
        .map_err(|e| InferenceError::Run(e.to_string()))?
        .inspect(|_| self.schedule_unload())
    }

    fn runtime(&self) -> Result<&'static Runtime, InferenceError> {
        runtime::runtime(self.config.library.as_deref(), &self.packs)
    }

    fn session(
        &self,
        workload: &str,
        needs: Needs,
        model: &Path,
    ) -> Result<(Arc<Mutex<Session>>, Option<usize>), InferenceError> {
        let runtime = self.runtime()?;
        let key = (workload.to_string(), model.to_path_buf());
        let mut models = self.models.lock().expect("inference mutex poisoned");
        if let Some(loaded) = models.get_mut(&key) {
            loaded.last_used = Instant::now();
            return Ok((Arc::clone(&loaded.session), loaded.static_tokens));
        }
        let status = self
            .workload(workload)
            .ok_or_else(|| WorkloadError::Unknown(workload.to_string()))?;
        let started = Instant::now();
        let loaded = self.load_session(runtime, model, &status, status.workload.needs.and(needs));
        let mut workloads = self.workloads.lock().expect("inference mutex poisoned");
        let state = workloads.iter_mut().find(|w| w.workload.id == workload);
        let (session, in_use, static_tokens) = match loaded {
            Ok(loaded) => loaded,
            Err(e) => {
                if let Some(state) = state {
                    state.error = Some(e.to_string());
                }
                return Err(e);
            }
        };
        tracing::info!(
            workload,
            model = %model.display(),
            on = %in_use,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "inference: model loaded"
        );
        if let Some(state) = state {
            state.in_use = Some(in_use);
            state.error = None;
        }
        drop(workloads);
        let session = Arc::new(Mutex::new(session));
        models.insert(
            key,
            Loaded {
                session: Arc::clone(&session),
                static_tokens,
                last_used: Instant::now(),
            },
        );
        Ok((session, static_tokens))
    }

    /// ort falls back to the CPU quietly unless told otherwise, and then nobody
    /// knows the accelerator they configured isn't in use. So each provider is
    /// tried on its own, and the CPU comes last, on purpose, with a warning;
    /// never for a workload that needs a GPU.
    fn load_session(
        &self,
        runtime: &'static Runtime,
        model: &Path,
        status: &WorkloadStatus,
        needs: Needs,
    ) -> Result<(Session, InUse, Option<usize>), InferenceError> {
        let gpu_only = needs.gpu_only;
        if gpu_only && !needs.allows(status.device) {
            return Err(InferenceError::NoGpu(format!(
                "{} is set to run on the {:?}",
                status.workload.label, status.device
            )));
        }
        let mut failures = Vec::new();
        let candidates = runtime.candidates(
            &self.packs,
            status.device,
            gpu_only,
            self.config.cache_dir.as_deref(),
        );
        for candidate in candidates {
            let Candidate {
                backend,
                hardware,
                how,
                static_tokens,
                pool,
            } = candidate;
            let free = pool.free();
            if !needs.fits(free) {
                let on = hardware.as_deref().unwrap_or(&backend);
                let free = free.map_or_else(String::new, gigabytes);
                tracing::info!(provider = %backend, on, free, "inference: not enough memory free");
                failures.push(format!(
                    "{on} has {free} free, {} needed",
                    gigabytes(needs.min_memory)
                ));
                continue;
            }
            let path = match static_tokens {
                Some(_) => static_graph(model),
                None => model.to_path_buf(),
            };
            match session_on(runtime, &path, &self.config, Some(how)) {
                Ok(session) => {
                    let in_use = InUse {
                        backend,
                        hardware,
                        fell_back: false,
                    };
                    return Ok((session, in_use, static_tokens));
                }
                Err(e) => {
                    tracing::info!(provider = %backend, error = %e, "inference: provider unavailable");
                    failures.push(format!("{backend}: {e}"));
                }
            }
        }
        if gpu_only {
            let reasons = if failures.is_empty() {
                "no GPU provider is installed".to_string()
            } else {
                failures.join("; ")
            };
            return Err(InferenceError::NoGpu(reasons));
        }
        let available = hardware::system_available();
        if !needs.fits(Some(available)) {
            failures.push(format!(
                "the CPU has {} of memory free, {} needed",
                gigabytes(available),
                gigabytes(needs.min_memory)
            ));
            return Err(InferenceError::NotEnoughMemory(failures.join("; ")));
        }
        let fell_back = status.device != InferenceDevice::Cpu;
        if fell_back {
            tracing::warn!(
                workload = status.workload.id,
                requested = ?status.device,
                "inference: no accelerator available; running on the CPU"
            );
        }
        let session = session_on(runtime, model, &self.config, None)?;
        let in_use = InUse {
            backend: "CPU".to_string(),
            hardware: None,
            fell_back,
        };
        Ok((session, in_use, None))
    }

    fn drop_sessions(&self, which: impl Fn(&str) -> bool) {
        self.models
            .lock()
            .expect("inference mutex poisoned")
            .retain(|(workload, _), _| !which(workload));
    }

    /// Forget where every workload loaded, after the providers on offer
    /// changed: the next run of each picks again.
    fn reload_all(&self) {
        self.drop_sessions(|_| true);
        for state in self
            .workloads
            .lock()
            .expect("inference mutex poisoned")
            .iter_mut()
        {
            state.in_use = None;
            state.error = None;
        }
    }

    /// Unload now every model unused for `idle_for`, without waiting for the
    /// reaper, as when host memory runs short. A batch running keeps its
    /// session until it ends. Returns how many were unloaded.
    pub fn unload_idle(&self, idle_for: Duration) -> usize {
        let mut models = self.models.lock().expect("inference mutex poisoned");
        let before = models.len();
        models.retain(|_, loaded| loaded.last_used.elapsed() < idle_for);
        before - models.len()
    }

    /// Starts the task that unloads idle models, if it isn't running. It ends when
    /// none are left, so a server that never runs a model never has one.
    fn schedule_unload(self: &Arc<Self>) {
        let mut reaping = self.reaping.lock().expect("inference mutex poisoned");
        if std::mem::replace(&mut *reaping, true) {
            return;
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(IDLE_UNLOAD / 4).await;
                let mut models = this.models.lock().expect("inference mutex poisoned");
                models.retain(|_, loaded| loaded.last_used.elapsed() < IDLE_UNLOAD);
                if models.is_empty() {
                    tracing::debug!("inference: idle models unloaded");
                    *this.reaping.lock().expect("inference mutex poisoned") = false;
                    return;
                }
            }
        });
    }

    /// The ONNX Runtime library in use, loading it (and every pack) if nothing
    /// has yet.
    ///
    /// # Errors
    /// When the runtime can't load.
    pub async fn runtime_library(self: &Arc<Self>) -> Result<PathBuf, InferenceError> {
        let this = Arc::clone(self);
        tokio::task::spawn_blocking(move || this.runtime().map(|r| r.library.clone()))
            .await
            .map_err(|e| InferenceError::Run(e.to_string()))?
    }

    /// The host's GPUs and NPUs, with what can drive each now. Loads the
    /// runtime if nothing has yet.
    ///
    /// # Errors
    /// When the runtime can't load.
    pub async fn hardware(self: &Arc<Self>) -> Result<Vec<Hardware>, InferenceError> {
        let this = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let runtime = this.runtime()?;
            Ok(runtime.hardware(&this.packs))
        })
        .await
        .map_err(|e| InferenceError::Run(e.to_string()))?
    }

    /// Every pack pinned for this platform, and where each stands.
    pub fn packs(&self) -> Vec<PackStatus> {
        let scanned = hardware::scan();
        let runtime = runtime::loaded();
        self.packs
            .catalog()
            .iter()
            .map(|pack| {
                let source = self.packs.locate(pack).map(|(_, source)| source);
                let drives = scanned
                    .iter()
                    .any(|h| pack.vendors.contains(&h.vendor) && pack.kinds.contains(&h.kind));
                PackStatus {
                    pack: pack.clone(),
                    source,
                    install: self.packs.install(&pack.id),
                    registration: source
                        .and(runtime)
                        .and_then(|runtime| runtime.registration(&pack.id)),
                    // WebGPU drives anything, so it's never what to get for a
                    // vendor's hardware.
                    recommended: source.is_none() && drives && pack.vendors.len() == 1,
                }
            })
            .collect()
    }

    /// Whether packs can be downloaded: there's somewhere to put them.
    pub fn packs_downloadable(&self) -> bool {
        self.config.download_dir.is_some()
    }

    pub fn pack(&self, id: &str) -> Option<PackStatus> {
        self.packs().into_iter().find(|p| p.pack.id == id)
    }

    /// Start downloading pack `id`. Once it's in place it loads into the
    /// runtime, and every workload picks its provider again on its next run.
    ///
    /// # Errors
    /// An unknown pack, no data directory, or one already downloading.
    pub fn install_pack(self: &Arc<Self>, id: &str) -> Result<Install, PackError> {
        let this = Arc::clone(self);
        let pack_id = id.to_string();
        self.packs.start_install(id, move || {
            this.load_pack(&pack_id);
        })
    }

    fn load_pack(&self, id: &str) {
        let Some(runtime) = runtime::loaded() else {
            // It loads with the rest when the runtime does.
            return;
        };
        let Ok(pack) = self.packs.pack(id) else {
            return;
        };
        if let Some((dir, _)) = self.packs.locate(pack) {
            let registration = runtime.register(pack, &dir);
            tracing::info!(
                pack = id,
                ?registration,
                "inference: accelerator pack loaded"
            );
            self.reload_all();
        }
    }

    /// Stop downloading pack `id`. Whether a download was running.
    pub async fn cancel_pack_install(&self, id: &str) -> bool {
        self.packs.cancel_install(id).await
    }

    /// Delete downloaded pack `id`. Its library stays loaded until the server
    /// restarts, but nothing runs on it from now on.
    ///
    /// # Errors
    /// A pack that isn't a download, or is downloading.
    pub async fn remove_pack(&self, id: &str) -> Result<(), PackError> {
        self.packs.remove(id).await?;
        if let Some(runtime) = runtime::loaded() {
            runtime.mark_removed(id);
        }
        self.reload_all();
        Ok(())
    }
}

impl WorkloadState {
    fn status(&self) -> WorkloadStatus {
        WorkloadStatus {
            workload: self.workload,
            device: self.device,
            default_device: self.default_device,
            in_use: self.in_use.clone(),
            error: self.error.clone(),
        }
    }
}

/// The fixed-shape sibling NPUs need, `model_text.onnx` → `model_text_d256.onnx`,
/// if the model ships one.
fn static_graph(model: &Path) -> PathBuf {
    let sibling = model.file_stem().map(|stem| {
        let mut name = stem.to_os_string();
        name.push(format!("_d{}.onnx", runtime::STATIC_TOKENS));
        model.with_file_name(name)
    });
    sibling
        .filter(|path| path.is_file())
        .unwrap_or_else(|| model.to_path_buf())
}

fn session_on(
    runtime: &Runtime,
    model: &Path,
    config: &InferenceConfig,
    how: Option<How>,
) -> Result<Session, InferenceError> {
    let load = |e: ort::Error| InferenceError::Load(e.to_string());
    let threads = if config.threads == 0 {
        default_threads()
    } else {
        config.threads
    };
    let mut builder = Session::builder(&runtime.env)
        .map_err(load)?
        .with_intra_threads(threads)
        .map_err(|e| load(e.into()))?
        // Workers otherwise spin between runs, stealing cycles from everyone else
        // to save this rarely-busy pool a few microseconds.
        .with_config_entry("session.intra_op.allow_spinning", "0")
        .map_err(|e| load(e.into()))?
        // Without this, the weights of a quantized graph are dequantized again on
        // every run: measured on EmbeddingGemma 2's int8 export, a query takes 227ms
        // with it unset and 29ms set, and memory falls by 800MB.
        .with_config_entry("session.disable_quant_qdq", "1")
        .map_err(|e| load(e.into()))?;
    match how {
        Some(How::Builtin(provider)) => {
            builder = builder
                .with_execution_providers([provider.error_on_failure()])
                .map_err(|e| load(e.into()))?;
        }
        Some(How::Plugin(device, options)) => {
            builder = builder
                .with_devices([device], Some(&options))
                .map_err(|e| load(e.into()))?;
        }
        None => {}
    }
    builder.commit_from_file(model).map_err(load)
}

fn default_threads() -> usize {
    sysinfo::System::physical_core_count()
        .map_or(1, |cores| cores / 2)
        .max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: Workload = Workload {
        id: "search",
        label: "Search",
        description: "Text embeddings",
        needs: Needs::ANY,
    };
    const FACES: Workload = Workload {
        id: "photos.faces",
        label: "Faces",
        description: "Face recognition",
        needs: Needs::GPU,
    };

    #[test]
    fn workloads_start_on_their_default_and_refuse_what_they_cant_use() {
        let inference = Inference::default();
        inference.register_workload(SEARCH, None);
        inference.register_workload(FACES, Some(InferenceDevice::Cpu));
        assert_eq!(inference.device("search"), InferenceDevice::Cpu);
        // A GPU-only workload ignores a CPU default.
        assert_eq!(inference.device("photos.faces"), InferenceDevice::Gpu);
        assert_eq!(
            inference
                .set_device("photos.faces", Some(InferenceDevice::Cpu))
                .unwrap_err(),
            WorkloadError::NeedsGpu("Faces")
        );
        assert!(inference.set_device("nope", None).is_err());

        let status = inference
            .set_device("search", Some(InferenceDevice::Gpu))
            .unwrap();
        assert_eq!(status.device, InferenceDevice::Gpu);
        assert_eq!(status.default_device, InferenceDevice::Cpu);
        // Back to the default.
        assert_eq!(
            inference.set_device("search", None).unwrap().device,
            InferenceDevice::Cpu
        );
        let order: Vec<_> = inference
            .workloads()
            .iter()
            .map(|w| w.workload.id)
            .collect();
        assert_eq!(order, ["search", "photos.faces"]);
    }

    #[test]
    fn a_new_default_moves_only_a_workload_left_on_its_old_one() {
        let inference = Inference::default();
        inference.register_workload(SEARCH, None);
        inference.register_workload(SEARCH, Some(InferenceDevice::Auto));
        assert_eq!(inference.device("search"), InferenceDevice::Auto);
        inference
            .set_device("search", Some(InferenceDevice::Npu))
            .unwrap();
        inference.register_workload(SEARCH, Some(InferenceDevice::Gpu));
        assert_eq!(inference.device("search"), InferenceDevice::Npu);
    }

    #[test]
    fn static_graph_is_used_only_when_the_model_ships_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let model = dir.path().join("model_text.onnx");
        assert_eq!(static_graph(&model), model);
        let sibling = dir.path().join("model_text_d256.onnx");
        std::fs::write(&sibling, b"").expect("sibling");
        assert_eq!(static_graph(&model), sibling);
    }
}
