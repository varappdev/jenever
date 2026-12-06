//! Finding a dedicated GPU and telling Wine's graphics stack to use it.
//!
//! GPUs are read from `/sys/class/drm` rather than by asking Vulkan, so
//! looking does not wake a sleeping dedicated GPU or load any drivers.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const NVIDIA: u16 = 0x10de;
const AMD: u16 = 0x1002;
const INTEL: u16 = 0x8086;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    /// PCI address, such as `0000:01:00.0`.
    pub pci: String,
    pub vendor: u16,
    pub device: u16,
    /// The kernel driver: `nvidia`, `amdgpu`, `i915`, `xe`, `nouveau`…
    pub driver: String,
    /// Dedicated VRAM in bytes, where the driver says (amdgpu).
    vram: Option<u64>,
    /// The name from `pci.ids`, or the vendor and IDs.
    pub name: String,
}

impl Gpu {
    /// The environment that makes OpenGL and Vulkan pick this GPU.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        // Mesa's device-select layer orders every Vulkan driver's devices,
        // NVIDIA's included, so this one comes first for DXVK and Wine.
        let mut env = vec![(
            "MESA_VK_DEVICE_SELECT",
            format!("{:04x}:{:04x}", self.vendor, self.device),
        )];
        if self.driver == "nvidia" {
            // PRIME render offload with NVIDIA's own driver.
            env.extend([
                ("__NV_PRIME_RENDER_OFFLOAD", "1".into()),
                ("__VK_LAYER_NV_optimus", "NVIDIA_only".into()),
                ("__GLX_VENDOR_LIBRARY_NAME", "nvidia".into()),
            ]);
        } else {
            // Mesa: amdgpu, Intel Arc, nouveau.
            env.push((
                "DRI_PRIME",
                format!("pci-{}", self.pci.replace([':', '.'], "_")),
            ));
        }
        env
    }

    /// How strongly this looks like a dedicated GPU; higher wins.
    fn rank(&self) -> u8 {
        match self.vendor {
            NVIDIA => 3,
            // Intel's integrated GPUs sit on the root bus (00:02.0); Arc
            // cards are behind a PCIe port.
            INTEL if !self.pci.contains(":00:") => 2,
            AMD => 1,
            _ => 0,
        }
    }
}

/// The dedicated GPU, if this system has one beside another GPU. Found
/// once and remembered.
pub fn dedicated() -> Option<&'static Gpu> {
    static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
    GPU.get_or_init(|| pick(scan(Path::new("/sys/class/drm"))))
        .as_ref()
}

/// The GPU to prefer when there is more than one: NVIDIA, then Intel Arc,
/// then AMD with the most VRAM. An integrated Intel GPU is never picked,
/// and an AMD GPU only over an integrated Intel one or a smaller AMD one
/// (an APU). With a single GPU there is nothing to choose.
fn pick(gpus: Vec<Gpu>) -> Option<Gpu> {
    if gpus.len() < 2 {
        return None;
    }
    let best = gpus
        .iter()
        .max_by_key(|g| (g.rank(), g.vram.unwrap_or(0)))?;
    let beats_all = gpus
        .iter()
        .filter(|g| g.pci != best.pci)
        .all(|g| (g.rank(), g.vram.unwrap_or(0)) < (best.rank(), best.vram.unwrap_or(0)));
    // Two GPUs that look alike (say two AMD ones with no VRAM figures)
    // give no reason to prefer either.
    (best.rank() > 0 && beats_all).then(|| best.clone())
}

/// Every GPU with a DRM card, one entry per PCI device.
fn scan(drm: &Path) -> Vec<Gpu> {
    let mut gpus: Vec<Gpu> = Vec::new();
    let Ok(entries) = std::fs::read_dir(drm) else {
        return gpus;
    };
    let mut cards: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("card") && !n.contains('-'))
        })
        .collect();
    cards.sort();
    for card in cards {
        let device = card.join("device");
        let Some(gpu) = read_gpu(&device) else {
            continue;
        };
        if !gpus.iter().any(|g| g.pci == gpu.pci) {
            gpus.push(gpu);
        }
    }
    gpus
}

fn read_gpu(device: &Path) -> Option<Gpu> {
    let hex = |name: &str| -> Option<u16> {
        let text = std::fs::read_to_string(device.join(name)).ok()?;
        u16::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
    };
    let link_name = |p: PathBuf| -> Option<String> {
        Some(
            std::fs::canonicalize(p)
                .ok()?
                .file_name()?
                .to_str()?
                .to_owned(),
        )
    };
    let vendor = hex("vendor")?;
    let device_id = hex("device")?;
    let pci = link_name(device.to_path_buf())?;
    let driver = link_name(device.join("driver")).unwrap_or_default();
    let vram = std::fs::read_to_string(device.join("mem_info_vram_total"))
        .ok()
        .and_then(|t| t.trim().parse().ok());
    let name = pci_name(vendor, device_id).unwrap_or_else(|| {
        let v = match vendor {
            NVIDIA => "NVIDIA",
            AMD => "AMD",
            INTEL => "Intel",
            _ => "GPU",
        };
        format!("{v} {vendor:04x}:{device_id:04x}")
    });
    Some(Gpu {
        pci,
        vendor,
        device: device_id,
        driver,
        vram,
        name,
    })
}

/// The device's name from the system's PCI ID database.
fn pci_name(vendor: u16, device: u16) -> Option<String> {
    let db = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"]
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())?;
    lookup(&db, vendor, device)
}

fn lookup(db: &str, vendor: u16, device: u16) -> Option<String> {
    let vendor_prefix = format!("{vendor:04x}  ");
    let device_prefix = format!("\t{device:04x}  ");
    let mut lines = db.lines().skip_while(|l| !l.starts_with(&vendor_prefix));
    lines.next()?;
    lines
        .take_while(|l| l.starts_with('\t') || l.starts_with('#') || l.is_empty())
        .find_map(|l| l.strip_prefix(&device_prefix))
        .map(|name| name.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(pci: &str, vendor: u16, driver: &str, vram: Option<u64>) -> Gpu {
        Gpu {
            pci: pci.into(),
            vendor,
            device: 0x1234,
            driver: driver.into(),
            vram,
            name: String::new(),
        }
    }

    #[test]
    fn picks_nvidia_over_intel() {
        let picked = pick(vec![
            gpu("0000:00:02.0", INTEL, "i915", None),
            gpu("0000:01:00.0", NVIDIA, "nvidia", None),
        ]);
        assert_eq!(picked.unwrap().driver, "nvidia");
    }

    #[test]
    fn picks_nvidia_over_ryzen_apu() {
        let picked = pick(vec![
            gpu("0000:01:00.0", NVIDIA, "nvidia", None),
            gpu("0000:05:00.0", AMD, "amdgpu", Some(512 << 20)),
        ]);
        assert_eq!(picked.unwrap().vendor, NVIDIA);
    }

    #[test]
    fn picks_amd_over_intel_and_larger_amd_over_apu() {
        let picked = pick(vec![
            gpu("0000:00:02.0", INTEL, "i915", None),
            gpu("0000:03:00.0", AMD, "amdgpu", Some(8 << 30)),
        ]);
        assert_eq!(picked.unwrap().vendor, AMD);
        let picked = pick(vec![
            gpu("0000:c5:00.0", AMD, "amdgpu", Some(512 << 20)),
            gpu("0000:03:00.0", AMD, "amdgpu", Some(8 << 30)),
        ]);
        assert_eq!(picked.unwrap().pci, "0000:03:00.0");
    }

    #[test]
    fn picks_intel_arc_over_integrated() {
        let picked = pick(vec![
            gpu("0000:00:02.0", INTEL, "i915", None),
            gpu("0000:03:00.0", INTEL, "xe", None),
        ]);
        assert_eq!(picked.unwrap().pci, "0000:03:00.0");
    }

    #[test]
    fn nothing_to_pick_from_one_gpu_or_a_tie() {
        assert!(pick(vec![gpu("0000:01:00.0", NVIDIA, "nvidia", None)]).is_none());
        assert!(
            pick(vec![
                gpu("0000:00:02.0", INTEL, "i915", None),
                gpu("0000:00:03.0", 0x1af4, "virtio-pci", None),
            ])
            .is_none()
        );
    }

    #[test]
    fn mesa_env_names_the_pci_slot() {
        let env = gpu("0000:03:00.0", AMD, "amdgpu", None).env();
        assert!(env.contains(&("DRI_PRIME", "pci-0000_03_00_0".into())));
        assert!(env.contains(&("MESA_VK_DEVICE_SELECT", "1002:1234".into())));
    }

    #[test]
    fn looks_up_names() {
        let db = "# comment\n10de  NVIDIA Corporation\n\t1fbc  TU117M [GeForce GTX 1650 Mobile]\n\t\t1028 0a3e  Sub\n8086  Intel\n\t1fbc  Wrong\n";
        assert_eq!(
            lookup(db, 0x10de, 0x1fbc).as_deref(),
            Some("TU117M [GeForce GTX 1650 Mobile]")
        );
        assert_eq!(lookup(db, 0x10de, 0x0001), None);
    }
}
