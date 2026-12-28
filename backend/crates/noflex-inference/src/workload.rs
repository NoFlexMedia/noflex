// SPDX-License-Identifier: AGPL-3.0-only
//
// Workloads: each kind of model the server runs (search's text embeddings,
// Photos' faces), so an administrator chooses where each runs and sees where it
// does.

use noflex_storage::domain::InferenceDevice;

/// One kind of model the server runs, registered by whatever runs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Workload {
    /// Stable, stored with the administrator's choice: `search`, `photos.faces`.
    pub id: &'static str,
    /// For people: "Search".
    pub label: &'static str,
    /// What it does, in a sentence.
    pub description: &'static str,
    pub needs: Needs,
}

/// What a model needs of the hardware it runs on, declared by whatever runs
/// it: a workload for all its models, a plugin's manifest for its own, or a
/// single call. Where several declare, the stricter of each wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Needs {
    /// A GPU only: on the CPU it would be too slow to be worth running, so
    /// without one it doesn't run at all.
    pub gpu_only: bool,
    /// Free memory, in bytes, on whatever runs it: a discrete GPU's VRAM, or
    /// the system's RAM for the CPU, an integrated GPU and an NPU, which share
    /// it. 0 asks for nothing.
    pub min_memory: u64,
    /// The precision the model was exported in, where a provider would lower
    /// it for speed: OpenVINO's built-in provider runs a GPU at f16 unless
    /// asked not to.
    pub full_precision: bool,
    /// It's only ever given one input at a time, so its graph's `batch`
    /// dimension can be fixed at 1 and the shapes that hang on it worked out
    /// at load.
    pub one_at_a_time: bool,
}

pub const GIB: u64 = 1 << 30;

impl Needs {
    /// Runs anywhere.
    pub const ANY: Needs = Needs {
        gpu_only: false,
        min_memory: 0,
        full_precision: false,
        one_at_a_time: false,
    };

    /// Runs only on a GPU.
    pub const GPU: Needs = Needs {
        gpu_only: true,
        min_memory: 0,
        full_precision: false,
        one_at_a_time: false,
    };

    /// These needs, and at least `gib` GiB free where it runs.
    pub const fn with_min_memory_gib(self, gib: u64) -> Self {
        Needs {
            min_memory: gib * GIB,
            ..self
        }
    }

    /// These needs, for a model that's only ever given one input at a time.
    pub const fn one_at_a_time(self) -> Self {
        Needs {
            one_at_a_time: true,
            ..self
        }
    }

    /// The stricter of `self` and `other` in each respect.
    pub fn and(self, other: Needs) -> Self {
        Needs {
            gpu_only: self.gpu_only || other.gpu_only,
            min_memory: self.min_memory.max(other.min_memory),
            full_precision: self.full_precision || other.full_precision,
            one_at_a_time: self.one_at_a_time || other.one_at_a_time,
        }
    }

    /// Whether `device` is one a workload with these needs may be set to.
    pub fn allows(self, device: InferenceDevice) -> bool {
        !self.gpu_only || matches!(device, InferenceDevice::Gpu | InferenceDevice::Auto)
    }

    /// Where it runs unless configured otherwise: the CPU, which every host
    /// has and whose results never surprise, unless the CPU won't do.
    pub fn default_device(self) -> InferenceDevice {
        if self.gpu_only {
            InferenceDevice::Gpu
        } else {
            InferenceDevice::Cpu
        }
    }

    /// Whether `free` bytes are enough; an amount nobody could measure is
    /// taken as enough, and the runtime fails the load if it isn't.
    pub fn fits(self, free: Option<u64>) -> bool {
        self.min_memory == 0 || free.is_none_or(|free| free >= self.min_memory)
    }
}

/// `bytes` for people: "7.5 GB".
pub fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / GIB as f64)
}

/// Where a workload's models last loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InUse {
    /// The provider: "TensorRT for RTX", "WebGPU", "CPU".
    pub backend: String,
    /// The device it drives, when that's more than the provider says: "NVIDIA
    /// GeForce RTX 4090".
    pub hardware: Option<String>,
    /// It asked for an accelerator and got the CPU.
    pub fell_back: bool,
}

impl std::fmt::Display for InUse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.hardware {
            Some(hardware) => write!(f, "{} on {hardware}", self.backend),
            None => f.write_str(&self.backend),
        }
    }
}

/// A workload as an administrator sees it.
#[derive(Debug, Clone)]
pub struct WorkloadStatus {
    pub workload: Workload,
    /// Where it's set to run.
    pub device: InferenceDevice,
    /// Where it runs unless an administrator chose otherwise.
    pub default_device: InferenceDevice,
    /// Where its models last loaded, or `None` before any has.
    pub in_use: Option<InUse>,
    /// Why its last load failed, when it did: a GPU-only workload with no GPU.
    pub error: Option<String>,
}

/// Why a workload's device couldn't be set.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum WorkloadError {
    #[error("no workload is called `{0}`")]
    Unknown(String),
    #[error("{0} runs only on a GPU")]
    NeedsGpu(&'static str),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gpu_workload_takes_only_a_gpu_and_starts_on_one() {
        assert!(Needs::GPU.allows(InferenceDevice::Gpu));
        assert!(Needs::GPU.allows(InferenceDevice::Auto));
        assert!(!Needs::GPU.allows(InferenceDevice::Cpu));
        assert!(!Needs::GPU.allows(InferenceDevice::Npu));
        assert_eq!(Needs::GPU.default_device(), InferenceDevice::Gpu);
        assert_eq!(Needs::ANY.default_device(), InferenceDevice::Cpu);
        assert!(Needs::ANY.allows(InferenceDevice::Npu));
    }

    #[test]
    fn needs_combine_to_the_stricter_and_memory_must_fit() {
        let eight = Needs::ANY.with_min_memory_gib(8);
        let precise = Needs {
            full_precision: true,
            ..Needs::GPU.with_min_memory_gib(4)
        };
        let both = eight.and(precise);
        assert!(both.gpu_only && both.full_precision);
        assert_eq!(both.min_memory, 8 * GIB);
        assert!(eight.fits(Some(8 * GIB)));
        assert!(!eight.fits(Some(8 * GIB - 1)));
        assert!(eight.fits(None));
        assert!(Needs::ANY.fits(Some(0)));
        assert_eq!(gigabytes(3 * GIB / 2), "1.5 GB");
    }
}
