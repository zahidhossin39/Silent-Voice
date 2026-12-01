use serde::Serialize;
use sysinfo::{Disks, System};

#[derive(Serialize, Clone, Debug)]
pub struct HardwareInfo {
    pub cpu_brand: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub total_ram_gb: f64,
    pub available_ram_gb: f64,
    pub has_avx2: bool,
    pub has_avx512: bool,
    pub gpu_vendor: Option<String>,
    pub gpu_name: Option<String>,
    pub gpu_vram_gb: Option<f64>,
    pub free_disk_gb: f64,
    pub os: String,
}

fn detect_avx2() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        return std::arch::is_x86_feature_detected!("avx2");
    }
    #[allow(unreachable_code)]
    false
}

fn detect_avx512() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        return std::arch::is_x86_feature_detected!("avx512f");
    }
    #[allow(unreachable_code)]
    false
}

const BYTES_PER_GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Cached: this sits on the per-dictation path via `resolve_thread_count`, and
/// building a `System` snapshot walks every process on the machine. The core
/// count cannot change while the app runs, so pay for it once.
pub fn physical_core_count() -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CORES.get_or_init(|| {
        let sys = System::new_all();
        sys.physical_core_count().unwrap_or_else(|| sys.cpus().len())
    })
}

/// Cached logical (hyperthreaded) processor count. Also on the per-dictation
/// path via resolve_thread_count, so compute it once.
pub fn logical_core_count() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
    })
}

pub fn detect() -> HardwareInfo {
    // new_all() already loads everything; a second refresh_all() doubled the cost.
    let sys = System::new_all();

    let cpu_brand = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .unwrap_or_else(|| "Unknown CPU".to_string());

    let physical_cores = physical_core_count();
    let logical_cores = sys.cpus().len();

    let total_ram_gb = sys.total_memory() as f64 / BYTES_PER_GB;
    // sysinfo reports 0 available on some macOS versions; fall back to total − used.
    let available = match sys.available_memory() {
        0 => sys.total_memory().saturating_sub(sys.used_memory()),
        n => n,
    };
    let available_ram_gb = available as f64 / BYTES_PER_GB;

    // Free space on the disk holding the executable (fallback: largest disk).
    let disks = Disks::new_with_refreshed_list();
    let free_disk_gb = disks
        .iter()
        .map(|d| d.available_space())
        .max()
        .unwrap_or(0) as f64
        / BYTES_PER_GB;

    let (gpu_vendor, gpu_name, gpu_vram_gb) = detect_gpu();

    HardwareInfo {
        cpu_brand,
        physical_cores,
        logical_cores,
        total_ram_gb,
        available_ram_gb,
        has_avx2: detect_avx2(),
        has_avx512: detect_avx512(),
        gpu_vendor,
        gpu_name,
        gpu_vram_gb,
        free_disk_gb,
        os: format!(
            "{} {}",
            System::name().unwrap_or_else(|| "OS".into()),
            System::os_version().unwrap_or_default()
        ),
    }
}

/// A hardware-matched recommendation the UI can offer to apply. It never
/// touches the STT model file directly (that would force a download) — `stt_size`
/// is a hint the UI can surface; the concrete toggles are safe to apply as-is.
#[derive(Serialize, Clone, Debug)]
pub struct DeviceRecommendation {
    pub tier: String,     // "low" | "balanced" | "high"
    pub stt_size: String, // "tiny" | "base" | "small" | "large" — advisory hint
    pub high_performance: bool,
    pub performance_threads: u32, // 0 = auto (all cores)
    pub coedit_enabled: bool,     // heavy grammar pass — off on weak machines
    pub use_gpu: bool,
    pub reason: String,
}

/// Map detected hardware to a sensible default profile. Thresholds follow the
/// cross-device research: a weak CPU/low RAM prioritises responsiveness (small
/// STT, no heavy grammar); a strong CPU or a real discrete GPU unlocks quality.
/// A usable discrete GPU = non-Intel vendor with >= 3 GB dedicated VRAM (Intel
/// entries here are integrated and not worth offloading these small models to).
/// A card strong enough that running models on it beats the CPU: NVIDIA or
/// AMD with >= 4 GB of its own memory. Weaker ones (2 GB laptop cards, Intel
/// graphics in the CPU) were slower than the CPU in testing, so they stay off.
pub fn fast_gpu(hw: &HardwareInfo) -> bool {
    hw.gpu_vram_gb.unwrap_or(0.0) >= 4.0 && matches!(hw.gpu_vendor.as_deref(), Some("NVIDIA") | Some("AMD"))
}

pub fn recommend(hw: &HardwareInfo) -> DeviceRecommendation {
    let cores = hw.physical_cores.max(1);
    let ram = hw.total_ram_gb;
    let has_dgpu = hw.gpu_vram_gb.unwrap_or(0.0) >= 3.0
        && hw
            .gpu_vendor
            .as_deref()
            .map(|v| v != "Intel")
            .unwrap_or(false);
    let use_gpu = fast_gpu(hw);

    if cores <= 4 || ram < 8.0 {
        return DeviceRecommendation {
            tier: "low".into(),
            stt_size: "base".into(),
            high_performance: false,
            performance_threads: 0,
            coedit_enabled: false,
            use_gpu,
            reason: format!(
                "{cores} cores / {ram:.0} GB RAM — keeping dictation responsive; \
                 grammar correction off by default"
            ),
        };
    }

    if (cores >= 8 && ram >= 16.0) || has_dgpu {
        return DeviceRecommendation {
            tier: "high".into(),
            stt_size: "large".into(),
            high_performance: true,
            performance_threads: 0,
            coedit_enabled: true,
            use_gpu,
            reason: format!(
                "{cores} cores / {ram:.0} GB RAM{} — full quality",
                if has_dgpu { " + discrete GPU" } else { "" }
            ),
        };
    }

    DeviceRecommendation {
        tier: "balanced".into(),
        stt_size: "small".into(),
        high_performance: false,
        performance_threads: 0,
        coedit_enabled: true,
        use_gpu,
        reason: format!("{cores} cores / {ram:.0} GB RAM — balanced quality and speed"),
    }
}

fn vendor_from_name(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if lower.contains("nvidia") {
        "NVIDIA"
    } else if lower.contains("amd") || lower.contains("radeon") {
        "AMD"
    } else if lower.contains("intel") {
        "Intel"
    } else {
        "Unknown"
    }
}

#[cfg(windows)]
fn detect_gpu() -> (Option<String>, Option<String>, Option<f64>) {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1,
    };

    unsafe {
        let factory: IDXGIFactory1 = match CreateDXGIFactory1() {
            Ok(f) => f,
            Err(_) => return (None, None, None),
        };

        let mut best: Option<(String, f64)> = None;
        let mut i = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            let adapter: IDXGIAdapter1 = adapter;
            if let Ok(desc) = adapter.GetDesc1() {
                let name = String::from_utf16_lossy(&desc.Description)
                    .trim_end_matches('\u{0}')
                    .trim()
                    .to_string();
                let vram_gb = desc.DedicatedVideoMemory as f64 / BYTES_PER_GB;
                // Prefer the adapter with the most dedicated VRAM.
                if best.as_ref().map(|(_, v)| vram_gb > *v).unwrap_or(true) {
                    best = Some((name, vram_gb));
                }
            }
            i += 1;
        }

        match best {
            Some((name, vram)) => {
                let vendor = vendor_from_name(&name);
                (Some(vendor.to_string()), Some(name), Some(vram))
            }
            None => (None, None, None),
        }
    }
}

#[cfg(target_os = "macos")]
fn detect_gpu() -> (Option<String>, Option<String>, Option<f64>) {
    std::process::Command::new("system_profiler")
        .arg("SPDisplaysDataType")
        .output()
        .ok()
        .and_then(|out| {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let name = stdout
                .lines()
                .find(|l| l.contains("Chipset Model:"))?
                .split("Chipset Model:")
                .nth(1)?
                .trim()
                .to_string();
            if name.is_empty() {
                return None;
            }
            let vendor = if name.contains("Apple") {
                "Apple"
            } else {
                vendor_from_name(&name)
            };
            // Apple Silicon has unified memory (no dedicated VRAM)
            Some((Some(vendor.to_string()), Some(name), None))
        })
        .unwrap_or((None, None, None))
}

#[cfg(target_os = "linux")]
fn detect_gpu() -> (Option<String>, Option<String>, Option<f64>) {
    std::process::Command::new("lspci")
        .output()
        .ok()
        .and_then(|out| {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let name = stdout
                .lines()
                .find(|l| l.contains("VGA compatible controller") || l.contains("3D controller"))?
                .rsplit(": ")
                .next()?
                .trim()
                .to_string();
            if name.is_empty() {
                return None;
            }
            // lspci does not report VRAM
            Some((Some(vendor_from_name(&name).to_string()), Some(name), None))
        })
        .unwrap_or((None, None, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(vendor: &str, vram: f64) -> HardwareInfo {
        HardwareInfo {
            cpu_brand: String::new(),
            physical_cores: 8,
            logical_cores: 16,
            total_ram_gb: 16.0,
            available_ram_gb: 8.0,
            has_avx2: true,
            has_avx512: false,
            gpu_vendor: Some(vendor.into()),
            gpu_name: None,
            gpu_vram_gb: Some(vram),
            free_disk_gb: 100.0,
            os: String::new(),
        }
    }

    #[test]
    fn only_a_strong_card_turns_the_gpu_on() {
        assert!(fast_gpu(&gpu("NVIDIA", 6.0)));
        assert!(fast_gpu(&gpu("AMD", 4.0)));
        assert!(!fast_gpu(&gpu("NVIDIA", 2.0)), "2 GB laptop card is slower than the CPU");
        assert!(!fast_gpu(&gpu("Intel", 0.125)), "graphics built into the CPU");
        assert!(!fast_gpu(&gpu("Intel", 8.0)));
        assert!(recommend(&gpu("NVIDIA", 8.0)).use_gpu);
        assert!(!recommend(&gpu("NVIDIA", 3.0)).use_gpu);
    }
}
