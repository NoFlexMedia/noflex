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
mod onnx;
pub mod packs;
mod runtime;
mod tensors;
pub mod workload;

use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub use hardware::{DeviceKind, Hardware, Vendor};
pub use noflex_core::tensor::{Tensor, TensorData, TensorScalar};
pub use noflex_storage::domain::{EmbeddingPooling, InferenceDevice};
use ort::session::{RunOptions, Session};
pub use packs::{Install, InstallPhase, Pack, PackError, PackSource, PackStore};
pub use runtime::Registration;
use runtime::{Candidate, How, Runtime};
use sha2::{Digest, Sha256};
pub use tensors::{MAX_NAMED_RANK, MAX_NAMED_TENSORS};
use thiserror::Error;
use tokio::{
    sync::{Notify, OwnedSemaphorePermit, Semaphore},
    task::AbortHandle,
};
pub use workload::{GIB, InUse, Needs, Workload, WorkloadError, WorkloadStatus, gigabytes};

use crate::embed::{Batch, Graph};

/// How long a model stays loaded with nothing to do, unless its workload is
/// kept loaded ([`Inference::keep_loaded`]). One can hold over a gigabyte, on a
/// GPU too: search's takes 1.7 GB of an RTX 4090 host's RAM besides the VRAM.
pub const IDLE_UNLOAD: Duration = Duration::from_secs(15 * 60);
const MAX_PINNED_MODEL_BYTES: u64 = 512 * 1024 * 1024;
/// Plugins' named runs at once, server-wide.
const NATIVE_SLOTS: usize = 2;
const NAMED_CACHE: usize = 4;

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
    #[error("{0}")]
    InvalidTensors(&'static str),
    #[error("selected outputs exceed the tensor limits")]
    OutputLimit,
    #[error("native inference is busy")]
    Busy,
    #[error("named inference cancelled or past its deadline")]
    Cancelled,
    #[error(transparent)]
    Workload(#[from] WorkloadError),
}

struct Loaded {
    session: Arc<Mutex<Session>>,
    /// Sequences must be exactly this long, one at a time.
    static_tokens: Option<usize>,
    last_used: Instant,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum SessionSource {
    Trusted,
    /// Keyed by content and needs, not by the plugin that asked, so plugins
    /// approved for the same graph share one session.
    Pinned {
        sha256: [u8; 32],
        gpu_only: bool,
        min_memory: u64,
    },
}

type SessionKey = (String, PathBuf, SessionSource);

/// An operator grant. The host alone resolves the asset behind `name` and
/// supplies its approved digest.
pub struct NamedModel {
    pub name: String,
    pub sha256: [u8; 32],
    pub workload: Workload,
    pub needs: Needs,
}

impl NamedModel {
    fn source(&self) -> SessionSource {
        SessionSource::Pinned {
            sha256: self.sha256,
            gpu_only: self.needs.gpu_only,
            min_memory: self.needs.min_memory,
        }
    }
}

/// A dense tensor in a named graph's public signature.
pub struct TensorInfo {
    pub name: String,
    pub scalar: TensorScalar,
    /// `None` denotes a dynamic axis.
    pub shape: Vec<Option<u32>>,
}

/// Required graph inputs and outputs with representable types and ranks.
pub struct ModelSignature {
    pub inputs: Vec<TensorInfo>,
    pub outputs: Vec<TensorInfo>,
}

/// A slot for a named inference request, including model resolution.
pub struct NamedRun {
    inference: Arc<Inference>,
    permit: OwnedSemaphorePermit,
}

impl NamedRun {
    /// Run a locally resolved, digest-approved graph. Selected output shapes
    /// must be concrete or determined by input axes. This bounds output
    /// buffers, not native load, intermediate, or provider allocations.
    ///
    /// Dropping the future or passing `deadline` requests run termination;
    /// a non-interruptible kernel or session load keeps its slot until exit.
    pub async fn run(
        self,
        model: NamedModel,
        path: PathBuf,
        inputs: Vec<(String, Tensor)>,
        outputs: Vec<String>,
        deadline: Instant,
    ) -> Result<Vec<(String, Tensor)>, InferenceError> {
        tensors::validate(&inputs, &outputs)?;
        self.with_slot(deadline, move |inference, control| {
            let session = inference.named_session(&model, &path, control)?;
            let mut session = session.lock().expect("inference mutex poisoned");
            let options = control.start()?;
            tensors::run_selected(&mut session, inputs, outputs, &options)
        })
        .await
    }

    /// Warm the cache and return the native signature of an approved asset.
    pub async fn load(
        self,
        model: NamedModel,
        path: PathBuf,
        deadline: Instant,
    ) -> Result<ModelSignature, InferenceError> {
        self.with_slot(deadline, move |inference, control| {
            let session = inference.named_session(&model, &path, control)?;
            let session = session.lock().expect("inference mutex poisoned");
            control.check()?;
            tensors::signature(&session)
        })
        .await
    }

    /// Evict the cached session of an approved graph, shared by every plugin
    /// approved for it, without touching the asset on disk. A session in use
    /// returns [`InferenceError::Busy`].
    pub async fn unload(
        self,
        model: NamedModel,
        deadline: Instant,
    ) -> Result<bool, InferenceError> {
        self.with_slot(deadline, move |inference, control| {
            inference.unload_named(&model, control)
        })
        .await
    }

    async fn with_slot<T: Send + 'static>(
        self,
        deadline: Instant,
        work: impl FnOnce(&Arc<Inference>, &RunControl) -> Result<T, InferenceError> + Send + 'static,
    ) -> Result<T, InferenceError> {
        with_native_slot(
            self.inference,
            Some(self.permit),
            Some(deadline),
            || true,
            work,
        )
        .await
    }
}

async fn with_native_slot<T: Send + 'static>(
    inference: Arc<Inference>,
    permit: Option<OwnedSemaphorePermit>,
    deadline: Option<Instant>,
    is_live: impl Fn() -> bool + Send + Sync + 'static,
    work: impl FnOnce(&Arc<Inference>, &RunControl) -> Result<T, InferenceError> + Send + 'static,
) -> Result<T, InferenceError> {
    let control = Arc::new(RunControl {
        deadline,
        is_live: Box::new(is_live),
        state: Mutex::new(RunState::Waiting),
    });
    let worker = Arc::clone(&control);
    let task = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        worker.check()?;
        let result = work(&inference, &worker);
        worker.check()?;
        result
    });
    let _stop = StopRun {
        task: task.abort_handle(),
        control,
    };
    let result = match deadline {
        Some(deadline) => tokio::time::timeout_at(deadline.into(), task)
            .await
            .map_err(|_| InferenceError::Cancelled)?,
        None => task.await,
    };
    result.map_err(|e| InferenceError::Run(e.to_string()))?
}

struct RunControl {
    deadline: Option<Instant>,
    is_live: Box<dyn Fn() -> bool + Send + Sync>,
    state: Mutex<RunState>,
}

enum RunState {
    Waiting,
    Running(Arc<RunOptions>),
    Cancelled,
}

impl RunControl {
    fn check(&self) -> Result<(), InferenceError> {
        if self.expired_or_revoked()
            || matches!(
                *self.state.lock().expect("inference mutex poisoned"),
                RunState::Cancelled
            )
        {
            return Err(InferenceError::Cancelled);
        }
        Ok(())
    }

    fn start(&self) -> Result<Arc<RunOptions>, InferenceError> {
        let mut state = self.state.lock().expect("inference mutex poisoned");
        if self.expired_or_revoked() || matches!(*state, RunState::Cancelled) {
            return Err(InferenceError::Cancelled);
        }
        let options = Arc::new(RunOptions::new().map_err(tensors::ort_error)?);
        *state = RunState::Running(Arc::clone(&options));
        Ok(options)
    }

    fn expired_or_revoked(&self) -> bool {
        self.deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
            || !(self.is_live)()
    }

    fn cancel(&self) {
        let mut state = self.state.lock().expect("inference mutex poisoned");
        if let RunState::Running(options) = std::mem::replace(&mut *state, RunState::Cancelled) {
            let _ = options.terminate();
        }
    }
}

struct StopRun {
    task: AbortHandle,
    control: Arc<RunControl>,
}

impl Drop for StopRun {
    fn drop(&mut self) {
        if !self.task.is_finished() {
            self.control.cancel();
            self.task.abort();
        }
    }
}

struct WorkloadState {
    workload: Workload,
    device: InferenceDevice,
    default_device: InferenceDevice,
    /// See [`Inference::keep_loaded`].
    kept: bool,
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
    models: Mutex<HashMap<SessionKey, Loaded>>,
    reaping: Mutex<bool>,
    kept_dropped: Arc<Notify>,
    native_slots: Arc<Semaphore>,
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
            kept_dropped: Arc::default(),
            native_slots: Arc::new(Semaphore::new(NATIVE_SLOTS)),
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
                kept: false,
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
                kept: false,
                in_use: None,
                error: None,
            });
        }
    }

    /// Keep the model workload `id` last ran loaded however long it idles, for
    /// one people wait on: an Arc A380 takes around ten seconds to load search's.
    /// With `false`, it unloads when idle like any other. Only
    /// [`Self::unload_idle`] still unloads one that's kept. Must be called within
    /// a tokio runtime. Does nothing for an unknown workload.
    pub fn keep_loaded(self: &Arc<Self>, id: &str, keep: bool) {
        let released = {
            let mut workloads = self.workloads.lock().expect("inference mutex poisoned");
            let Some(state) = workloads.iter_mut().find(|w| w.workload.id == id) else {
                return;
            };
            std::mem::replace(&mut state.kept, keep) && !keep
        };
        if released {
            self.schedule_unload();
        }
    }

    /// Signalled when a kept workload's models were dropped to load again
    /// elsewhere: its device, model or the providers on offer changed. Never by
    /// [`Self::unload_idle`], as the host wants that memory for something else.
    pub fn kept_dropped(&self) -> Arc<Notify> {
        Arc::clone(&self.kept_dropped)
    }

    /// Whether any of workload `id`'s models is loaded.
    pub fn is_loaded(&self, id: &str) -> bool {
        self.models
            .lock()
            .expect("inference mutex poisoned")
            .keys()
            .any(|(workload, ..)| workload == id)
    }

    /// Drop workload `id`'s models, as when another replaces them. The next run
    /// loads what it needs; a run in progress finishes on what it has.
    pub fn drop_loaded(&self, id: &str) {
        self.drop_sessions(|workload| workload == id);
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
    /// that meets `needs` as well as the workload's own, at the precision it was
    /// exported in ([`Needs::full_precision`]). Must be called within a
    /// tokio runtime; waits for a native slot before starting a blocking worker.
    /// Dropping the waiter requests termination if a run is in progress.
    ///
    /// # Errors
    /// [`InferenceError`] when the padded batch exceeds its budget, the
    /// runtime or model can't load, or a run fails.
    pub async fn embed_tokens(
        self: &Arc<Self>,
        workload: &str,
        needs: Needs,
        model: &Path,
        tokens: Vec<Vec<u32>>,
        pooling: EmbeddingPooling,
    ) -> Result<Vec<Vec<f32>>, InferenceError> {
        self.embed_tokens_if(workload, needs, model, tokens, pooling, || true)
            .await
    }

    /// Like [`Self::embed_tokens`], but rechecks the caller's authority after
    /// waiting for a slot or session. `is_live` must not block or call back
    /// into inference. A revoked caller gets [`InferenceError::Cancelled`].
    pub async fn embed_tokens_if(
        self: &Arc<Self>,
        workload: &str,
        needs: Needs,
        model: &Path,
        tokens: Vec<Vec<u32>>,
        pooling: EmbeddingPooling,
        is_live: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<Vec<Vec<f32>>, InferenceError> {
        if !is_live() {
            return Err(InferenceError::Cancelled);
        }
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        Batch::validate(&tokens)?;
        // Text models' activations overflow f16: at OpenVINO's default on an
        // Arc A380, EmbeddingGemma embeds every short text as all zeros.
        let needs = Needs {
            full_precision: true,
            ..needs
        };
        let model = model.to_path_buf();
        let workload = workload.to_string();
        // Search and the embedding sweep bound their own batches; only
        // plugins' named runs share the native slots.
        with_native_slot(
            Arc::clone(self),
            None,
            None,
            is_live,
            move |this, control| {
                let (session, static_tokens) = this.session(
                    &workload,
                    needs,
                    &model,
                    SessionSource::Trusted,
                    Some(control),
                )?;
                this.schedule_unload();
                let mut session = session.lock().expect("inference mutex poisoned");
                let options = control.start()?;
                let graph = Graph::of(&session);
                let readout = graph.readout(pooling)?;
                match static_tokens {
                    Some(length) => tokens
                        .iter()
                        .map(|sequence| {
                            control.check()?;
                            let batch = Batch::new(std::slice::from_ref(sequence), Some(length))?;
                            Ok(
                                embed::run(&mut session, &graph, &readout, &batch, &options)?
                                    .remove(0),
                            )
                        })
                        .collect(),
                    None => {
                        let batch = Batch::new(&tokens, None)?;
                        embed::run(&mut session, &graph, &readout, &batch, &options)
                    }
                }
            },
        )
        .await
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
            let (session, _) =
                this.session(&workload, needs, &model, SessionSource::Trusted, None)?;
            let mut session = session.lock().expect("inference mutex poisoned");
            tensors::run(&mut session, inputs)
        })
        .await
        .map_err(|e| InferenceError::Run(e.to_string()))?
        .inspect(|_| self.schedule_unload())
    }

    /// Reserve a native slot before resolving a model for a named run.
    /// Fails with [`InferenceError::Busy`] rather than queuing guest buffers.
    pub fn admit_named_run(self: &Arc<Self>) -> Result<NamedRun, InferenceError> {
        let permit = Arc::clone(&self.native_slots)
            .try_acquire_owned()
            .map_err(|_| InferenceError::Busy)?;
        Ok(NamedRun {
            inference: Arc::clone(self),
            permit,
        })
    }

    fn named_session(
        self: &Arc<Self>,
        model: &NamedModel,
        path: &Path,
        control: &RunControl,
    ) -> Result<Arc<Mutex<Session>>, InferenceError> {
        self.ensure_workload(model.workload);
        let (session, _) = self.session(
            model.workload.id,
            model.needs,
            path,
            model.source(),
            Some(control),
        )?;
        self.schedule_unload();
        Ok(session)
    }

    fn unload_named(
        &self,
        model: &NamedModel,
        control: &RunControl,
    ) -> Result<bool, InferenceError> {
        let mut models = self.models.lock().expect("inference mutex poisoned");
        control.check()?;
        let source = model.source();
        let matches = |(workload, _, candidate): &SessionKey| {
            workload == model.workload.id && *candidate == source
        };
        if models
            .iter()
            .any(|(key, loaded)| matches(key) && Arc::strong_count(&loaded.session) != 1)
        {
            return Err(InferenceError::Busy);
        }
        let before = models.len();
        models.retain(|key, _| !matches(key));
        Ok(models.len() != before)
    }

    fn runtime(&self) -> Result<&'static Runtime, InferenceError> {
        runtime::runtime(self.config.library.as_deref(), &self.packs)
    }

    fn session(
        &self,
        workload: &str,
        needs: Needs,
        model: &Path,
        source: SessionSource,
        control: Option<&RunControl>,
    ) -> Result<(Arc<Mutex<Session>>, Option<usize>), InferenceError> {
        let runtime = self.runtime()?;
        let key = (workload.to_string(), model.to_path_buf(), source);
        let mut models = self.models.lock().expect("inference mutex poisoned");
        if let Some(control) = control {
            control.check()?;
        }
        if let Some(loaded) = models.get_mut(&key) {
            loaded.last_used = Instant::now();
            return Ok((Arc::clone(&loaded.session), loaded.static_tokens));
        }
        let status = self
            .workload(workload)
            .ok_or_else(|| WorkloadError::Unknown(workload.to_string()))?;
        let started = Instant::now();
        let loaded = (|| {
            let bytes = match &key.2 {
                SessionSource::Trusted => None,
                SessionSource::Pinned { sha256, .. } => {
                    let bytes = read_pinned_graph(model, sha256)?;
                    if let Some(control) = control {
                        control.check()?;
                    }
                    make_named_cache_room(&mut models)?;
                    Some(bytes)
                }
            };
            self.load_session(
                runtime,
                model,
                bytes.as_deref(),
                &status,
                status.workload.needs.and(needs),
                control,
            )
        })();
        let mut workloads = self.workloads.lock().expect("inference mutex poisoned");
        let state = workloads.iter_mut().find(|w| w.workload.id == workload);
        let (session, in_use, static_tokens) = match loaded {
            Ok(loaded) => loaded,
            Err(e) => {
                if let Some(state) = state
                    && !matches!(e, InferenceError::Cancelled | InferenceError::Busy)
                {
                    state.error = Some(e.to_string());
                }
                return Err(e);
            }
        };
        if let Some(control) = control {
            control.check()?;
        }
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
        pinned_bytes: Option<&[u8]>,
        status: &WorkloadStatus,
        needs: Needs,
        control: Option<&RunControl>,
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
            needs.full_precision,
            self.config.cache_dir.as_deref(),
        );
        for candidate in candidates {
            if let Some(control) = control {
                control.check()?;
            }
            let Candidate {
                backend,
                hardware,
                how,
                static_tokens,
                keeps_int8,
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
            let path = match (static_tokens, pinned_bytes) {
                (Some(_), None) => static_graph(model),
                _ => model.to_path_buf(),
            };
            match session_on(
                runtime,
                &path,
                pinned_bytes,
                &self.config,
                Some(how),
                keeps_int8,
                needs.one_at_a_time,
            ) {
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
        if let Some(control) = control {
            control.check()?;
        }
        let session = session_on(
            runtime,
            model,
            pinned_bytes,
            &self.config,
            None,
            false,
            needs.one_at_a_time,
        )?;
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
            .retain(|(workload, _, _), _| !which(workload));
        let kept = self
            .workloads
            .lock()
            .expect("inference mutex poisoned")
            .iter()
            .any(|w| w.kept && which(w.workload.id));
        if kept {
            self.kept_dropped.notify_one();
        }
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

    /// Unload now every model unused for `idle_for`, kept ones included, without
    /// waiting for the reaper, as when host memory runs short. A batch running
    /// keeps its session until it ends. Returns how many were unloaded.
    pub fn unload_idle(&self, idle_for: Duration) -> usize {
        let mut models = self.models.lock().expect("inference mutex poisoned");
        let before = models.len();
        models.retain(|key, loaded| !is_idle(key, loaded, idle_for));
        before - models.len()
    }

    /// Unload every model unused for `idle_for`, but for the latest one each kept
    /// workload ran: an earlier one was replaced. Returns whether any is left to
    /// unload later; if not, the reaper is over.
    fn reap(&self, idle_for: Duration) -> bool {
        let mut models = self.models.lock().expect("inference mutex poisoned");
        // Held to the end, so a workload released meanwhile finds the reaper
        // over and starts another.
        let workloads = self.workloads.lock().expect("inference mutex poisoned");
        let kept: Vec<SessionKey> = workloads
            .iter()
            .filter(|w| w.kept)
            .filter_map(|w| {
                models
                    .iter()
                    .filter(|((workload, ..), _)| workload == w.workload.id)
                    .max_by_key(|(_, loaded)| loaded.last_used)
                    .map(|(key, _)| key.clone())
            })
            .collect();
        models.retain(|key, loaded| kept.contains(key) || !is_idle(key, loaded, idle_for));
        let left = models.len() > kept.len();
        if !left {
            *self.reaping.lock().expect("inference mutex poisoned") = false;
        }
        left
    }

    /// Starts the task that unloads idle models, if it isn't running. It ends when
    /// none are left but those kept, so a server that never runs a model never
    /// has one.
    fn schedule_unload(self: &Arc<Self>) {
        let mut reaping = self.reaping.lock().expect("inference mutex poisoned");
        if std::mem::replace(&mut *reaping, true) {
            return;
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(IDLE_UNLOAD / 4).await;
                if !this.reap(IDLE_UNLOAD) {
                    tracing::debug!("inference: idle models unloaded");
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

fn is_idle(key: &SessionKey, loaded: &Loaded, idle_for: Duration) -> bool {
    loaded.last_used.elapsed() >= idle_for
        && (matches!(key.2, SessionSource::Trusted) || Arc::strong_count(&loaded.session) == 1)
}

fn make_named_cache_room(models: &mut HashMap<SessionKey, Loaded>) -> Result<(), InferenceError> {
    let pinned = models
        .iter()
        .filter(|(key, _)| matches!(key.2, SessionSource::Pinned { .. }));
    if pinned.clone().count() == NAMED_CACHE {
        let idle = pinned
            .filter(|(_, loaded)| Arc::strong_count(&loaded.session) == 1)
            .min_by_key(|(_, loaded)| loaded.last_used)
            .map(|(key, _)| key.clone())
            .ok_or(InferenceError::Busy)?;
        models.remove(&idle);
    }
    Ok(())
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

fn read_pinned_graph(model: &Path, digest: &[u8; 32]) -> Result<Vec<u8>, InferenceError> {
    let failed =
        |_: std::io::Error| InferenceError::Load("cannot read approved model asset".into());
    let meta = model.metadata().map_err(failed)?;
    if !meta.is_file() || meta.len() > MAX_PINNED_MODEL_BYTES {
        return Err(InferenceError::Load("invalid approved model asset".into()));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(model)
        .map_err(failed)?
        .take(MAX_PINNED_MODEL_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_PINNED_MODEL_BYTES || Sha256::digest(&bytes)[..] != digest[..] {
        return Err(InferenceError::Load(
            "model asset does not match its approval".into(),
        ));
    }
    onnx::check_embedded(&bytes)?;
    Ok(bytes)
}

fn session_on(
    runtime: &Runtime,
    model: &Path,
    pinned_bytes: Option<&[u8]>,
    config: &InferenceConfig,
    how: Option<How>,
    keeps_int8: bool,
    one_at_a_time: bool,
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
    if keeps_int8 {
        // The setting above also hands every provider fp32 weights. OpenVINO expands
        // int8 ones itself: on an Arc A380, EmbeddingGemma then holds 0.26GB of host
        // memory rather than 1.4GB and loads in 5s rather than 8s, with equal vectors.
        builder = builder
            .with_config_entry("session.disable_qdq_constant_folding", "1")
            .map_err(|e| load(e.into()))?;
    }
    if one_at_a_time {
        // KP-RPE otherwise builds its position tables on the CPU and copies them to
        // the GPU on every run: 77ms on an RTX 4090's WebGPU, against 11ms with this.
        // OpenVINO on an Arc A380 can't run it at all without.
        builder = builder
            .with_dimension_override("batch", 1)
            .map_err(|e| load(e.into()))?;
    }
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
    match pinned_bytes {
        Some(bytes) => {
            let model = model.to_str().ok_or_else(|| {
                InferenceError::Load("invalid path encoding for approved model asset".into())
            })?;
            // Memory loads can resolve external initializers from the working
            // directory. Use the graph file itself as the base: it has no children.
            builder
                .with_config_entry(
                    "session.model_external_initializers_file_folder_path",
                    model,
                )
                .map_err(|e| load(e.into()))?
                .commit_from_memory(bytes)
        }
        None => builder.commit_from_file(model),
    }
    .map_err(load)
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

    fn approval(sha256: [u8; 32]) -> NamedModel {
        NamedModel {
            name: "models/example.onnx".into(),
            sha256,
            workload: SEARCH,
            needs: Needs::ANY,
        }
    }

    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    #[tokio::test]
    async fn named_run_selects_exact_outputs_and_reuses_cache() {
        let Some(library) = std::env::var_os("ORT_DYLIB_PATH") else {
            eprintln!("skipping: set ORT_DYLIB_PATH to an ONNX Runtime shared library");
            return;
        };
        // ConstantOfShape's output axis depends on tensor values, not input shape.
        let bytes = hex::decode(concat!(
            "08083aed010a100a017812016622084964656e746974790a150a036964731204696e747322084964656e74697479",
            "0a1f0a0473697a65120666696c6c6564220f436f6e7374616e744f66536861706512056e616d6564",
            "5a180a017812130a110801120d0a07120562617463680a0208025a1a0a0369647312130a110807120d0a07120562617463680a020802",
            "5a120a0473697a65120a0a08080712040a02080162180a016612130a110801120d0a07120562617463680a020802",
            "621b0a04696e747312130a110807120d0a07120562617463680a02080262190a0666696c6c6564120f0a0d080112090a071205636f756e744202100d",
        )).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("named.onnx");
        std::fs::write(&path, &bytes).unwrap();
        let sha256 = Sha256::digest(&bytes).into();
        let inference = Arc::new(Inference::new(InferenceConfig {
            library: Some(library.into()),
            ..InferenceConfig::default()
        }));
        inference.register_workload(SEARCH, None);
        let floats = Tensor::f32([2, 2], vec![1., 2., 3., 4.]);
        let ints = Tensor {
            shape: vec![2, 2],
            data: TensorData::I64(vec![5, 6, 7, 8]),
        };
        let input = |size| {
            vec![
                ("x".into(), floats.clone()),
                ("ids".into(), ints.clone()),
                (
                    "size".into(),
                    Tensor {
                        shape: vec![1],
                        data: TensorData::I64(vec![size]),
                    },
                ),
            ]
        };
        let run = |selected, size, pin| {
            inference.admit_named_run().unwrap().run(
                approval(pin),
                path.clone(),
                input(size),
                selected,
                deadline(),
            )
        };
        let signature = inference
            .admit_named_run()
            .unwrap()
            .load(approval(sha256), path.clone(), deadline())
            .await
            .unwrap();
        assert_eq!(signature.inputs[0].shape, [None, Some(2)]);
        assert_eq!(signature.inputs[0].scalar, TensorScalar::F32);
        assert_eq!(signature.outputs.len(), 3);
        let evict = || {
            inference
                .admit_named_run()
                .unwrap()
                .unload(approval(sha256), deadline())
        };
        // Replacing the file cannot change the verified session already in memory.
        std::fs::write(&path, b"changed").unwrap();
        let selected = run(vec!["ints".into(), "f".into()], 1, sha256)
            .await
            .unwrap();
        assert_eq!(
            selected,
            vec![("ints".into(), ints.clone()), ("f".into(), floats.clone())]
        );
        let subset = run(vec!["f".into()], 1, sha256).await.unwrap();
        assert_eq!(subset, vec![("f".into(), floats.clone())]);
        assert!(matches!(
            run(vec!["missing".into()], 1, sha256).await,
            Err(InferenceError::InvalidTensors(_))
        ));
        assert!(matches!(
            run(vec!["filled".into()], i64::MAX, sha256).await,
            Err(InferenceError::InvalidTensors(
                "selected output shape cannot be determined from the inputs"
            ))
        ));
        assert!(matches!(
            run(vec!["f".into()], 1, [0; 32]).await,
            Err(InferenceError::Load(_))
        ));
        assert!(evict().await.unwrap());
        assert!(!evict().await.unwrap());
        assert!(matches!(
            run(vec!["f".into()], 1, sha256).await,
            Err(InferenceError::Load(_))
        ));
    }

    /// One `Identity` node over two floats, `x` to `y`.
    const IDENTITY_GRAPH: &str = concat!(
        "08083a370a100a017812017922084964656e746974791201675a0f0a0178120a0a08080112040a02",
        "0802620f0a0179120a0a08080112040a0208024202100d",
    );

    #[tokio::test]
    async fn only_a_model_run_one_at_a_time_loses_its_batches() {
        let Some(library) = std::env::var_os("ORT_DYLIB_PATH") else {
            eprintln!("skipping: set ORT_DYLIB_PATH to an ONNX Runtime shared library");
            return;
        };
        // y = Identity(x), f32 of [batch, 1].
        const BATCHED_GRAPH: &str = "080812003a490a100a017812017922084964656e746974791201675a180a017812130a110801120d0a07120562617463680a02080162180a017912130a110801120d0a07120562617463680a02080142040a00100d";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("batched.onnx");
        std::fs::write(&path, hex::decode(BATCHED_GRAPH).unwrap()).unwrap();
        let inference = Arc::new(Inference::new(InferenceConfig {
            library: Some(library.into()),
            ..InferenceConfig::default()
        }));
        let single = Workload {
            id: "photos.face-identity",
            needs: Needs::ANY.one_at_a_time(),
            ..SEARCH
        };
        inference.register_workload(SEARCH, None);
        inference.register_workload(single, None);
        let run = async |workload: Workload, rows: usize| {
            let x = Tensor::f32([rows, 1], vec![1.; rows]);
            inference
                .run(workload.id, Needs::ANY, &path, vec![("x".into(), x)])
                .await
                .is_ok()
        };

        assert!(run(SEARCH, 2).await);
        assert!(run(single, 1).await);
        assert!(!run(single, 2).await);
    }

    #[tokio::test]
    async fn a_kept_workload_outlasts_idling_until_memory_is_wanted_back() {
        let Some(library) = std::env::var_os("ORT_DYLIB_PATH") else {
            eprintln!("skipping: set ORT_DYLIB_PATH to an ONNX Runtime shared library");
            return;
        };
        let pictures = Workload {
            id: "photos.pictures",
            ..SEARCH
        };
        let dir = tempfile::tempdir().unwrap();
        let graph = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, hex::decode(IDENTITY_GRAPH).unwrap()).unwrap();
            path
        };
        let (replaced, current) = (graph("replaced.onnx"), graph("current.onnx"));
        let inference = Arc::new(Inference::new(InferenceConfig {
            library: Some(library.into()),
            ..InferenceConfig::default()
        }));
        inference.register_workload(SEARCH, None);
        inference.register_workload(pictures, None);
        inference.keep_loaded(SEARCH.id, true);
        let run = async |workload: Workload, path: &Path| {
            let x = Tensor::f32([2], vec![1., 2.]);
            inference
                .run(workload.id, Needs::ANY, path, vec![("x".into(), x)])
                .await
                .unwrap();
        };
        let loaded = || inference.models.lock().unwrap().len();

        run(SEARCH, &replaced).await;
        run(SEARCH, &current).await;
        run(pictures, &current).await;
        assert!(!inference.reap(Duration::ZERO), "only the kept one is left");
        assert_eq!(loaded(), 1);
        assert!(inference.is_loaded(SEARCH.id));
        let session = (
            SEARCH.id.to_string(),
            current.clone(),
            SessionSource::Trusted,
        );
        assert!(inference.models.lock().unwrap().contains_key(&session));

        // A host short of memory still gets it back, and it isn't asked for again.
        let dropped = inference.kept_dropped();
        assert_eq!(inference.unload_idle(Duration::ZERO), 1);
        assert!(futures::poll!(std::pin::pin!(dropped.notified())).is_pending());

        // Moving it elsewhere asks for it again.
        run(SEARCH, &current).await;
        inference
            .set_device(SEARCH.id, Some(InferenceDevice::Auto))
            .unwrap();
        assert!(!inference.is_loaded(SEARCH.id));
        assert!(futures::poll!(std::pin::pin!(dropped.notified())).is_ready());

        run(SEARCH, &current).await;
        inference.keep_loaded(SEARCH.id, false);
        assert!(!inference.reap(Duration::ZERO));
        assert_eq!(loaded(), 0, "released, it idles out like any other");
    }

    #[tokio::test]
    async fn named_timeout_keeps_native_slot_until_the_worker_exits() {
        let inference = Arc::new(Inference::default());
        let remaining = inference.admit_named_run().unwrap();
        let running = inference.admit_named_run().unwrap();
        let clock = Instant::now();
        let deadline = clock + Duration::from_millis(250);
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let job = tokio::spawn(running.with_slot(deadline, move |_, control| {
            let _ = started_tx.send(());
            release_rx.recv().unwrap();
            assert!(matches!(control.check(), Err(InferenceError::Cancelled)));
            Ok(())
        }));
        started_rx.await.unwrap();
        assert!(matches!(job.await.unwrap(), Err(InferenceError::Cancelled)));
        assert!(matches!(
            inference.admit_named_run(),
            Err(InferenceError::Busy)
        ));
        release_tx.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if inference.admit_named_run().is_ok() {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        drop(remaining);
    }

    #[tokio::test]
    async fn embedding_rejects_oversize_before_admission_and_revocation_after_waiting() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let inference = Arc::new(Inference::default());
        let first = inference.admit_named_run().unwrap();
        let second = inference.admit_named_run().unwrap();
        let path = Path::new("not-a-model.onnx");
        let mut sparse_rows = vec![vec![1]; 65];
        sparse_rows[0].resize(2048, 2);
        let invalid = inference.embed_tokens(
            SEARCH.id,
            Needs::ANY,
            path,
            sparse_rows,
            EmbeddingPooling::Auto,
        );
        tokio::pin!(invalid);
        assert!(matches!(
            futures::poll!(&mut invalid),
            std::task::Poll::Ready(Err(InferenceError::InvalidTensors(_)))
        ));

        let live = Arc::new(AtomicBool::new(true));
        let check = Arc::clone(&live);
        let queued = inference.embed_tokens_if(
            SEARCH.id,
            Needs::ANY,
            path,
            vec![vec![1]],
            EmbeddingPooling::Auto,
            move || check.load(Ordering::Acquire),
        );
        tokio::pin!(queued);
        assert!(futures::poll!(&mut queued).is_pending());
        live.store(false, Ordering::Release);
        drop(second);
        assert!(matches!(queued.await, Err(InferenceError::Cancelled)));
        drop(first);
    }

    #[tokio::test]
    async fn siglip_pinned_text_tower_matches_embedding_readout() {
        let (Some(library), Some(path)) = (
            std::env::var_os("ORT_DYLIB_PATH"),
            std::env::var_os("NOFLEX_SIGLIP_TEXT_MODEL"),
        ) else {
            eprintln!(
                "skipping: set ORT_DYLIB_PATH and NOFLEX_SIGLIP_TEXT_MODEL to the pinned text tower"
            );
            return;
        };
        let path = PathBuf::from(path);
        let pin = hex::decode("3a0603d3a00c05a80a6ded4743c16aaac7b1e62cdcc7e362e7ce418659b96400")
            .unwrap()
            .try_into()
            .unwrap();
        let inference = Arc::new(Inference::new(InferenceConfig {
            library: Some(library.into()),
            threads: 2,
            ..InferenceConfig::default()
        }));
        inference.ensure_workload(SEARCH);
        let tokens = vec![(1..=64).collect::<Vec<u32>>(), (101..=164).collect()];
        let inputs = vec![(
            "input_ids".into(),
            Tensor {
                shape: vec![2, 64],
                data: TensorData::I64(tokens.iter().flatten().map(|&v| i64::from(v)).collect()),
            },
        )];
        let named = inference
            .admit_named_run()
            .unwrap()
            .run(
                approval(pin),
                path.clone(),
                inputs,
                vec!["pooler_output".into()],
                deadline(),
            )
            .await
            .unwrap();
        let expected = inference
            .embed_tokens(SEARCH.id, Needs::ANY, &path, tokens, EmbeddingPooling::Auto)
            .await
            .unwrap();
        assert_eq!(named[0].1.shape, [2, 768]);
        assert_eq!(expected.len(), 2);
        let actual = named[0].1.as_f32().unwrap();
        for (&named, legacy) in actual.iter().zip(expected.into_iter().flatten()) {
            assert!((named - legacy).abs() <= 1e-5, "{named} != {legacy}");
        }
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
