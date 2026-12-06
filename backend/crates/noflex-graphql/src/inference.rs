// SPDX-License-Identifier: AGPL-3.0-only
//
// Where the server's models run: the GPUs and NPUs it has, the accelerator packs
// that drive them, and each kind of model's device. Administrator only: it
// decides what the server downloads and spends its hardware on.

use std::sync::Arc;

use async_graphql::{Context, Enum, Object, SimpleObject};
use noflex_plugin_host::{
    PluginRegistry,
    inference::{
        self, DeviceKind, Hardware, Inference, InstallPhase, PackSource, PackStatus, Registration,
        WorkloadStatus,
    },
};
use noflex_storage::{Storage, domain::InferenceDevice};

use crate::{access, error::gql_err};

#[derive(Default)]
pub struct InferenceQuery;

#[Object]
impl InferenceQuery {
    /// The host's accelerators, the packs that drive them, and where each kind
    /// of model runs. Loads ONNX Runtime if nothing has yet. Administrator only.
    async fn inference(&self, ctx: &Context<'_>) -> async_graphql::Result<InferenceInfo> {
        access::require_admin(ctx)?;
        let overridden: Vec<String> = storage(ctx)?
            .workload_devices()
            .await
            .map_err(gql_err)?
            .into_iter()
            .map(|(workload, _)| workload)
            .collect();
        inference_info(inference_of(ctx)?, &overridden).await
    }
}

/// Where the server's models run.
#[derive(SimpleObject)]
pub struct InferenceInfo {
    /// The ONNX Runtime library loaded, or null when it couldn't be.
    runtime_library: Option<String>,
    /// Why ONNX Runtime couldn't load, when it couldn't.
    runtime_error: Option<String>,
    /// Every GPU and NPU found, whether or not anything drives it yet.
    hardware: Vec<InferenceHardware>,
    /// The accelerator packs for this server's platform.
    packs: Vec<AcceleratorPack>,
    /// Whether packs can be downloaded: the server has a data directory.
    packs_downloadable: bool,
    /// Each kind of model the server runs, in the order they registered.
    workloads: Vec<InferenceWorkload>,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
pub enum InferenceDeviceKind {
    Gpu,
    Npu,
}

impl From<DeviceKind> for InferenceDeviceKind {
    fn from(kind: DeviceKind) -> Self {
        match kind {
            DeviceKind::Gpu => InferenceDeviceKind::Gpu,
            DeviceKind::Npu => InferenceDeviceKind::Npu,
        }
    }
}

/// One GPU or NPU in the host.
#[derive(SimpleObject)]
pub struct InferenceHardware {
    kind: InferenceDeviceKind,
    /// "NVIDIA", "AMD", "Intel", "Apple", "Qualcomm".
    vendor: String,
    /// Its model where the driver says, else its vendor and kind.
    label: String,
    /// A card of its own; null when nothing says.
    discrete: Option<bool>,
    /// Its PCI address.
    location: Option<String>,
    /// Its own memory in bytes, for a discrete GPU whose driver says.
    memory_total: Option<u64>,
    memory_free: Option<u64>,
    /// The providers that can drive it now, best first. Empty: install a pack.
    backends: Vec<String>,
}

impl From<Hardware> for InferenceHardware {
    fn from(hardware: Hardware) -> Self {
        Self {
            kind: hardware.kind.into(),
            vendor: hardware.vendor.name().to_string(),
            label: hardware.label(),
            discrete: hardware.discrete,
            location: hardware.location,
            memory_total: hardware.memory.map(|m| m.total),
            memory_free: hardware.memory.map(|m| m.free),
            backends: hardware.backends,
        }
    }
}

/// Where a pack on this host came from.
#[derive(Enum, Copy, Clone, Eq, PartialEq)]
pub enum AcceleratorSource {
    /// The host's packs folder, as a NixOS configuration provides.
    System,
    /// Inside the release bundle.
    Bundled,
    /// An administrator downloaded it.
    Downloaded,
}

/// Where a pack stands.
#[derive(Enum, Copy, Clone, Eq, PartialEq)]
pub enum AcceleratorState {
    /// Not on this host.
    NotInstalled,
    Downloading,
    Unpacking,
    /// The download failed; `error` says why.
    Failed,
    /// On this host; ONNX Runtime hasn't loaded yet, so it isn't known whether
    /// the pack loads.
    Installed,
    /// Loaded into ONNX Runtime.
    Loaded,
    /// It wouldn't load, most often for a missing driver; `error` says why.
    LoadFailed,
}

/// An accelerator pack: a vendor's provider for ONNX Runtime.
#[derive(SimpleObject)]
pub struct AcceleratorPack {
    id: String,
    name: String,
    summary: String,
    /// "NVIDIA", "Intel", ...
    vendors: Vec<String>,
    kinds: Vec<InferenceDeviceKind>,
    license: String,
    /// Terms to read before downloading, when they're more than an open license.
    terms: Option<String>,
    /// Bytes to download, and on disk once unpacked.
    download_bytes: u64,
    disk_bytes: u64,
    /// The release bundle carries it.
    bundled: bool,
    source: Option<AcceleratorSource>,
    state: AcceleratorState,
    /// The download's progress while one runs.
    bytes_done: Option<u64>,
    bytes_total: Option<u64>,
    error: Option<String>,
    /// The devices it found, once loaded.
    devices: Option<u32>,
    /// The host has hardware it drives, and it isn't installed.
    recommended: bool,
    /// An administrator can delete it: it was downloaded.
    removable: bool,
}

impl From<PackStatus> for AcceleratorPack {
    fn from(status: PackStatus) -> Self {
        let PackStatus {
            pack,
            source,
            install,
            registration,
            recommended,
        } = status;
        let (state, error, devices) = match (&install, &registration, source) {
            (Some(install), ..) => match install.phase {
                InstallPhase::Downloading => (AcceleratorState::Downloading, None, None),
                InstallPhase::Unpacking => (AcceleratorState::Unpacking, None, None),
                InstallPhase::Failed => (AcceleratorState::Failed, install.error.clone(), None),
            },
            (None, Some(Registration::Loaded { devices, .. }), Some(_)) => (
                AcceleratorState::Loaded,
                None,
                Some(u32::try_from(*devices).unwrap_or(u32::MAX)),
            ),
            (None, Some(Registration::Failed(e)), Some(_)) => {
                (AcceleratorState::LoadFailed, Some(e.clone()), None)
            }
            (None, None, Some(_)) => (AcceleratorState::Installed, None, None),
            (None, _, None) => (AcceleratorState::NotInstalled, None, None),
        };
        let running = install.as_ref().filter(|i| i.phase != InstallPhase::Failed);
        Self {
            vendors: pack.vendors.iter().map(|v| v.name().to_string()).collect(),
            kinds: pack.kinds.iter().map(|k| (*k).into()).collect(),
            download_bytes: pack.size,
            disk_bytes: pack.unpacked,
            bundled: pack.bundled,
            removable: source == Some(PackSource::Downloaded) && running.is_none(),
            source: source.map(|source| match source {
                PackSource::System => AcceleratorSource::System,
                PackSource::Bundled => AcceleratorSource::Bundled,
                PackSource::Downloaded => AcceleratorSource::Downloaded,
            }),
            state,
            bytes_done: running.map(|i| i.bytes_done),
            bytes_total: running.map(|i| i.bytes_total),
            error,
            devices,
            recommended,
            id: pack.id,
            name: pack.name,
            summary: pack.summary,
            license: pack.license,
            terms: pack.terms,
        }
    }
}

/// One kind of model the server runs, and where.
#[derive(SimpleObject)]
pub struct InferenceWorkload {
    /// Stable: `search`, `photos.faces`.
    id: String,
    label: String,
    description: String,
    /// Its models run only on a GPU, so the CPU isn't offered.
    gpu_only: bool,
    /// Free memory its models need where they run, in bytes; null for none.
    min_memory_bytes: Option<u64>,
    /// Where it's set to run.
    device: InferenceDevice,
    /// Where it runs unless an administrator chose otherwise.
    default_device: InferenceDevice,
    /// An administrator chose `device` over the default.
    overridden: bool,
    /// Where its models last loaded, for people: "TensorRT for RTX on NVIDIA
    /// GeForce RTX 4090", "CPU". Null before any has.
    in_use: Option<String>,
    /// It asked for an accelerator and got the CPU.
    fell_back: bool,
    /// Why its last load failed, when it did.
    error: Option<String>,
}

impl InferenceWorkload {
    fn new(status: WorkloadStatus, overridden: bool) -> Self {
        Self {
            id: status.workload.id.to_string(),
            label: status.workload.label.to_string(),
            description: status.workload.description.to_string(),
            gpu_only: status.workload.needs.gpu_only,
            min_memory_bytes: Some(status.workload.needs.min_memory).filter(|m| *m > 0),
            device: status.device,
            default_device: status.default_device,
            overridden,
            fell_back: status.in_use.as_ref().is_some_and(|u| u.fell_back),
            in_use: status.in_use.map(|u| u.to_string()),
            error: status.error,
        }
    }
}

async fn inference_info(
    inference: &Arc<Inference>,
    overridden: &[String],
) -> async_graphql::Result<InferenceInfo> {
    let (runtime_library, runtime_error, hardware) = match inference.hardware().await {
        Ok(hardware) => (
            inference
                .runtime_library()
                .await
                .ok()
                .map(|path| path.display().to_string()),
            None,
            hardware,
        ),
        Err(e) => (None, Some(e.to_string()), Vec::new()),
    };
    Ok(InferenceInfo {
        runtime_library,
        runtime_error,
        hardware: hardware.into_iter().map(Into::into).collect(),
        packs: inference.packs().into_iter().map(Into::into).collect(),
        packs_downloadable: inference.packs_downloadable(),
        workloads: inference
            .workloads()
            .into_iter()
            .map(|status| {
                let overridden = overridden.iter().any(|id| id == status.workload.id);
                InferenceWorkload::new(status, overridden)
            })
            .collect(),
    })
}

#[derive(Default)]
pub struct InferenceMutation;

#[Object]
impl InferenceMutation {
    /// Run `workload`'s models on `device` from now on, or with null on its
    /// default. Models loaded elsewhere load again on their next run.
    /// Administrator only.
    async fn set_inference_device(
        &self,
        ctx: &Context<'_>,
        workload: String,
        device: Option<InferenceDevice>,
    ) -> async_graphql::Result<InferenceWorkload> {
        access::require_admin(ctx)?;
        let inference = inference_of(ctx)?;
        let status = inference.set_device(&workload, device).map_err(gql_err)?;
        // A choice equal to the default is stored too: the default can change
        // with the configuration, and the administrator chose this device.
        storage(ctx)?
            .set_workload_device(&workload, device)
            .await
            .map_err(gql_err)?;
        Ok(InferenceWorkload::new(status, device.is_some()))
    }

    /// Download and install accelerator pack `id`. Returns at once;
    /// `inference.packs` follows it. Once installed it loads into ONNX
    /// Runtime, and every kind of model picks its provider again on its next
    /// run. Administrator only.
    async fn install_accelerator_pack(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<AcceleratorPack> {
        access::require_admin(ctx)?;
        let inference = inference_of(ctx)?;
        inference.install_pack(&id).map_err(gql_err)?;
        pack(inference, &id)
    }

    /// Stop downloading accelerator pack `id`. Whether a download was running.
    /// Administrator only.
    async fn cancel_accelerator_pack_install(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<bool> {
        access::require_admin(ctx)?;
        Ok(inference_of(ctx)?.cancel_pack_install(&id).await)
    }

    /// Delete downloaded accelerator pack `id`. Nothing runs on it from now on;
    /// its library leaves memory when the server restarts. Administrator only.
    async fn remove_accelerator_pack(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<AcceleratorPack> {
        access::require_admin(ctx)?;
        let inference = inference_of(ctx)?;
        inference.remove_pack(&id).await.map_err(gql_err)?;
        pack(inference, &id)
    }
}

fn pack(inference: &Inference, id: &str) -> async_graphql::Result<AcceleratorPack> {
    inference
        .pack(id)
        .map(Into::into)
        .ok_or_else(|| gql_err(inference::PackError::Unknown(id.to_string())))
}

fn storage<'a>(ctx: &'a Context<'_>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage unavailable"))
}

fn inference_of<'a>(ctx: &'a Context<'_>) -> async_graphql::Result<&'a Arc<Inference>> {
    ctx.data::<Arc<PluginRegistry>>()
        .map(|registry| registry.inference())
        .map_err(|_| async_graphql::Error::new("plugins are unavailable"))
}
