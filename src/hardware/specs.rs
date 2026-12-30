use crate::native::{registry, win32};
use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineSpecs {
    pub laptop_name: String,
    pub laptop_details: String,
    pub cpu_name: String,
    pub gpu_name: String,
    pub ram_gb: Option<u32>,
    pub vram_gb: Option<u32>,
    pub storage_text: Option<String>,
    pub has_discrete_gpu: bool,
}

fn clean_name(raw: &str) -> String {
    raw.replace("(R)", "")
        .replace("(r)", "")
        .replace("(TM)", "")
        .replace("(tm)", "")
        .replace("CPU", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn read_cpu_name() -> String {
    registry::read_hklm_string(
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
    .map(|s| clean_name(s.trim()))
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| "Processor".into())
}

fn bytes_to_vram_gb(bytes: u64) -> Option<u32> {
    if bytes > 0 {
        Some(
            ((bytes as f64) / (1024.0 * 1024.0 * 1024.0))
                .round()
                .max(1.0) as u32,
        )
    } else {
        None
    }
}

fn select_best_gpu<'a>(
    candidates: impl IntoIterator<Item = (&'a str, u64)>,
) -> (String, Option<u32>, bool) {
    let mut best_name: Option<String> = None;
    let mut best_vram: u64 = 0;
    let mut has_discrete = false;

    for (desc, qw) in candidates {
        if desc.trim().is_empty() || desc.to_ascii_lowercase().contains("virtual") {
            continue;
        }
        let lower = desc.to_ascii_lowercase();
        let is_discrete = lower.contains("nvidia") || lower.contains("radeon");
        if is_discrete {
            has_discrete = true;
        }
        if best_name.is_none() || is_discrete || qw > best_vram {
            best_name = Some(clean_name(desc));
            if qw > 0 {
                best_vram = qw;
            }
            if is_discrete && qw > 0 {
                break;
            }
        }
    }

    (
        best_name.unwrap_or_else(|| "Graphics".into()),
        bytes_to_vram_gb(best_vram),
        has_discrete,
    )
}

fn read_gpu_and_vram() -> (String, Option<u32>, bool) {
    let class_key = r"SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let mut items: Vec<(String, u64)> = Vec::new();
    for sub in registry::list_hklm_subkeys(class_key) {
        if !sub.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        let adapter_key = format!(r"{class_key}\{sub}");
        let Some(desc) = registry::read_hklm_string(&adapter_key, "DriverDesc") else {
            continue;
        };
        let qw =
            registry::read_hklm_qword_or_bytes(&adapter_key, "HardwareInformation.qwMemorySize")
                .unwrap_or(0);
        items.push((desc, qw));
    }
    select_best_gpu(items.iter().map(|(d, q)| (d.as_str(), *q)))
}

fn format_laptop_identity(
    family: Option<&str>,
    product: Option<&str>,
    version: Option<&str>,
    fallback_name: &str,
) -> (String, String) {
    let family = family.map(str::trim).filter(|s| !s.is_empty());
    let product = product.map(str::trim).filter(|s| !s.is_empty());
    let version = version.map(str::trim).filter(|s| !s.is_empty());

    let name = family.or(product).unwrap_or(fallback_name).to_string();
    let mut parts = Vec::new();
    if let Some(p) = product {
        parts.push(p.to_string());
    }
    if let Some(v) = version {
        parts.push(format!("BIOS {v}"));
    }
    (name, parts.join(" · "))
}

fn read_laptop_identity() -> (String, String) {
    let bios_key = r"HARDWARE\DESCRIPTION\System\BIOS";
    let family = registry::read_hklm_string(bios_key, "SystemFamily");
    let product = registry::read_hklm_string(bios_key, "SystemProductName");
    let version = registry::read_hklm_string(bios_key, "BIOSVersion");
    let fallback = crate::hardware::vendor::LaptopVendor::detect().default_laptop_name();
    format_laptop_identity(
        family.as_deref(),
        product.as_deref(),
        version.as_deref(),
        fallback,
    )
}

pub fn read_specs() -> MachineSpecs {
    static CACHED: std::sync::OnceLock<MachineSpecs> = std::sync::OnceLock::new();
    CACHED
        .get_or_init(|| {
            let (laptop_name, laptop_details) = read_laptop_identity();
            let cpu_name = read_cpu_name();
            let (gpu_name, vram_gb, has_discrete_gpu) = read_gpu_and_vram();
            let ram_gb = win32::total_ram_gb();
            let storage_text = win32::total_fixed_storage_text();

            MachineSpecs {
                laptop_name,
                laptop_details,
                cpu_name,
                gpu_name,
                ram_gb,
                vram_gb,
                storage_text,
                has_discrete_gpu,
            }
        })
        .clone()
}

pub fn read_gpu_temp() -> Option<u32> {
    win32::read_nvidia_gpu_temp().map(|t| t.max(0) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_hardware_names_and_formats_vram() {
        assert_eq!(
            clean_name("Intel(R) Core(TM) Ultra 7 155H CPU  "),
            "Intel Core Ultra 7 155H"
        );
        assert_eq!(bytes_to_vram_gb(0), None);
        assert_eq!(bytes_to_vram_gb(256 * 1024 * 1024), Some(1));
        assert_eq!(bytes_to_vram_gb(8 * 1024 * 1024 * 1024), Some(8));
    }

    #[test]
    fn selects_discrete_gpu_and_ignores_virtual_adapters() {
        let (name, vram, disc) = select_best_gpu([
            ("Microsoft Virtual Display Adapter", 0),
            ("Intel(R) Arc(TM) Graphics", 1024 * 1024 * 1024),
            ("NVIDIA GeForce RTX 4060 Laptop GPU", 8 * 1024 * 1024 * 1024),
        ]);
        assert_eq!(name, "NVIDIA GeForce RTX 4060 Laptop GPU");
        assert_eq!(vram, Some(8));
        assert!(disc);

        let (igpu, _, igpu_disc) = select_best_gpu([("Virtual HID Monitor", 0), ("", 0)]);
        assert_eq!(igpu, "Graphics");
        assert!(!igpu_disc);
    }

    #[test]
    fn formats_laptop_identity_with_fallbacks() {
        let (n, d) = format_laptop_identity(
            Some(" MagicBook Pro 16 "),
            Some("DRA-XX"),
            Some("1.09"),
            "HONOR MagicBook",
        );
        assert_eq!(n, "MagicBook Pro 16");
        assert_eq!(d, "DRA-XX · BIOS 1.09");

        let (n2, d2) = format_laptop_identity(None, Some("NMH-WXX9"), None, "HONOR MagicBook");
        assert_eq!(n2, "NMH-WXX9");
        assert_eq!(d2, "NMH-WXX9");
    }
}
