// SPDX-License-Identifier: AGPL-3.0-only
//
// ONNX Runtime itself, loaded from a shared library at runtime rather than
// linked, with every accelerator pack on the host registered into it, and the
// providers a model can be tried on, best first.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use noflex_storage::domain::InferenceDevice;
use ort::{
    environment::Environment,
    ep::{self, ExecutionProvider, ExecutionProviderDispatch},
    memory::DeviceType,
};

use crate::{
    InferenceError,
    hardware::{self, DeviceKind, Hardware, MemoryPool, OrtHardware, Vendor},
    packs::{Pack, PackStore},
};

/// Most tokens the static graphs an NPU needs can take; anything shorter is
/// padded to this, since the model's result doesn't change with padding.
pub(crate) const STATIC_TOKENS: usize = 256;

/// The rank providers built into the runtime itself sit at among the packs'.
const BUILTIN_RANK: u32 = 50;

/// What registering a pack's library came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Registration {
    /// Loaded; it offers these providers, on however many devices it found.
    Loaded {
        providers: Vec<String>,
        devices: usize,
    },
    /// It wouldn't load: a library it needs is missing, most often a driver.
    Failed(String),
}

pub(crate) struct Runtime {
    pub env: Environment,
    pub library: PathBuf,
    /// Each pack registered this run, by id.
    packs: Mutex<HashMap<String, Registration>>,
    /// Packs removed since they were registered: their providers stay loaded
    /// until a restart, but nothing is put on them.
    removed: Mutex<HashSet<String>>,
}

/// ONNX Runtime allows one environment per process, so whichever configuration
/// asks first decides the library.
static RUNTIME: OnceLock<Result<Runtime, InferenceError>> = OnceLock::new();

/// The runtime, loaded on first use with every pack `packs` finds.
pub(crate) fn runtime(
    library: Option<&Path>,
    packs: &PackStore,
) -> Result<&'static Runtime, InferenceError> {
    RUNTIME
        .get_or_init(|| {
            let runtime = load(library)?;
            for pack in packs.catalog() {
                if let Some((dir, source)) = packs.locate(pack) {
                    let registration = runtime.register(pack, &dir);
                    tracing::info!(pack = %pack.id, ?source, ?registration, "inference: accelerator pack");
                }
            }
            Ok(runtime)
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The runtime if something has loaded it already.
pub(crate) fn loaded() -> Option<&'static Runtime> {
    RUNTIME.get().and_then(|r| r.as_ref().ok())
}

fn load(configured: Option<&Path>) -> Result<Runtime, InferenceError> {
    let library = configured
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("ORT_DYLIB_PATH").map(PathBuf::from))
        .or_else(|| {
            let bundled = noflex_core::bundle::dir("onnxruntime")?
                .join("lib")
                .join(library_name());
            bundled.is_file().then_some(bundled)
        })
        .unwrap_or_else(|| PathBuf::from(library_name()));
    let unavailable =
        |e: String| InferenceError::RuntimeUnavailable(format!("{}: {e}", library.display()));
    let env = ort::init_from(&library)
        .map_err(|e| unavailable(e.to_string()))?
        .with_name("noflex")
        .build()
        .map_err(|e| unavailable(e.to_string()))?;
    tracing::info!(library = %library.display(), "inference: ONNX Runtime loaded");
    Ok(Runtime {
        env,
        library,
        packs: Mutex::default(),
        removed: Mutex::default(),
    })
}

fn library_name() -> &'static str {
    if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

impl Runtime {
    /// Register `pack`'s library from `dir`, once per run. A pack removed and
    /// downloaded again is still registered, and simply put back in use.
    pub fn register(&self, pack: &Pack, dir: &Path) -> Registration {
        self.removed
            .lock()
            .expect("runtime mutex poisoned")
            .remove(&pack.id);
        let mut packs = self.packs.lock().expect("runtime mutex poisoned");
        if let Some(Registration::Loaded { .. }) = packs.get(&pack.id) {
            return packs[&pack.id].clone();
        }
        let before = self.provider_names();
        let registration = match preload(pack, dir).and_then(|()| {
            self.env
                .register_ep_library(pack.id.clone(), dir.join(&pack.library))
                .map_err(|e| e.to_string())
        }) {
            Ok(()) => {
                let providers: Vec<String> =
                    self.provider_names().difference(&before).cloned().collect();
                let devices = self
                    .env
                    .devices()
                    .filter(|d| d.ep().is_ok_and(|ep| providers.iter().any(|p| p == ep)))
                    .filter(|d| d.hardware_device().ty() != DeviceType::CPU)
                    .count();
                Registration::Loaded { providers, devices }
            }
            Err(e) => Registration::Failed(e),
        };
        packs.insert(pack.id.clone(), registration.clone());
        registration
    }

    pub fn registration(&self, id: &str) -> Option<Registration> {
        if self
            .removed
            .lock()
            .expect("runtime mutex poisoned")
            .contains(id)
        {
            return None;
        }
        self.packs
            .lock()
            .expect("runtime mutex poisoned")
            .get(id)
            .cloned()
    }

    pub fn mark_removed(&self, id: &str) {
        self.removed
            .lock()
            .expect("runtime mutex poisoned")
            .insert(id.to_string());
    }

    fn provider_names(&self) -> BTreeSet<String> {
        self.env
            .devices()
            .filter_map(|d| d.ep().ok().map(str::to_string))
            .collect()
    }

    /// The pack a provider came from, unless it was removed.
    fn pack_of(&self, provider: &str) -> Option<String> {
        let removed = self.removed.lock().expect("runtime mutex poisoned");
        self.packs
            .lock()
            .expect("runtime mutex poisoned")
            .iter()
            .find(|(id, registration)| {
                !removed.contains(*id)
                    && matches!(registration, Registration::Loaded { providers, .. } if providers.iter().any(|p| p == provider))
            })
            .map(|(id, _)| id.clone())
    }

    /// Every GPU and NPU a provider can drive now, merged with what the PCI bus
    /// has, so hardware nothing drives yet is listed too.
    pub fn hardware(&self, packs: &PackStore) -> Vec<Hardware> {
        let mut found = hardware::scan();
        for device in self.env.devices() {
            let Some(kind) = kind_of(device.hardware_device().ty()) else {
                continue;
            };
            let Ok(provider) = device.ep() else { continue };
            let Some(pack) = self.pack_of(provider).and_then(|id| packs.pack(&id).ok()) else {
                continue;
            };
            let info = hardware::ort_hardware(&device.hardware_device());
            let entry = find_or_add(&mut found, kind, &info);
            if entry.discrete.is_none() {
                entry.discrete = info.discrete();
            }
            push_unique(&mut entry.backends, &pack.name);
        }
        // Providers built into the runtime drive a vendor's devices as a whole.
        for builtin in builtins_available() {
            for entry in found.iter_mut().filter(|h| builtin.drives(h)) {
                push_unique(&mut entry.backends, builtin.name);
            }
        }
        if cfg!(all(target_os = "macos", target_arch = "aarch64"))
            && <ep::CoreML as ExecutionProvider>::is_available().unwrap_or(false)
        {
            for kind in [DeviceKind::Gpu, DeviceKind::Npu] {
                if !found
                    .iter()
                    .any(|h| h.vendor == Vendor::Apple && h.kind == kind)
                {
                    found.push(Hardware {
                        kind,
                        vendor: Vendor::Apple,
                        model: Some(
                            if kind == DeviceKind::Gpu {
                                "Apple GPU"
                            } else {
                                "Apple Neural Engine"
                            }
                            .to_string(),
                        ),
                        discrete: Some(false),
                        location: None,
                        memory: None,
                        backends: vec!["Core ML".to_string()],
                    });
                }
            }
        }
        // Rank each device's providers as models try them.
        let rank = |name: &str| {
            packs
                .catalog()
                .iter()
                .find(|p| p.name == name)
                .map_or(BUILTIN_RANK, |p| p.rank)
        };
        for entry in &mut found {
            entry.backends.sort_by_key(|name| rank(name));
        }
        found
    }

    /// The providers to try for `device`, best first; empty for the CPU.
    /// `gpu_only` drops everything but GPUs, as a GPU-only workload needs;
    /// `full_precision` is [`Needs::full_precision`](crate::Needs::full_precision).
    pub fn candidates(
        &'static self,
        packs: &PackStore,
        device: InferenceDevice,
        gpu_only: bool,
        full_precision: bool,
        cache_dir: Option<&Path>,
    ) -> Vec<Candidate> {
        let scanned = hardware::scan();
        let plugin = |kind: DeviceKind| {
            let mut found: Vec<(u32, bool, Candidate)> = Vec::new();
            for device in self.env.devices() {
                if kind_of(device.hardware_device().ty()) != Some(kind) {
                    continue;
                }
                let Ok(provider) = device.ep() else { continue };
                let Some(pack) = self
                    .pack_of(provider)
                    .and_then(|id| packs.pack(&id).ok().cloned())
                else {
                    continue;
                };
                let info = hardware::ort_hardware(&device.hardware_device());
                let discrete = info.discrete().unwrap_or(false);
                let hardware = describe(&scanned, kind, &info);
                let vendor = Vendor::from_pci(info.vendor_id);
                let pool = match (kind, info.location()) {
                    (DeviceKind::Gpu, Some(location))
                        if info
                            .discrete()
                            .unwrap_or(matches!(vendor, Vendor::Nvidia | Vendor::Amd)) =>
                    {
                        MemoryPool::Device { vendor, location }
                    }
                    (DeviceKind::Gpu, None) if discrete => MemoryPool::Unknown,
                    _ => MemoryPool::System,
                };
                let options = cache_dir
                    .and_then(|dir| cache_option(&pack.id, provider, &dir.join(&pack.id)))
                    .into_iter()
                    .collect();
                found.push((
                    pack.rank,
                    discrete,
                    Candidate {
                        backend: pack.name.clone(),
                        hardware: Some(hardware),
                        how: How::Plugin(device, options),
                        static_tokens: (kind == DeviceKind::Npu).then_some(STATIC_TOKENS),
                        keeps_int8: false,
                        pool,
                    },
                ));
            }
            // Best pack first, and its discrete GPUs before integrated ones.
            found.sort_by_key(|(rank, discrete, _)| (*rank, !*discrete));
            found
        };
        let gpu = || {
            let plugins = plugin(DeviceKind::Gpu);
            let (before, after): (Vec<_>, Vec<_>) = plugins
                .into_iter()
                .partition(|(rank, ..)| *rank < BUILTIN_RANK);
            before
                .into_iter()
                .map(|(.., c)| c)
                .chain(builtin_gpus(&scanned, full_precision))
                .chain(after.into_iter().map(|(.., c)| c))
                .collect::<Vec<_>>()
        };
        let npu = || {
            plugin(DeviceKind::Npu)
                .into_iter()
                .map(|(.., c)| c)
                .chain(builtin_npus())
                .collect::<Vec<_>>()
        };
        match (device, gpu_only) {
            (InferenceDevice::Cpu, _) => Vec::new(),
            (_, true) => gpu(),
            (InferenceDevice::Gpu, false) => gpu(),
            (InferenceDevice::Npu, false) => npu(),
            (InferenceDevice::Auto, false) => npu().into_iter().chain(gpu()).collect(),
        }
    }
}

/// Where a provider caches what it compiles for the device, so the next load
/// skips it: TensorRT builds an engine per model, OpenVINO a blob.
/// Keyed by pack, since a plugin may name its provider after what it was
/// registered as.
fn cache_option(pack: &str, provider: &str, dir: &Path) -> Option<(String, String)> {
    let key = match pack {
        "nv-tensorrt-rtx" => "nv_runtime_cache_path",
        "openvino" => "cache_dir",
        _ => return None,
    };
    std::fs::create_dir_all(dir).ok()?;
    Some((
        format!("{provider}.{key}"),
        dir.to_string_lossy().into_owned(),
    ))
}

/// Load the libraries a pack's provider names without a path, so the loader
/// finds them already in the process. Only Linux needs it: on Windows ONNX
/// Runtime loads a plugin so the libraries beside it are found (the vendors'
/// own Python loaders preload nothing there), and macOS's one pack, WebGPU,
/// declares no `preload`.
fn preload(pack: &Pack, dir: &Path) -> Result<(), String> {
    if pack.preload.is_empty() || !cfg!(target_os = "linux") {
        return Ok(());
    }
    #[cfg(not(unix))]
    let _ = dir;
    #[cfg(unix)]
    {
        let entries: Vec<String> = std::fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        for name in &pack.preload {
            // The wheel ships `libcudart.so.13.5.18` for `libcudart.so.13`.
            let file = entries
                .iter()
                .filter(|e| *e == name || e.starts_with(&format!("{name}.")))
                .min_by_key(|e| e.len())
                .ok_or_else(|| format!("the pack has no {name}"))?;
            // SAFETY: loading a library runs its initializers; these are the
            // pinned pack's own, verified by its checksum when it downloaded.
            let library = unsafe {
                libloading::os::unix::Library::open(
                    Some(dir.join(file)),
                    libloading::os::unix::RTLD_NOW | libloading::os::unix::RTLD_GLOBAL,
                )
            }
            .map_err(|e| e.to_string())?;
            // The provider needs it for as long as the process runs.
            std::mem::forget(library);
        }
    }
    Ok(())
}

fn kind_of(ty: DeviceType) -> Option<DeviceKind> {
    match ty {
        DeviceType::GPU => Some(DeviceKind::Gpu),
        DeviceType::NPU => Some(DeviceKind::Npu),
        _ => None,
    }
}

fn find_or_add<'a>(
    found: &'a mut Vec<Hardware>,
    kind: DeviceKind,
    info: &OrtHardware,
) -> &'a mut Hardware {
    let location = info.location();
    let index = found
        .iter()
        .position(|h| h.kind == kind && location.is_some() && h.location == location)
        .unwrap_or_else(|| {
            found.push(Hardware {
                kind,
                vendor: Vendor::from_pci(info.vendor_id),
                model: info.description(),
                discrete: info.discrete(),
                location: location.clone(),
                memory: None,
                backends: Vec::new(),
            });
            found.len() - 1
        });
    &mut found[index]
}

/// The device as people know it: its model where something says, else its
/// vendor and kind.
fn describe(scanned: &[Hardware], kind: DeviceKind, info: &OrtHardware) -> String {
    let location = info.location();
    scanned
        .iter()
        .find(|h| h.kind == kind && location.is_some() && h.location == location)
        .cloned()
        .unwrap_or_else(|| Hardware {
            kind,
            vendor: Vendor::from_pci(info.vendor_id),
            model: info.description(),
            discrete: info.discrete(),
            location,
            memory: None,
            backends: Vec::new(),
        })
        .label()
}

fn push_unique(list: &mut Vec<String>, name: &str) {
    if !list.iter().any(|n| n == name) {
        list.push(name.to_string());
    }
}

/// A provider to try, and what it demands of the model.
pub(crate) struct Candidate {
    pub backend: String,
    pub hardware: Option<String>,
    pub how: How,
    pub static_tokens: Option<usize>,
    /// Takes a model's int8 weights as they are, and expands them itself.
    pub keeps_int8: bool,
    /// The memory it would use, for a model that needs some free.
    pub pool: MemoryPool,
}

pub(crate) enum How {
    /// A pack's provider, on one device, with its options.
    Plugin(ort::device::Device<'static>, Vec<(String, String)>),
    /// A provider built into the runtime: an operator's CUDA build, the
    /// bundle's DirectML on Windows, Core ML on macOS.
    Builtin(ExecutionProviderDispatch),
}

/// A provider built into some ONNX Runtime builds.
struct Builtin {
    name: &'static str,
    kind: DeviceKind,
    vendors: &'static [Vendor],
}

impl Builtin {
    fn drives(&self, hardware: &Hardware) -> bool {
        hardware.kind == self.kind
            && (self.vendors.is_empty() || self.vendors.contains(&hardware.vendor))
    }
}

fn builtins_available() -> Vec<Builtin> {
    let mut found = Vec::new();
    let mut add = |available: bool, name, kind, vendors| {
        if available {
            found.push(Builtin {
                name,
                kind,
                vendors,
            });
        }
    };
    fn on<E: ExecutionProvider>() -> bool {
        E::is_available().unwrap_or(false)
    }
    add(
        on::<ep::CUDA>(),
        "CUDA",
        DeviceKind::Gpu,
        &[Vendor::Nvidia][..],
    );
    add(
        on::<ep::MIGraphX>(),
        "AMD MIGraphX",
        DeviceKind::Gpu,
        &[Vendor::Amd][..],
    );
    add(on::<ep::DirectML>(), "DirectML", DeviceKind::Gpu, &[][..]);
    add(
        on::<ep::OpenVINO>(),
        "OpenVINO",
        DeviceKind::Gpu,
        &[Vendor::Intel][..],
    );
    add(
        on::<ep::OpenVINO>(),
        "OpenVINO",
        DeviceKind::Npu,
        &[Vendor::Intel][..],
    );
    add(
        on::<ep::QNN>(),
        "Qualcomm QNN",
        DeviceKind::Npu,
        &[Vendor::Qualcomm][..],
    );
    add(
        on::<ep::Vitis>(),
        "AMD Vitis AI",
        DeviceKind::Npu,
        &[Vendor::Amd][..],
    );
    found
}

fn builtin(
    backend: &str,
    provider: ExecutionProviderDispatch,
    static_tokens: Option<usize>,
    pool: MemoryPool,
) -> Candidate {
    Candidate {
        backend: backend.to_string(),
        hardware: None,
        how: How::Builtin(provider),
        static_tokens,
        keeps_int8: false,
        pool,
    }
}

/// A vendor's provider runs on its first device, which is its first discrete
/// GPU wherever there's one.
fn first_gpu(scanned: &[Hardware], vendor: Vendor) -> MemoryPool {
    scanned
        .iter()
        .find(|h| h.kind == DeviceKind::Gpu && h.vendor == vendor)
        .and_then(|h| h.location.clone())
        .map_or(MemoryPool::Unknown, |location| MemoryPool::Device {
            vendor,
            location,
        })
}

fn builtin_gpus(scanned: &[Hardware], full_precision: bool) -> Vec<Candidate> {
    let openvino = ep::OpenVINO::default().with_device_type("GPU");
    // ACCURACY keeps the graph's own types, and on an Arc A380 runs
    // EmbeddingGemma faster than FP32 does: 232ms for 8 documents, not 310ms.
    let openvino = if full_precision {
        openvino.with_precision("ACCURACY")
    } else {
        openvino
    };
    vec![
        builtin(
            "CUDA",
            ep::CUDA::default().build(),
            None,
            first_gpu(scanned, Vendor::Nvidia),
        ),
        builtin(
            "AMD MIGraphX",
            ep::MIGraphX::default().build(),
            None,
            first_gpu(scanned, Vendor::Amd),
        ),
        builtin(
            "DirectML",
            ep::DirectML::default().build(),
            None,
            MemoryPool::Unknown,
        ),
        Candidate {
            keeps_int8: true,
            ..builtin("OpenVINO", openvino.build(), None, MemoryPool::Unknown)
        },
        // Apple's GPU shares the system's memory.
        builtin(
            "Core ML",
            ep::CoreML::default()
                .with_compute_units(ep::coreml::ComputeUnits::CPUAndGPU)
                .build(),
            None,
            MemoryPool::System,
        ),
    ]
}

fn builtin_npus() -> Vec<Candidate> {
    vec![
        builtin(
            "OpenVINO",
            ep::OpenVINO::default().with_device_type("NPU").build(),
            Some(STATIC_TOKENS),
            MemoryPool::System,
        ),
        builtin(
            "Qualcomm QNN",
            ep::QNN::default().build(),
            Some(STATIC_TOKENS),
            MemoryPool::System,
        ),
        builtin(
            "AMD Vitis AI",
            ep::Vitis::default().build(),
            Some(STATIC_TOKENS),
            MemoryPool::System,
        ),
        builtin(
            "Core ML",
            ep::CoreML::default()
                .with_compute_units(ep::coreml::ComputeUnits::CPUAndNeuralEngine)
                .build(),
            None,
            MemoryPool::System,
        ),
    ]
}
