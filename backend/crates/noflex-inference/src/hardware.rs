// SPDX-License-Identifier: AGPL-3.0-only
//
// The GPUs and NPUs a host has, whether or not anything can drive them yet: ONNX
// Runtime lists a device only once a provider for it is loaded, and an
// administrator choosing a pack needs to know what's there before one is.

use std::{collections::BTreeMap, ffi::CStr, path::Path};

/// The kinds of accelerator a model can run on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeviceKind {
    Gpu,
    Npu,
}

/// Who made a device, from its PCI vendor ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Apple,
    Qualcomm,
    Other,
}

impl Vendor {
    pub fn from_pci(id: u32) -> Self {
        match id {
            0x10de => Vendor::Nvidia,
            0x1002 | 0x1022 => Vendor::Amd,
            0x8086 => Vendor::Intel,
            0x106b => Vendor::Apple,
            // Qualcomm's PCI ID, and the ACPI one Windows on Arm reports.
            0x5143 | 0x4d4f_4351 => Vendor::Qualcomm,
            _ => Vendor::Other,
        }
    }

    /// As a pack names its vendors.
    pub fn key(self) -> &'static str {
        match self {
            Vendor::Nvidia => "nvidia",
            Vendor::Amd => "amd",
            Vendor::Intel => "intel",
            Vendor::Apple => "apple",
            Vendor::Qualcomm => "qualcomm",
            Vendor::Other => "other",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Vendor::Nvidia => "NVIDIA",
            Vendor::Amd => "AMD",
            Vendor::Intel => "Intel",
            Vendor::Apple => "Apple",
            Vendor::Qualcomm => "Qualcomm",
            Vendor::Other => "Other",
        }
    }
}

/// One accelerator in the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hardware {
    pub kind: DeviceKind,
    pub vendor: Vendor,
    /// Its model, where the driver says: "NVIDIA GeForce RTX 4090".
    pub model: Option<String>,
    /// A card of its own rather than part of the processor; `None` when
    /// nothing says.
    pub discrete: Option<bool>,
    /// Its PCI address, `0000:41:00.0`, which tells two of a kind apart.
    pub location: Option<String>,
    /// Its own memory, for a discrete GPU whose driver says; the rest share
    /// the system's.
    pub memory: Option<Memory>,
    /// The providers that can drive it now, best first.
    pub backends: Vec<String>,
}

/// A device's memory, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    pub total: u64,
    pub free: u64,
}

impl Hardware {
    /// "NVIDIA GeForce RTX 4090", or "Intel GPU" when the model isn't known.
    pub fn label(&self) -> String {
        self.model.clone().unwrap_or_else(|| {
            let kind = match self.kind {
                DeviceKind::Gpu => "GPU",
                DeviceKind::Npu => "NPU",
            };
            format!("{} {kind}", self.vendor.name())
        })
    }
}

/// What ONNX Runtime says of one hardware device, read through its C API: ort
/// wraps the type and vendor name, but not the vendor ID or the metadata that
/// carries the PCI address and whether it's discrete.
#[derive(Debug, Clone, Default)]
pub(crate) struct OrtHardware {
    pub vendor_id: u32,
    pub metadata: BTreeMap<String, String>,
}

pub(crate) fn ort_hardware(device: &ort::device::HardwareDevice<'_>) -> OrtHardware {
    use ort::AsPointer;
    let api = ort::api();
    let ptr = device.ptr();
    // SAFETY: `ptr` is a live OrtHardwareDevice owned by the environment, which
    // outlives `device`; these accessors only read it. The key-value pairs it
    // returns are owned by the device and valid as long as it is, and are
    // copied out before returning.
    unsafe {
        let vendor_id = (api.HardwareDevice_VendorId)(ptr);
        let pairs = (api.HardwareDevice_Metadata)(ptr);
        let mut metadata = BTreeMap::new();
        if !pairs.is_null() {
            let mut keys = std::ptr::null();
            let mut values = std::ptr::null();
            let mut len = 0usize;
            (api.GetKeyValuePairs)(pairs, &mut keys, &mut values, &mut len);
            if !keys.is_null() && !values.is_null() {
                for i in 0..len {
                    let key = *keys.add(i);
                    let value = *values.add(i);
                    if key.is_null() || value.is_null() {
                        continue;
                    }
                    metadata.insert(
                        CStr::from_ptr(key).to_string_lossy().into_owned(),
                        CStr::from_ptr(value).to_string_lossy().into_owned(),
                    );
                }
            }
        }
        OrtHardware {
            vendor_id,
            metadata,
        }
    }
}

impl OrtHardware {
    pub fn location(&self) -> Option<String> {
        self.metadata
            .get("pci_bus_id")
            .map(|bus| bus.to_ascii_lowercase())
    }

    pub fn discrete(&self) -> Option<bool> {
        self.metadata.get("Discrete").map(|v| v == "1")
    }

    /// Windows describes the device itself.
    pub fn description(&self) -> Option<String> {
        self.metadata
            .get("Description")
            .filter(|d| !d.is_empty())
            .cloned()
    }
}

/// The accelerators the PCI bus has, on Linux. Elsewhere, ONNX Runtime's own
/// discovery is all there is.
pub(crate) fn scan() -> Vec<Hardware> {
    if cfg!(target_os = "linux") {
        scan_pci(Path::new("/sys/bus/pci/devices"))
    } else {
        Vec::new()
    }
}

fn scan_pci(root: &Path) -> Vec<Hardware> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<Hardware> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| pci_device(&entry.path()))
        .collect();
    found.sort_by(|a, b| a.location.cmp(&b.location));
    found
}

fn pci_device(dir: &Path) -> Option<Hardware> {
    let read_hex = |name: &str| {
        let text = std::fs::read_to_string(dir.join(name)).ok()?;
        u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
    };
    let class = read_hex("class")?;
    let vendor = Vendor::from_pci(read_hex("vendor")?);
    let driver = std::fs::read_link(dir.join("driver"))
        .ok()
        .and_then(|link| link.file_name().map(|n| n.to_string_lossy().into_owned()));
    let kind = match (class >> 16, driver.as_deref()) {
        // Display controllers: VGA, 3D, other.
        (0x03, _) => DeviceKind::Gpu,
        // Processing accelerators: Intel's NPU.
        (0x12, _) => DeviceKind::Npu,
        // AMD's XDNA NPU calls itself a signal processing controller.
        (_, Some("amdxdna")) => DeviceKind::Npu,
        _ => return None,
    };
    // A server board's management controller draws a console and isn't a GPU
    // anyone would run a model on.
    if vendor == Vendor::Other {
        return None;
    }
    let location = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase());
    Some(Hardware {
        kind,
        vendor,
        model: location
            .as_deref()
            .and_then(|location| model_name(dir, vendor, location)),
        // An Intel GPU on the root bus is the processor's own.
        discrete: (vendor == Vendor::Intel && kind == DeviceKind::Gpu).then(|| {
            location
                .as_deref()
                .is_some_and(|l| !l.ends_with(":00:02.0"))
        }),
        memory: location
            .as_deref()
            .and_then(|location| device_memory(vendor, location)),
        location,
        backends: Vec::new(),
    })
}

/// Where a model would run, for what it can spare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MemoryPool {
    /// A discrete GPU's own memory.
    Device { vendor: Vendor, location: String },
    /// The system's: the CPU's, and an integrated GPU's or NPU's.
    System,
    /// Nobody can say: a provider that picks its own device.
    Unknown,
}

impl MemoryPool {
    /// Bytes free now, where that can be read.
    pub fn free(&self) -> Option<u64> {
        match self {
            MemoryPool::Device { vendor, location } => {
                device_memory(*vendor, location).map(|m| m.free)
            }
            MemoryPool::System => Some(system_available()),
            MemoryPool::Unknown => None,
        }
    }
}

pub(crate) fn system_available() -> u64 {
    match sysinfo::System::new() {
        Ok(mut system) => {
            system.refresh_memory();
            system.available_memory()
        }
        // Nothing to measure by: take it as plenty, and let a load that
        // doesn't fit fail as it would.
        Err(_) => u64::MAX,
    }
}

/// A discrete GPU's memory, from its driver: AMD's in sysfs, NVIDIA's
/// through NVML. Intel's isn't published where a service can read it.
pub(crate) fn device_memory(vendor: Vendor, location: &str) -> Option<Memory> {
    match vendor {
        Vendor::Amd => {
            let dir = Path::new("/sys/bus/pci/devices").join(location);
            let read = |name: &str| -> Option<u64> {
                std::fs::read_to_string(dir.join(name))
                    .ok()?
                    .trim()
                    .parse()
                    .ok()
            };
            let total = read("mem_info_vram_total")?;
            let used = read("mem_info_vram_used").unwrap_or(0);
            Some(Memory {
                total,
                free: total.saturating_sub(used),
            })
        }
        Vendor::Nvidia => nvml::memory(location),
        _ => None,
    }
}

/// Just enough of NVIDIA's management library to read a GPU's memory. It
/// comes with the driver, so a host without it has no NVIDIA GPU to ask about.
mod nvml {
    use std::{
        ffi::{CString, c_char, c_void},
        sync::OnceLock,
    };

    use super::Memory;

    #[repr(C)]
    #[derive(Default)]
    struct NvmlMemory {
        total: u64,
        free: u64,
        used: u64,
    }

    struct Nvml {
        by_bus: unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> i32,
        memory: unsafe extern "C" fn(*mut c_void, *mut NvmlMemory) -> i32,
    }

    fn nvml() -> Option<&'static Nvml> {
        static NVML: OnceLock<Option<Nvml>> = OnceLock::new();
        NVML.get_or_init(|| {
            let names: &[&str] = if cfg!(windows) {
                &["nvml.dll"]
            } else {
                // NixOS keeps the driver's libraries out of the loader's path.
                &[
                    "libnvidia-ml.so.1",
                    "/run/opengl-driver/lib/libnvidia-ml.so.1",
                ]
            };
            // SAFETY: NVML is the driver's own library; loading it runs nothing
            // but its initializers, and the symbols are NVML's documented C API
            // with these signatures.
            unsafe {
                let library = names
                    .iter()
                    .find_map(|name| libloading::Library::new(*name).ok())?;
                let init: libloading::Symbol<'_, unsafe extern "C" fn() -> i32> =
                    library.get(b"nvmlInit_v2").ok()?;
                if init() != 0 {
                    return None;
                }
                let nvml = Nvml {
                    by_bus: *library.get(b"nvmlDeviceGetHandleByPciBusId_v2").ok()?,
                    memory: *library.get(b"nvmlDeviceGetMemoryInfo").ok()?,
                };
                // Initialized for the life of the process.
                std::mem::forget(library);
                Some(nvml)
            }
        })
        .as_ref()
    }

    pub(super) fn memory(location: &str) -> Option<Memory> {
        let nvml = nvml()?;
        let bus = CString::new(location).ok()?;
        let mut device = std::ptr::null_mut();
        let mut memory = NvmlMemory::default();
        // SAFETY: `bus` is a NUL-terminated string and both out-pointers point
        // at live locals NVML fills in.
        unsafe {
            if (nvml.by_bus)(bus.as_ptr(), &mut device) != 0
                || (nvml.memory)(device, &mut memory) != 0
            {
                return None;
            }
        }
        Some(Memory {
            total: memory.total,
            free: memory.free,
        })
    }
}

/// The model's name where its driver publishes one.
fn model_name(dir: &Path, vendor: Vendor, location: &str) -> Option<String> {
    let text = match vendor {
        Vendor::Nvidia => {
            let info = std::fs::read_to_string(
                Path::new("/proc/driver/nvidia/gpus")
                    .join(location)
                    .join("information"),
            )
            .ok()?;
            info.lines()
                .find_map(|line| line.strip_prefix("Model:"))
                .map(str::to_string)?
        }
        Vendor::Amd => std::fs::read_to_string(dir.join("product_name")).ok()?,
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(root: &Path, address: &str, class: &str, vendor: &str) {
        let dir = root.join(address);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("class"), format!("{class}\n")).unwrap();
        std::fs::write(dir.join("vendor"), format!("{vendor}\n")).unwrap();
    }

    #[test]
    fn the_pci_scan_keeps_gpus_and_npus_of_known_vendors() {
        let root = tempfile::tempdir().unwrap();
        device(root.path(), "0000:00:02.0", "0x030000", "0x8086");
        device(root.path(), "0000:03:00.0", "0x030000", "0x8086");
        device(root.path(), "0000:00:0b.0", "0x120000", "0x8086");
        device(root.path(), "0000:41:00.0", "0x030000", "0x10de");
        device(root.path(), "0000:05:00.0", "0x030000", "0x1a03");
        device(root.path(), "0000:06:00.0", "0x020000", "0x8086");
        let found = scan_pci(root.path());
        let summary: Vec<_> = found
            .iter()
            .map(|h| (h.location.clone().unwrap(), h.kind, h.vendor, h.discrete))
            .collect();
        assert_eq!(
            summary,
            [
                (
                    "0000:00:02.0".into(),
                    DeviceKind::Gpu,
                    Vendor::Intel,
                    Some(false)
                ),
                ("0000:00:0b.0".into(), DeviceKind::Npu, Vendor::Intel, None),
                (
                    "0000:03:00.0".into(),
                    DeviceKind::Gpu,
                    Vendor::Intel,
                    Some(true)
                ),
                ("0000:41:00.0".into(), DeviceKind::Gpu, Vendor::Nvidia, None),
            ]
        );
        assert_eq!(found[0].label(), "Intel GPU");
    }
}
