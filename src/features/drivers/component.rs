use super::{has_whole_word, InstalledDriverEntry, EXTENSION_CLASS};
use crate::i18n::t;

// The HONOR feed often supplies an internal component name in a generic
// "Other" category. Require both the component and the Windows device class
// before comparing different version branches.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Component {
    NvidiaGraphics,
    IntelWlan,
    Bluetooth,
    IntelSst,
    IntelIsh,
    Fingerprint,
    IntelPmt,
    Npu,
    IntelSerialIo,
    IntelMe,
    HonorCameraExtension,
    RealtekCamera,
    VirtualHid,
    MicrosoftEffects,
}

impl Component {
    pub(super) fn from_package(title: &str, version: &str) -> Option<Self> {
        let stem: String = title
            .split(|c: char| c.is_ascii_digit() || c == '_')
            .next()?
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let stem = stem.strip_suffix("driver").unwrap_or(&stem);
        Some(match stem {
            "nvgraphics" | "nvidiagraphics" | "nvidiageforce" | "nvidiageforcertx"
            | "nvidiageforcevga" => Self::NvidiaGraphics,
            "intelwlan" | "intelwifi" | "intelwirelesslan" => Self::IntelWlan,
            "bt" | "intelbt" | "bluetooth" | "intelbluetooth" | "intelwirelessbluetooth" => {
                Self::Bluetooth
            }
            "isst" | "intelisst" | "intelsst" | "intelsmartsoundtechnology" => Self::IntelSst,
            "ish" | "intelish" | "intelintegratedsensorhub" => Self::IntelIsh,
            "fingerprint" => Self::Fingerprint,
            "ipmt" | "intelipmt" | "intelpmt" | "intelplatformmonitoringtechnology" => {
                Self::IntelPmt
            }
            "npu" | "ivpu" | "intelvpu" | "intelnpu" | "intelaiboost" => Self::Npu,
            "serialio" | "intelserialio" => Self::IntelSerialIo,
            "csme" | "intelme" | "intelmei" | "intelmanagementengineinterface" => Self::IntelMe,
            // HONOR publishes both the Windows 10.x camera driver and its
            // independently versioned extension under the same package name.
            "honorcamera" if super::parse_version_tuple(version).first() == Some(&10) => {
                Self::RealtekCamera
            }
            "honorcamera" => Self::HonorCameraExtension,
            "vhid" | "honorvhid" => Self::VirtualHid,
            "mep" | "msftmep" | "microsofteffectpack" => Self::MicrosoftEffects,
            _ => return None,
        })
    }

    pub(super) fn matches(self, package: &str, entry: &InstalledDriverEntry) -> bool {
        let class = entry.class_guid.as_str();
        let desc = &entry.desc_lower;
        let intel = desc.contains("intel") || desc.contains("英特尔");
        let system = class == "{4d36e97d-e325-11ce-bfc1-08002be10318}";
        match self {
            Self::NvidiaGraphics => {
                class == "{4d36e968-e325-11ce-bfc1-08002be10318}"
                    && (desc.contains("nvidia") || desc.contains("geforce"))
            }
            Self::IntelWlan => {
                class == "{4d36e972-e325-11ce-bfc1-08002be10318}"
                    && intel
                    && ["wi-fi", "wifi", "wireless", "wlan"]
                        .iter()
                        .any(|s| desc.contains(s))
                    && !desc.contains("bluetooth")
                    && !desc.contains("ethernet")
            }
            Self::Bluetooth => {
                if class != "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}"
                    || !(desc.contains("bluetooth") || desc.contains("蓝牙"))
                {
                    return false;
                }
                let vendors = [
                    ("intel", intel),
                    ("realtek", desc.contains("realtek")),
                    (
                        "mediatek",
                        desc.contains("mediatek") || desc.contains("mt79"),
                    ),
                    (
                        "qualcomm",
                        desc.contains("qualcomm") || desc.contains("qcnfa"),
                    ),
                    ("broadcom", desc.contains("broadcom")),
                ];
                // Ignore Windows enumerators and peripherals in the same class as the radio.
                vendors.iter().any(|(_, present)| *present)
                    && vendors
                        .iter()
                        .all(|(vendor, present)| !package.contains(vendor) || *present)
            }
            Self::IntelSst => {
                class == "{4d36e96c-e325-11ce-bfc1-08002be10318}"
                    && intel
                    && (desc.contains("smart sound")
                        || desc.contains("智音技术")
                        || has_whole_word(desc, "sst"))
            }
            Self::IntelIsh => {
                system
                    && intel
                    && (desc.contains("integrated sensor solution")
                        || desc.contains("integrated sensor hub"))
            }
            Self::Fingerprint => {
                class == "{53d29ef7-377c-4d14-864b-eb3a85769359}"
                    && ["finger", "指纹", "biometric", "egis", "goodix"]
                        .iter()
                        .any(|word| desc.contains(word))
                    && ["egis", "goodix"]
                        .iter()
                        .all(|vendor| !package.contains(vendor) || desc.contains(vendor))
            }
            Self::IntelPmt => {
                system
                    && intel
                    && (desc.contains("platform monitoring technology")
                        || has_whole_word(desc, "pmt"))
            }
            Self::Npu => {
                class == "{f01a9d53-3ff6-48d2-9f97-c8a7004be10c}"
                    && (!(package.contains("intel") || package.contains("ivpu")) || intel)
                    && ["amd", "qualcomm"]
                        .iter()
                        .all(|vendor| !package.contains(vendor) || desc.contains(vendor))
                    && (has_whole_word(desc, "npu")
                        || intel && (desc.contains("ai boost") || has_whole_word(desc, "vpu")))
            }
            Self::IntelSerialIo => {
                system
                    && intel
                    && (desc.contains("serial io")
                        || desc.contains("serialio")
                        || desc.contains("串行 io"))
            }
            Self::IntelMe => {
                system
                    && intel
                    && (desc.contains("management engine interface")
                        || desc.contains("管理引擎接口"))
            }
            Self::HonorCameraExtension => class == EXTENSION_CLASS && desc == "honorcamera",
            Self::RealtekCamera => {
                class == "{ca3e7ab9-b4c3-4ae6-8251-579ef933890f}"
                    && desc == "realtek pc camera driver"
            }
            Self::VirtualHid => {
                class == "{ce10200c-3d93-4995-8b32-ba53ec716f73}" && desc.contains("virtual hid")
            }
            Self::MicrosoftEffects => {
                class == "{5c4c3332-344d-483c-8739-259e934c9cc8}"
                    && (desc.contains("windows studio effects")
                        || desc.contains("microsoft effect pack"))
            }
        }
    }

    fn label(self) -> String {
        match self {
            Self::NvidiaGraphics => t("NVIDIA graphics"),
            Self::IntelWlan => t("Intel Wi-Fi"),
            Self::Bluetooth => t("Bluetooth"),
            Self::IntelPmt => t("Intel platform monitoring (PMT)"),
            Self::Npu => t("Neural processor (NPU)"),
            Self::IntelSerialIo => t("Serial I/O controller"),
            Self::IntelMe => t("Intel Management Engine"),
            Self::IntelSst => t("Intel Smart Sound (SST)"),
            Self::IntelIsh => t("Intel sensor hub (ISH)"),
            Self::Fingerprint => t("Fingerprint reader"),
            Self::HonorCameraExtension | Self::RealtekCamera => t("HONOR camera"),
            Self::VirtualHid => t("Virtual input device"),
            Self::MicrosoftEffects => t("Windows Studio Effects"),
        }
    }
}

pub fn category_name(name: &str) -> String {
    let name = name.trim();
    match name {
        "Отпечаток пальца" => t("Fingerprint reader"),
        "Прочие" | "Прочее" => t("Other drivers"),
        "Графическая плата" | "Видеокарта" | "Graphics" => {
            t("Graphics driver")
        }
        "Беспроводная сеть" => t("Wi-Fi"),
        "Звуковая плата" | "Звуковая карта" | "Аудио" | "Audio" => {
            t("Audio")
        }
        "Горячая кнопка" => t("Hotkeys"),
        "Камера" => t("Camera"),
        "Чипсет" | "Chipset" => t("Chipset"),
        "Monitor" | "Монитор" => t("Monitor"),
        "VituralDisplay" | "VirtualDisplay" => t("Virtual display"),
        "WDT" => t("Watchdog timer (WDT)"),
        "PPM" => t("Processor power management (PPM)"),
        "GNA" => t("Intel neural accelerator (GNA)"),
        "DPTF" => t("Intel thermal framework (DPTF)"),
        "Сенсорная панель" => t("Touchpad"),
        "Сетевая карта" => t("Networking"),
        "Bluetooth" => t("Bluetooth"),
        _ => name.to_owned(),
    }
}

pub fn package_name(title: &str, version: &str) -> String {
    let (prefix, suffix) = title
        .split_once("Firmware")
        .filter(|(before, _)| before.ends_with([' ', '_']))
        .unwrap_or((title, ""));
    let prefix = prefix.trim_end_matches([' ', '_']);
    let name = prefix
        .strip_suffix(version)
        .filter(|stem| stem.ends_with([' ', '_']))
        .map(|stem| stem.trim_end_matches([' ', '_']))
        .unwrap_or(prefix);
    if name.is_empty() {
        return title.to_owned();
    }
    let (base, qualifier) = name.split_once('_').unwrap_or((name, ""));
    let mut label = Component::from_package(base, version)
        .filter(|_| !base.contains(|c: char| c.is_ascii_digit()))
        .map(Component::label)
        .unwrap_or_else(|| category_name(base));
    for part in qualifier.split('_').filter(|s| !s.is_empty()) {
        label.push(' ');
        label.push_str(part);
    }
    if !suffix.trim().is_empty() {
        label.push(' ');
        label.push_str(suffix.trim());
    }
    label
}
