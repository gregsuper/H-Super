use crate::native::registry::{self, H_SUPER_KEY};
use crate::native::win32;
use serde::Serialize;
use std::collections::BTreeMap;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use windows::core::GUID;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::System::Power::{
    PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex, PowerSetActiveScheme,
    PowerWriteACValueIndex, PowerWriteDCValueIndex,
};

// Standard Windows PowerCFG subgroup & setting GUIDs
const SUB_PROCESSOR: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
const PERFBOOSTMODE: GUID = GUID::from_u128(0xbe337238_0d82_4146_a960_4f3749d470c7);
const PROCFREQMAX: GUID = GUID::from_u128(0x75b0ae3f_bce0_45a7_8c89_c9611c25e100);

const SUB_SLEEP: GUID = GUID::from_u128(0x238c9fa8_0aad_41ed_83f4_97be242c8f20);
const HIBERNATEIDLE: GUID = GUID::from_u128(0x9d7815a6_7ee4_497e_8888_515a05f02364);

const SUB_ENERGYSAVER: GUID = GUID::from_u128(0xde830923_a562_41af_a086_e3a2c6bad2da);
const ESBATTTHRESHOLD: GUID = GUID::from_u128(0xe69653ca_cf7f_4f05_aa73_cb833fa90ad4);

// Intel Graphics Power Plan (0=Max Battery, 1=Balanced, 2=Max Performance)
const SUB_INTEL_GRAPHICS: GUID = GUID::from_u128(0x44f3beca_a7c0_460e_9df2_bb8b99e0cba6);
const INTEL_GRAPHICS_PLAN: GUID = GUID::from_u128(0x3619c3f2_afb2_4afc_b0e9_e7fef372de36);

// Switchable Dynamic Graphics / AMD iGPU (0=Force Power-Saving, 1=Optimize Power Savings, 2=Optimize Perf, 3=Maximize Perf)
const SUB_SWITCHABLE_GRAPHICS: GUID = GUID::from_u128(0xe276e160_7cb0_43c6_b20b_73f5dce39954);
const SWITCHABLE_GRAPHICS_SETTING: GUID = GUID::from_u128(0xa1662ab2_9d34_4e53_ba8b_2639b9e20857);

// Windows Adaptive Brightness (Ambient Light Sensor)
const SUB_VIDEO: GUID = GUID::from_u128(0x7516b95f_f776_4464_8c53_06167f40cc99);
const ADAPTBRIGHT: GUID = GUID::from_u128(0xfbd9aa66_9553_4097_ba44_ed6e9d65eab8);

pub const GAMING_FREQ_CAP_MHZ: u32 = 3600;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerTuningState {
    /// "full" | "gaming" | "efficient" | "off"
    pub turbo_mode: String,
    /// "battery" | "balanced" | "performance"
    pub igpu_mode: String,
    /// Windows Adaptive Brightness (ALS)
    pub adaptive_brightness: bool,
    /// Battery hibernate-after-sleep timeout in seconds: 0 (Off), 1800 (30m), 3600 (1h), 7200 (2h)
    pub sleep_hibernate_dc_secs: u32,
    /// Windows Battery Saver threshold percent: 0 (Off), 20, 30, 100 (Always)
    pub battery_saver_threshold: u32,
    /// Extended Battery Auto-Saver settings
    pub auto_saver_enabled: bool,
    pub auto_saver_disable_turbo: bool,
    pub auto_saver_dim_delta: u32,
}

pub fn decode_turbo_mode(boost_mode: u32, max_freq_mhz: u32) -> &'static str {
    if boost_mode == 0 {
        "off"
    } else if max_freq_mhz > 0 && max_freq_mhz <= GAMING_FREQ_CAP_MHZ {
        "gaming"
    } else if boost_mode == 3 || boost_mode == 4 {
        "efficient"
    } else {
        "full"
    }
}

pub fn encode_turbo_mode(mode: &str) -> Result<(u32, u32), String> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "full" => Ok((2, 0)),
        "gaming" => Ok((2, GAMING_FREQ_CAP_MHZ)),
        "efficient" => Ok((4, 0)),
        "off" => Ok((0, 0)),
        _ => Err(format!("Unknown CPU Turbo Boost mode: {mode}")),
    }
}

fn active_scheme() -> Option<GUID> {
    unsafe {
        let mut ptr = null_mut();
        if PowerGetActiveScheme(None, &mut ptr).is_err() || ptr.is_null() {
            return None;
        }
        let scheme = *ptr;
        let _ = LocalFree(HLOCAL(ptr.cast()));
        Some(scheme)
    }
}

fn read_power_value(subgroup: &GUID, setting: &GUID, dc: bool) -> Option<u32> {
    read_scheme_value(&active_scheme()?, subgroup, setting, dc)
}

fn read_scheme_value(scheme: &GUID, subgroup: &GUID, setting: &GUID, dc: bool) -> Option<u32> {
    unsafe {
        let mut val = 0u32;
        let ok = if dc {
            PowerReadDCValueIndex(None, Some(scheme), Some(subgroup), Some(setting), &mut val) == 0
        } else {
            PowerReadACValueIndex(None, Some(scheme), Some(subgroup), Some(setting), &mut val).0
                == 0
        };
        ok.then_some(val)
    }
}

fn commit_if_active(scheme: &GUID) -> Result<(), String> {
    if active_scheme().as_ref() != Some(scheme) {
        return Err("Active power scheme changed during update".into());
    }
    let status = unsafe { PowerSetActiveScheme(None, Some(scheme)) };
    status
        .ok()
        .map_err(|e| format!("Failed to activate power settings: {e}"))
}

fn write_power_value_for_scheme(
    scheme: &GUID,
    is_active: bool,
    subgroup: &GUID,
    setting: &GUID,
    ac: bool,
    dc: bool,
    value: u32,
) -> Result<(), String> {
    unsafe {
        let mut err = 0u32;
        if ac {
            let e = PowerWriteACValueIndex(None, scheme, Some(subgroup), Some(setting), value).0;
            if e != 0 {
                err = e;
            }
        }
        if dc {
            let e = PowerWriteDCValueIndex(None, scheme, Some(subgroup), Some(setting), value);
            if e != 0 {
                err = e;
            }
        }
        if err != 0 {
            return Err(format!("PowerWriteValueIndex failed: {err}"));
        }
        if is_active {
            commit_if_active(scheme)?;
        }
        Ok(())
    }
}

fn write_power_value(
    subgroup: &GUID,
    setting: &GUID,
    ac: bool,
    dc: bool,
    value: u32,
) -> Result<(), String> {
    let scheme = active_scheme().ok_or("Could not read active power scheme")?;
    write_power_value_for_scheme(&scheme, true, subgroup, setting, ac, dc, value)
}

fn guid_to_hex(g: &GUID) -> String {
    format!("{:032x}", g.to_u128())
}

fn normalize_legacy_guid_hex(raw: &str) -> Option<String> {
    let hex: String = raw
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if hex.len() == 32 && parse_guid_hex(&hex).is_some() {
        Some(hex)
    } else {
        None
    }
}

#[derive(Debug, PartialEq, Eq)]
struct LegacyMigrationResult {
    baselines: BTreeMap<String, TurboAcDc>,
    deferred: bool,
}

fn migrate_legacy_baselines(
    legacy_scheme: Option<&str>,
    legacy_ac: Option<&str>,
    legacy_dc: Option<&str>,
    legacy_autosaver_dc: Option<&str>,
    active_scheme: Option<&str>,
    live_active: Option<TurboAcDc>,
) -> LegacyMigrationResult {
    let mut map = BTreeMap::new();
    // Case 1: intermediate 1.2.2 saved explicit Power.BaseTurboScheme GUID
    if let Some(raw_scheme) = legacy_scheme {
        let Some(scheme_hex) = normalize_legacy_guid_hex(raw_scheme) else {
            return LegacyMigrationResult {
                baselines: map,
                deferred: false,
            };
        };
        let dc = legacy_dc
            .and_then(parse_saved_turbo_raw)
            .or_else(|| legacy_autosaver_dc.and_then(parse_saved_turbo_raw));
        if let Some(dc_pair) = dc {
            let Some(ac_pair) = legacy_ac.and_then(parse_saved_turbo_raw).or_else(|| {
                live_active
                    .filter(|_| active_scheme == Some(&scheme_hex))
                    .map(|(ac, _)| ac)
            }) else {
                return LegacyMigrationResult {
                    baselines: map,
                    deferred: true,
                };
            };
            map.insert(scheme_hex, (ac_pair, dc_pair));
        }
        return LegacyMigrationResult {
            baselines: map,
            deferred: false,
        };
    }
    // Case 2: release 1.2.1 Auto-Saver saved only Power.AutoSaverPrevTurbo (without GUID)
    // and disabled Turbo on both AC and DC.
    if let Some(prev_pair) = legacy_autosaver_dc.and_then(parse_saved_turbo_raw) {
        let (Some(act_scheme), Some((ac, dc))) = (active_scheme, live_active) else {
            // Live AC/DC read or active scheme failed: defer migration and preserve
            // Power.AutoSaverPrevTurbo so we never clobber an unread custom limit.
            return LegacyMigrationResult {
                baselines: map,
                deferred: true,
            };
        };
        let new_ac = if ac == (0, 0) { prev_pair } else { ac };
        let new_dc = if dc == (0, 0) { prev_pair } else { dc };
        if (new_ac, new_dc) != (ac, dc) {
            map.insert(act_scheme.to_string(), (new_ac, new_dc));
        }
    }
    LegacyMigrationResult {
        baselines: map,
        deferred: false,
    }
}

fn parse_guid_hex(s: &str) -> Option<GUID> {
    u128::from_str_radix(s.trim(), 16).ok().map(GUID::from_u128)
}

pub fn apply_turbo_raw_for_scheme(
    scheme_hex: &str,
    ac: Option<(u32, u32)>,
    dc: Option<(u32, u32)>,
) -> Result<(), String> {
    let scheme = parse_guid_hex(scheme_hex)
        .ok_or_else(|| format!("Invalid power scheme GUID: {scheme_hex}"))?;
    let is_active = require_scheme()? == scheme_hex;
    // Stage both sides against one GUID and notify Windows only after all writes succeed.
    if let Some((b, f)) = ac {
        write_power_value_for_scheme(
            &scheme,
            false,
            &SUB_PROCESSOR,
            &PERFBOOSTMODE,
            true,
            false,
            b,
        )?;
        write_power_value_for_scheme(&scheme, false, &SUB_PROCESSOR, &PROCFREQMAX, true, false, f)?;
    }
    if let Some((b, f)) = dc {
        write_power_value_for_scheme(
            &scheme,
            false,
            &SUB_PROCESSOR,
            &PERFBOOSTMODE,
            false,
            true,
            b,
        )?;
        write_power_value_for_scheme(&scheme, false, &SUB_PROCESSOR, &PROCFREQMAX, false, true, f)?;
    }
    if is_active {
        commit_if_active(&scheme)?;
    }
    Ok(())
}

fn read_turbo_raw_from(
    ac_b: Option<u32>,
    ac_f: Option<u32>,
    dc_b: Option<u32>,
    dc_f: Option<u32>,
) -> Option<TurboAcDc> {
    Some(((ac_b?, ac_f?), (dc_b?, dc_f?)))
}

fn read_turbo_for_scheme(scheme_hex: &str) -> Option<TurboAcDc> {
    let scheme = parse_guid_hex(scheme_hex)?;
    read_turbo_raw_from(
        read_scheme_value(&scheme, &SUB_PROCESSOR, &PERFBOOSTMODE, false),
        read_scheme_value(&scheme, &SUB_PROCESSOR, &PROCFREQMAX, false),
        read_scheme_value(&scheme, &SUB_PROCESSOR, &PERFBOOSTMODE, true),
        read_scheme_value(&scheme, &SUB_PROCESSOR, &PROCFREQMAX, true),
    )
}

pub fn read_turbo_mode() -> String {
    let dc = !win32::get_power_state().plugged_in;
    let Some(scheme) = active_scheme() else {
        return "full".into();
    };
    let boost = read_scheme_value(&scheme, &SUB_PROCESSOR, &PERFBOOSTMODE, dc).unwrap_or(2);
    let freq = read_scheme_value(&scheme, &SUB_PROCESSOR, &PROCFREQMAX, dc).unwrap_or(0);
    decode_turbo_mode(boost, freq).to_string()
}

static TURBO_LOCK: Mutex<()> = Mutex::new(());
static APP_PROFILE_TURBO_OVERRIDE: Mutex<Option<(u32, u32)>> = Mutex::new(None);
static LAST_ACTIVE_SCHEME: Mutex<Option<String>> = Mutex::new(None);
static TURBO_RECONCILE_PENDING: AtomicBool = AtomicBool::new(false);

fn active_scheme_guid() -> Option<String> {
    active_scheme().as_ref().map(guid_to_hex)
}

fn require_scheme() -> Result<String, String> {
    active_scheme_guid().ok_or_else(|| "Could not read active power scheme".into())
}

fn check_scheme(expected: &str, current: Option<&str>) -> Result<(), String> {
    if current != Some(expected) {
        return Err("Active power scheme changed while reading Turbo settings".into());
    }
    Ok(())
}

type TurboPair = (u32, u32);
type TurboAcDc = (TurboPair, TurboPair);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TurboCoordinator {
    /// Original user `(ac, dc)` Turbo pairs keyed by power scheme GUID hex string.
    pub baselines: BTreeMap<String, TurboAcDc>,
    pub app_profile_override: Option<TurboPair>,
    pub auto_saver_active: bool,
    pub auto_saver_disable_turbo: bool,
}

impl TurboCoordinator {
    /// Captures live AC/DC pairs into `baselines` only if this scheme does not already have one.
    pub fn ensure_baseline(&mut self, scheme: &str, live_ac: (u32, u32), live_dc: (u32, u32)) {
        self.baselines
            .entry(scheme.to_string())
            .or_insert((live_ac, live_dc));
    }

    pub fn effective_for(&self, scheme: &str) -> Option<((u32, u32), (u32, u32))> {
        let &(base_ac, base_dc) = self.baselines.get(scheme)?;
        let ac = self.app_profile_override.unwrap_or(base_ac);
        let dc = if let Some(ov) = self.app_profile_override {
            ov
        } else if self.auto_saver_active && self.auto_saver_disable_turbo {
            (0, 0)
        } else {
            base_dc
        };
        Some((ac, dc))
    }

    pub fn has_any_overlay(&self) -> bool {
        self.app_profile_override.is_some()
            || (self.auto_saver_active && self.auto_saver_disable_turbo)
    }

    /// Applies effective Turbo settings to `active_scheme` when any overlay is active,
    /// persisting baselines via `save_baselines` BEFORE modifying any scheme (fail-closed),
    /// and restores any non-active (or all, when idle) schemes back to their original baselines,
    /// removing a scheme from `baselines` ONLY after `apply_scheme` confirms `Ok(())`.
    pub fn reconcile_all<FSave, FApply>(
        &mut self,
        active_scheme: Option<&str>,
        live_active: Option<TurboAcDc>,
        mut save_baselines: FSave,
        mut apply_scheme: FApply,
    ) -> Result<(), String>
    where
        FSave: FnMut(&BTreeMap<String, TurboAcDc>) -> Result<(), String>,
        FApply: FnMut(&str, TurboPair, TurboPair) -> Result<(), String>,
    {
        if self.has_any_overlay() && active_scheme.is_none() {
            return Err("Cannot apply Turbo without an active power scheme".into());
        }
        let mut first_err: Option<String> = None;
        if self.has_any_overlay() {
            if let Some(active) = active_scheme {
                if !self.baselines.contains_key(active) {
                    let Some((lac, ldc)) = live_active else {
                        return Err(
                            "Could not read live CPU Turbo baseline before applying override"
                                .into(),
                        );
                    };
                    self.baselines.insert(active.to_string(), (lac, ldc));
                    if let Err(e) = save_baselines(&self.baselines) {
                        self.baselines.remove(active);
                        return Err(e);
                    }
                }
                // Restore any previously modified inactive schemes back to their original values
                let inactive: Vec<(String, TurboAcDc)> = self
                    .baselines
                    .iter()
                    .filter(|(k, _)| k.as_str() != active)
                    .map(|(k, &v)| (k.clone(), v))
                    .collect();
                let mut changed = false;
                for (scheme_id, (bac, bdc)) in inactive {
                    match apply_scheme(&scheme_id, bac, bdc) {
                        Ok(()) => {
                            self.baselines.remove(&scheme_id);
                            changed = true;
                        }
                        Err(e) => {
                            if first_err.is_none() {
                                first_err = Some(e);
                            }
                        }
                    }
                }
                if changed {
                    if let Err(e) = save_baselines(&self.baselines) {
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                }
                if let Some((eac, edc)) = self.effective_for(active) {
                    if let Err(e) = apply_scheme(active, eac, edc) {
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                }
            }
        } else {
            // No overlay active: restore EVERY affected scheme and only drop entries confirmed restored
            let all: Vec<(String, TurboAcDc)> = self
                .baselines
                .iter()
                .map(|(k, &v)| (k.clone(), v))
                .collect();
            let mut changed = false;
            for (scheme_id, (bac, bdc)) in all {
                match apply_scheme(&scheme_id, bac, bdc) {
                    Ok(()) => {
                        self.baselines.remove(&scheme_id);
                        changed = true;
                    }
                    Err(e) => {
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                }
            }
            if changed {
                if let Err(e) = save_baselines(&self.baselines) {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

fn decode_baselines(raw: Option<&str>) -> Result<BTreeMap<String, TurboAcDc>, String> {
    let Some(json) = raw else {
        return Ok(BTreeMap::new());
    };
    let map: BTreeMap<String, TurboAcDc> =
        serde_json::from_str(json).map_err(|e| format!("Cannot decode Power.BaseTurboMap: {e}"))?;
    if map.keys().any(|k| {
        k.len() != 32
            || !k
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    }) {
        return Err("Invalid scheme GUID in Power.BaseTurboMap".into());
    }
    Ok(map)
}

fn saver_flag(name: &str, default: bool) -> Result<bool, String> {
    Ok(registry::try_read_hkcu_dword(H_SUPER_KEY, name)?.map_or(default, |n| n != 0))
}

fn load_turbo_coordinator(active: &str) -> Result<(TurboCoordinator, bool), String> {
    let raw = registry::try_read_hkcu_string(H_SUPER_KEY, "Power.BaseTurboMap")?;
    let mut baselines = decode_baselines(raw.as_deref())?;
    let mut migrated_legacy = false;
    if baselines.is_empty() {
        let legacy_scheme = registry::try_read_hkcu_string(H_SUPER_KEY, "Power.BaseTurboScheme")?;
        let legacy_ac = registry::try_read_hkcu_string(H_SUPER_KEY, "Power.BaseTurboAc")?;
        let legacy_dc = registry::try_read_hkcu_string(H_SUPER_KEY, "Power.BaseTurboDc")?;
        let legacy_as_dc = registry::try_read_hkcu_string(H_SUPER_KEY, "Power.AutoSaverPrevTurbo")?;
        let live = if legacy_as_dc.is_some() || legacy_scheme.is_some() {
            read_turbo_for_scheme(active)
        } else {
            None
        };
        let migrated = migrate_legacy_baselines(
            legacy_scheme.as_deref(),
            legacy_ac.as_deref(),
            legacy_dc.as_deref(),
            legacy_as_dc.as_deref(),
            Some(active),
            live,
        );
        if migrated.deferred {
            return Err("Deferred Turbo migration until the original scheme can be read".into());
        }
        if !migrated.baselines.is_empty() {
            baselines = migrated.baselines;
            migrated_legacy = true;
        }
    }

    let app_ov = *APP_PROFILE_TURBO_OVERRIDE
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let coord = TurboCoordinator {
        baselines,
        app_profile_override: app_ov,
        auto_saver_active: saver_flag("Power.AutoSaverActive", false)?,
        auto_saver_disable_turbo: saver_flag("Power.AutoSaverDisableTurbo", true)?,
    };
    Ok((coord, migrated_legacy))
}

fn save_turbo_baselines_map(baselines: &BTreeMap<String, TurboAcDc>) -> Result<(), String> {
    if baselines.is_empty() {
        registry::write_hkcu_string(H_SUPER_KEY, "Power.BaseTurboMap", None)?;
    } else {
        let json = serde_json::to_string(baselines)
            .map_err(|e| format!("Failed to serialize Turbo baselines: {e}"))?;
        registry::write_hkcu_string(H_SUPER_KEY, "Power.BaseTurboMap", Some(&json))?;
    }
    Ok(())
}

fn clear_legacy_turbo_keys() {
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Power.BaseTurboScheme", None);
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Power.BaseTurboAc", None);
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Power.BaseTurboDc", None);
}

fn reconcile_turbo_for_scheme(active: &str) -> Result<(), String> {
    let (mut coord, migrated_legacy) = load_turbo_coordinator(active)?;
    let live = if coord.has_any_overlay() && !coord.baselines.contains_key(active) {
        read_turbo_for_scheme(active)
    } else {
        None
    };
    check_scheme(active, active_scheme_guid().as_deref())?;
    if migrated_legacy {
        save_turbo_baselines_map(&coord.baselines)?;
        clear_legacy_turbo_keys();
    }
    coord.reconcile_all(
        Some(active),
        live,
        save_turbo_baselines_map,
        |scheme_id, ac, dc| {
            check_scheme(active, active_scheme_guid().as_deref())?;
            apply_turbo_raw_for_scheme(scheme_id, Some(ac), Some(dc))
        },
    )?;
    if !coord.has_any_overlay()
        && coord.baselines.is_empty()
        && registry::try_read_hkcu_string(H_SUPER_KEY, "Power.AutoSaverPrevTurbo")?.is_some()
    {
        registry::write_hkcu_string(H_SUPER_KEY, "Power.AutoSaverPrevTurbo", None)?;
    }
    Ok(())
}

fn reconcile_effective_turbo_locked() -> Result<(), String> {
    let res = require_scheme().and_then(|active| {
        reconcile_turbo_for_scheme(&active)?;
        *LAST_ACTIVE_SCHEME.lock().unwrap_or_else(|e| e.into_inner()) = Some(active);
        Ok(())
    });
    TURBO_RECONCILE_PENDING.store(res.is_err(), Ordering::SeqCst);
    res
}

fn reconcile_scheme_change_with<F>(
    last_scheme: &mut Option<String>,
    pending_retry: &mut bool,
    cur_scheme: Option<String>,
    has_work: bool,
    reconcile: F,
) -> bool
where
    F: FnOnce() -> Result<(), String>,
{
    let Some(cur) = cur_scheme else {
        return false;
    };
    let scheme_changed = last_scheme.as_deref() != Some(cur.as_str());
    if !scheme_changed && !*pending_retry {
        return false;
    }
    if !has_work {
        *last_scheme = Some(cur);
        *pending_retry = false;
        return false;
    }
    if reconcile().is_ok() {
        *last_scheme = Some(cur);
        *pending_retry = false;
        true
    } else {
        *pending_retry = true;
        false
    }
}

/// Reconciles active Turbo overlays if the active Windows power scheme GUID changed
/// OR if a previous Turbo write/restore failed on the same scheme and needs a retry.
/// Only advances `LAST_ACTIVE_SCHEME` and clears `TURBO_RECONCILE_PENDING` once
/// reconciliation succeeds, so subsequent checks perform zero writes once settled.
pub fn reconcile_if_scheme_changed() {
    let _guard = TURBO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(cur) = active_scheme_guid() else {
        return;
    };
    let mut last = LAST_ACTIVE_SCHEME.lock().unwrap_or_else(|e| e.into_inner());
    let mut pending = TURBO_RECONCILE_PENDING.load(Ordering::SeqCst);
    reconcile_scheme_change_with(&mut last, &mut pending, Some(cur.clone()), true, || {
        reconcile_turbo_for_scheme(&cur)
    });
    TURBO_RECONCILE_PENDING.store(pending, Ordering::SeqCst);
}

fn apply_app_profile_override_with<FReconcile>(
    slot: &mut Option<TurboPair>,
    override_pair: Option<TurboPair>,
    pending_retry: &mut bool,
    mut reconcile: FReconcile,
) -> Result<(), String>
where
    FReconcile: FnMut(Option<TurboPair>) -> Result<(), String>,
{
    let prev = *slot;
    *slot = override_pair;
    match reconcile(*slot) {
        Ok(()) => {
            *pending_retry = false;
            Ok(())
        }
        Err(err) => {
            if override_pair.is_some() {
                // Roll back logical override AND immediately try to revert any partially
                // written AC/DC values back to the previous effective settings.
                *slot = prev;
                let rollback_ok = reconcile(*slot).is_ok();
                *pending_retry = !rollback_ok;
            } else {
                *pending_retry = true;
            }
            Err(err)
        }
    }
}

/// Applies or clears an App Profile's temporary Turbo override without clobbering
/// the user's persistent AC/DC baselines across power schemes or Battery Auto-Saver state.
/// Fails closed if the baseline cannot be persisted to the registry, and immediately
/// attempts rollback + schedules a same-scheme retry if a write partially fails.
pub fn set_app_profile_turbo_override(override_pair: Option<(u32, u32)>) -> Result<(), String> {
    let _guard = TURBO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut slot_val = *APP_PROFILE_TURBO_OVERRIDE
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut pending = TURBO_RECONCILE_PENDING.load(Ordering::SeqCst);
    let res = apply_app_profile_override_with(
        &mut slot_val,
        override_pair,
        &mut pending,
        |next_override| {
            *APP_PROFILE_TURBO_OVERRIDE
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = next_override;
            reconcile_effective_turbo_locked()
        },
    );
    *APP_PROFILE_TURBO_OVERRIDE
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = slot_val;
    TURBO_RECONCILE_PENDING.store(pending, Ordering::SeqCst);
    res
}

pub fn set_turbo_mode(mode: &str) -> Result<(), String> {
    let (boost, freq) = encode_turbo_mode(mode)?;
    let _guard = TURBO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dc = !win32::get_power_state().plugged_in;
    let scheme = require_scheme()?;
    let (mut coord, migrated_legacy) = load_turbo_coordinator(&scheme)?;
    if coord.has_any_overlay() || coord.baselines.contains_key(&scheme) {
        if !coord.baselines.contains_key(&scheme) {
            let (ac, dc) = read_turbo_for_scheme(&scheme).ok_or("Cannot read Turbo baseline")?;
            coord.ensure_baseline(&scheme, ac, dc);
        }
        if let Some(entry) = coord.baselines.get_mut(&scheme) {
            if dc {
                entry.1 = (boost, freq);
            } else {
                entry.0 = (boost, freq);
            }
        }
        check_scheme(&scheme, active_scheme_guid().as_deref())?;
        save_turbo_baselines_map(&coord.baselines)?;
        if migrated_legacy {
            clear_legacy_turbo_keys();
        }
    }
    check_scheme(&scheme, active_scheme_guid().as_deref())?;
    let pair = (boost, freq);
    apply_turbo_raw_for_scheme(&scheme, (!dc).then_some(pair), dc.then_some(pair))?;
    let canonical = decode_turbo_mode(boost, freq);
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Power.TurboMode", Some(canonical));
    Ok(())
}

pub(crate) fn parse_saved_turbo_raw(raw: &str) -> Option<(u32, u32)> {
    if let Some((b_s, f_s)) = raw.split_once(':') {
        if let (Ok(b), Ok(f)) = (b_s.trim().parse::<u32>(), f_s.trim().parse::<u32>()) {
            return Some((b, f));
        }
    }
    encode_turbo_mode(raw).ok()
}

pub fn read_sleep_hibernate_dc_secs() -> u32 {
    read_power_value(&SUB_SLEEP, &HIBERNATEIDLE, true).unwrap_or(0)
}

pub fn set_sleep_hibernate_dc_secs(secs: u32) -> Result<(), String> {
    let clamped = match secs {
        0 => 0,
        1..=1800 => 1800,
        1801..=3600 => 3600,
        _ => 7200,
    };
    write_power_value(&SUB_SLEEP, &HIBERNATEIDLE, false, true, clamped)?;
    let _ = registry::write_hkcu_dword(H_SUPER_KEY, "Power.SleepHibernateDcSecs", Some(clamped));
    Ok(())
}

pub fn read_battery_saver_threshold() -> u32 {
    read_power_value(&SUB_ENERGYSAVER, &ESBATTTHRESHOLD, true).unwrap_or(20)
}

pub fn set_battery_saver_threshold(percent: u32) -> Result<(), String> {
    let clamped = percent.min(100);
    write_power_value(&SUB_ENERGYSAVER, &ESBATTTHRESHOLD, false, true, clamped)?;
    let _ = registry::write_hkcu_dword(H_SUPER_KEY, "Power.BatterySaverThreshold", Some(clamped));
    Ok(())
}

pub fn decode_igpu_mode(intel_val: Option<u32>, amd_val: Option<u32>) -> &'static str {
    if let Some(v) = intel_val {
        match v {
            0 => "battery",
            2 => "performance",
            _ => "balanced",
        }
    } else if let Some(v) = amd_val {
        match v {
            0 | 1 => "battery",
            3 => "performance",
            _ => "balanced",
        }
    } else {
        "balanced"
    }
}

pub fn encode_igpu_mode(mode: &str) -> Result<(u32, u32), String> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "battery" => Ok((0, 0)),
        "balanced" => Ok((1, 2)),
        "performance" => Ok((2, 3)),
        _ => Err(format!("Unknown iGPU power mode: {mode}")),
    }
}

pub fn read_igpu_mode() -> String {
    let dc = !win32::get_power_state().plugged_in;
    let intel = read_power_value(&SUB_INTEL_GRAPHICS, &INTEL_GRAPHICS_PLAN, dc);
    let amd = read_power_value(&SUB_SWITCHABLE_GRAPHICS, &SWITCHABLE_GRAPHICS_SETTING, dc);
    decode_igpu_mode(intel, amd).to_string()
}

pub fn set_igpu_mode(mode: &str) -> Result<(), String> {
    let (intel_v, amd_v) = encode_igpu_mode(mode)?;
    let r_intel = write_power_value(
        &SUB_INTEL_GRAPHICS,
        &INTEL_GRAPHICS_PLAN,
        true,
        true,
        intel_v,
    );
    let r_amd = write_power_value(
        &SUB_SWITCHABLE_GRAPHICS,
        &SWITCHABLE_GRAPHICS_SETTING,
        true,
        true,
        amd_v,
    );
    if r_intel.is_err() && r_amd.is_err() {
        return r_intel;
    }
    let canonical = decode_igpu_mode(Some(intel_v), Some(amd_v));
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Power.IgpuMode", Some(canonical));
    Ok(())
}

pub fn read_adaptive_brightness() -> bool {
    let dc = !win32::get_power_state().plugged_in;
    read_power_value(&SUB_VIDEO, &ADAPTBRIGHT, dc).unwrap_or(0) != 0
}

pub fn set_adaptive_brightness(enabled: bool) -> Result<(), String> {
    let val = if enabled { 1u32 } else { 0u32 };
    write_power_value(&SUB_VIDEO, &ADAPTBRIGHT, true, true, val)?;
    let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Display.AdaptiveBrightness", Some(enabled));
    Ok(())
}

static SAVER_RETRY: AtomicBool = AtomicBool::new(false);

pub fn set_auto_saver(enabled: bool, disable_turbo: bool, dim_delta: u32) -> Result<(), String> {
    let _guard = TURBO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dim = match dim_delta {
        0 => 0,
        1..=15 => 15,
        16..=25 => 20,
        _ => 30,
    };
    registry::write_hkcu_flag(H_SUPER_KEY, "Power.AutoSaverEnabled", Some(enabled))?;
    registry::write_hkcu_flag(
        H_SUPER_KEY,
        "Power.AutoSaverDisableTurbo",
        Some(disable_turbo),
    )?;
    registry::write_hkcu_dword(H_SUPER_KEY, "Power.AutoSaverDimDelta", Some(dim))?;
    sync_auto_saver_locked(win32::get_power_state().plugged_in, true)
}

fn dimmed_level(previous: u8, delta: u32) -> u8 {
    previous
        .saturating_sub(delta.min(100) as u8)
        .max(10)
        .min(previous)
}

pub(crate) fn should_restore_brightness(
    prev_brightness: Option<u8>,
    applied_brightness: Option<u8>,
    current_brightness: Option<u8>,
) -> Option<u8> {
    let current = current_brightness?;
    if applied_brightness.is_some_and(|applied| applied != current) {
        return None;
    }
    prev_brightness.map(|prev| prev.min(100))
}

fn sync_brightness(delta: u32) -> Result<(), String> {
    sync_brightness_with(
        delta,
        |name| registry::try_read_hkcu_dword(H_SUPER_KEY, name),
        |name, value| registry::write_hkcu_dword(H_SUPER_KEY, name, value),
        crate::native::wmi::read_display_brightness,
        crate::native::wmi::set_display_brightness,
    )
}

fn sync_brightness_with(
    delta: u32,
    read: impl Fn(&str) -> Result<Option<u32>, String>,
    mut save: impl FnMut(&'static str, Option<u32>) -> Result<(), String>,
    get_level: impl FnOnce() -> Option<u8>,
    set_level: impl FnOnce(u8) -> Result<(), String>,
) -> Result<(), String> {
    const PREV: &str = "Power.AutoSaverPrevBrightness";
    const APPLIED: &str = "Power.AutoSaverAppliedBrightness";
    let prev = read(PREV)?.map(|v| v.min(100) as u8);
    if delta == 0 && prev.is_none() {
        return Ok(());
    }
    let applied = read(APPLIED)?.map(|v| v.min(100) as u8);
    let current = get_level().ok_or("Cannot read display brightness")?;
    if delta == 0 {
        if let Some(target) = should_restore_brightness(prev, applied, Some(current)) {
            if current != target {
                set_level(target)?;
            }
        }
        // Keep the snapshot until restoration succeeds or a manual change is confirmed.
        save(PREV, None)?;
        save(APPLIED, None)?;
        return Ok(());
    }
    if prev.is_some() && applied.is_some_and(|last| last != current) {
        return Ok(()); // A manual change owns the display for the rest of this DC session.
    }
    let original = prev.unwrap_or(current);
    let target = dimmed_level(original, delta);
    if prev.is_some() && applied == Some(target) {
        return Ok(());
    }
    if prev.is_none() {
        save(PREV, Some(original.into()))?;
    }
    save(APPLIED, Some(target.into()))?;
    if current != target {
        if let Err(e) = set_level(target) {
            // A retry may only overwrite the value we just observed.
            save(APPLIED, Some(current.into()))?;
            return Err(e);
        }
    }
    Ok(())
}

fn sync_auto_saver_locked(plugged_in: bool, force_turbo: bool) -> Result<(), String> {
    // The Turbo coordinator owns retries of scheme writes. Keep WMI retries independent
    // so a transient brightness failure cannot repeatedly apply a game profile.
    SAVER_RETRY.store(true, Ordering::SeqCst);
    if force_turbo {
        TURBO_RECONCILE_PENDING.store(true, Ordering::SeqCst);
    }
    let active = !plugged_in && saver_flag("Power.AutoSaverEnabled", false)?;
    let changed = active != saver_flag("Power.AutoSaverActive", false)?;
    if changed {
        registry::write_hkcu_flag(H_SUPER_KEY, "Power.AutoSaverActive", Some(active))?;
    }
    let turbo_result = if force_turbo || changed {
        reconcile_effective_turbo_locked()
    } else {
        Ok(())
    };
    let delta = if active {
        registry::try_read_hkcu_dword(H_SUPER_KEY, "Power.AutoSaverDimDelta")?.unwrap_or(20)
    } else {
        0
    };
    sync_brightness(delta)?;
    SAVER_RETRY.store(false, Ordering::SeqCst);
    turbo_result
}

fn sync_auto_saver(plugged_in: bool, force_turbo: bool) {
    let _guard = TURBO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = sync_auto_saver_locked(plugged_in, force_turbo) {
        crate::maintenance::logger::warn(&format!("Auto-Saver reconciliation deferred: {e}"));
    }
}

/// The tray has exited. Restore every saved scheme and any dimmed display even
/// on battery, without changing the user's preference for the next install.
pub fn restore_for_uninstall() -> Result<(), String> {
    let _guard = TURBO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    sync_auto_saver_locked(true, true)
}

pub fn reconcile_on_startup(plugged_in: bool) {
    sync_auto_saver(plugged_in, true);
}

pub fn handle_power_source_change(plugged_in: bool) {
    sync_auto_saver(plugged_in, false);
}

pub fn retry_auto_saver_if_needed() {
    if SAVER_RETRY.load(Ordering::SeqCst) {
        sync_auto_saver(win32::get_power_state().plugged_in, false);
    }
}

pub fn read_state() -> PowerTuningState {
    PowerTuningState {
        turbo_mode: read_turbo_mode(),
        igpu_mode: read_igpu_mode(),
        adaptive_brightness: read_adaptive_brightness(),
        sleep_hibernate_dc_secs: read_sleep_hibernate_dc_secs(),
        battery_saver_threshold: read_battery_saver_threshold(),
        auto_saver_enabled: registry::read_hkcu_flag(H_SUPER_KEY, "Power.AutoSaverEnabled")
            .unwrap_or(false),
        auto_saver_disable_turbo: registry::read_hkcu_flag(
            H_SUPER_KEY,
            "Power.AutoSaverDisableTurbo",
        )
        .unwrap_or(true),
        auto_saver_dim_delta: registry::read_hkcu_dword(H_SUPER_KEY, "Power.AutoSaverDimDelta")
            .unwrap_or(20),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_cpu_turbo_modes() {
        assert_eq!(encode_turbo_mode("full").unwrap(), (2, 0));
        assert_eq!(
            encode_turbo_mode("gaming").unwrap(),
            (2, GAMING_FREQ_CAP_MHZ)
        );
        assert_eq!(encode_turbo_mode("efficient").unwrap(), (4, 0));
        assert_eq!(encode_turbo_mode("off").unwrap(), (0, 0));
        assert!(encode_turbo_mode("invalid").is_err());

        assert_eq!(decode_turbo_mode(2, 0), "full");
        assert_eq!(decode_turbo_mode(2, 3600), "gaming");
        assert_eq!(decode_turbo_mode(2, 3400), "gaming");
        assert_eq!(decode_turbo_mode(4, 0), "efficient");
        assert_eq!(decode_turbo_mode(3, 0), "efficient");
        assert_eq!(decode_turbo_mode(0, 0), "off");
        assert_eq!(decode_turbo_mode(0, 3600), "off");
    }

    #[test]
    fn encodes_and_decodes_igpu_modes() {
        assert_eq!(encode_igpu_mode("battery").unwrap(), (0, 0));
        assert_eq!(encode_igpu_mode("balanced").unwrap(), (1, 2));
        assert_eq!(encode_igpu_mode("performance").unwrap(), (2, 3));
        assert!(encode_igpu_mode("turbo").is_err());

        assert_eq!(decode_igpu_mode(Some(0), None), "battery");
        assert_eq!(decode_igpu_mode(Some(1), None), "balanced");
        assert_eq!(decode_igpu_mode(Some(2), None), "performance");
        assert_eq!(decode_igpu_mode(None, Some(0)), "battery");
        assert_eq!(decode_igpu_mode(None, Some(3)), "performance");
    }

    #[test]
    fn rejects_damaged_snapshots_and_unknown_or_changed_schemes() {
        assert!(decode_baselines(None).unwrap().is_empty());
        assert!(decode_baselines(Some("{")).is_err());
        assert!(decode_baselines(Some(r#"{"invalid":[[2,0],[4,2700]]}"#)).is_err());
        let guid = guid_to_hex(&SUB_PROCESSOR);
        let entries = BTreeMap::from([(guid.clone(), ((2, 0), (4, 2700)))]);
        let raw = serde_json::to_string(&entries).unwrap();
        assert_eq!(decode_baselines(Some(&raw)).unwrap(), entries);
        assert!(check_scheme(&guid, Some(&guid)).is_ok());
        assert!(check_scheme(&guid, None).is_err());
        assert!(check_scheme(&guid, Some("other")).is_err());

        let mut coord = TurboCoordinator {
            app_profile_override: Some((2, 3600)),
            ..Default::default()
        };
        assert!(coord
            .reconcile_all(None, None, |_| panic!(), |_, _, _| panic!())
            .is_err());
    }

    #[test]
    fn auto_saver_never_brightens_or_overwrites_an_unreadable_display() {
        for current in 0..=100 {
            for delta in [0, 15, 20, 30, u32::MAX] {
                assert!(dimmed_level(current, delta) <= current);
            }
        }
        assert_eq!(dimmed_level(70, 20), 50);
        assert_eq!(dimmed_level(5, 20), 5);
        assert_eq!(should_restore_brightness(Some(70), Some(50), None), None);
    }

    #[test]
    fn brightness_retry_keeps_snapshot_and_respects_new_manual_choice() {
        use std::cell::{Cell, RefCell};
        let saved = RefCell::new(BTreeMap::new());
        let level = Cell::new(70);
        let sync = |delta, readable: bool, writable: bool| {
            sync_brightness_with(
                delta,
                |k| Ok(saved.borrow().get(k).copied()),
                |k, v| {
                    if let Some(v) = v {
                        saved.borrow_mut().insert(k, v);
                    } else {
                        saved.borrow_mut().remove(k);
                    }
                    Ok(())
                },
                || readable.then(|| level.get()),
                |v| {
                    if !writable {
                        return Err("display unavailable".into());
                    }
                    level.set(v);
                    Ok(())
                },
            )
        };
        sync(20, true, true).unwrap();
        sync(20, true, false).unwrap();
        assert_eq!(level.get(), 50);
        assert!(sync(0, true, false).is_err());
        assert_eq!(saved.borrow().len(), 2);
        sync(0, true, true).unwrap();
        assert_eq!(level.get(), 70);
        assert!(saved.borrow().is_empty());

        sync(20, true, true).unwrap();
        level.set(37);
        assert!(sync(0, false, true).is_err());
        sync(0, true, false).unwrap();
        assert_eq!(level.get(), 37);
        assert!(saved.borrow().is_empty());
    }

    #[test]
    fn parses_raw_turbo_and_respects_manual_brightness_during_auto_saver() {
        assert_eq!(parse_saved_turbo_raw("2:3400"), Some((2, 3400)));
        assert_eq!(parse_saved_turbo_raw("efficient"), Some((4, 0)));
        assert_eq!(parse_saved_turbo_raw("bad"), None);

        // User didn't touch brightness while AutoSaver dimmed from 80 -> 60: restore 80
        assert_eq!(
            should_restore_brightness(Some(80), Some(60), Some(60)),
            Some(80)
        );
        // User manually raised brightness to 90 while AutoSaver was active: do not clobber
        assert_eq!(
            should_restore_brightness(Some(80), Some(60), Some(90)),
            None
        );
        assert_eq!(should_restore_brightness(None, Some(60), Some(60)), None);
    }

    #[test]
    fn resolves_interleaved_app_profile_and_auto_saver_without_corrupting_baseline() {
        let full = encode_turbo_mode("full").unwrap();
        let efficient = encode_turbo_mode("efficient").unwrap();
        let gaming = encode_turbo_mode("gaming").unwrap();
        let off = encode_turbo_mode("off").unwrap();

        // Order 1: Game on AC -> Unplug -> Exit Game -> Plug in AC => must restore (Full, Efficient)
        let mut schemes = BTreeMap::from([("A".to_string(), (full, efficient))]);
        let mut c1 = TurboCoordinator {
            auto_saver_disable_turbo: true,
            ..Default::default()
        };
        c1.app_profile_override = Some(gaming);
        c1.reconcile_all(
            Some("A"),
            schemes.get("A").copied(),
            |_| Ok(()),
            |s, ac, dc| {
                schemes.insert(s.to_string(), (ac, dc));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(schemes["A"], (gaming, gaming));

        c1.auto_saver_active = true;
        c1.reconcile_all(
            Some("A"),
            schemes.get("A").copied(),
            |_| Ok(()),
            |s, ac, dc| {
                schemes.insert(s.to_string(), (ac, dc));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(schemes["A"], (gaming, gaming));

        c1.app_profile_override = None;
        c1.reconcile_all(
            Some("A"),
            schemes.get("A").copied(),
            |_| Ok(()),
            |s, ac, dc| {
                schemes.insert(s.to_string(), (ac, dc));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(schemes["A"], (full, off));
        assert!(c1.baselines.contains_key("A"));

        c1.auto_saver_active = false;
        c1.reconcile_all(
            Some("A"),
            schemes.get("A").copied(),
            |_| Ok(()),
            |s, ac, dc| {
                schemes.insert(s.to_string(), (ac, dc));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(schemes["A"], (full, efficient));
        assert!(c1.baselines.is_empty());

        // Order 2: Unplug -> Open Game -> Plug in AC -> Exit Game => must restore (Full, Efficient)
        let mut schemes2 = BTreeMap::from([("A".to_string(), (full, efficient))]);
        let mut c2 = TurboCoordinator {
            auto_saver_disable_turbo: true,
            ..Default::default()
        };
        c2.auto_saver_active = true;
        c2.reconcile_all(
            Some("A"),
            schemes2.get("A").copied(),
            |_| Ok(()),
            |s, ac, dc| {
                schemes2.insert(s.to_string(), (ac, dc));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(schemes2["A"], (full, off));

        c2.app_profile_override = Some(gaming);
        c2.reconcile_all(
            Some("A"),
            schemes2.get("A").copied(),
            |_| Ok(()),
            |s, ac, dc| {
                schemes2.insert(s.to_string(), (ac, dc));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(schemes2["A"], (gaming, gaming));

        c2.auto_saver_active = false;
        c2.reconcile_all(
            Some("A"),
            schemes2.get("A").copied(),
            |_| Ok(()),
            |s, ac, dc| {
                schemes2.insert(s.to_string(), (ac, dc));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(schemes2["A"], (gaming, gaming));
        assert!(c2.baselines.contains_key("A"));

        c2.app_profile_override = None;
        c2.reconcile_all(
            Some("A"),
            schemes2.get("A").copied(),
            |_| Ok(()),
            |s, ac, dc| {
                schemes2.insert(s.to_string(), (ac, dc));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(schemes2["A"], (full, efficient));
        assert!(c2.baselines.is_empty());
    }

    #[test]
    fn restores_turbo_across_scheme_switches_and_after_crash_restart() {
        let full = encode_turbo_mode("full").unwrap();
        let efficient = encode_turbo_mode("efficient").unwrap();
        let gaming = encode_turbo_mode("gaming").unwrap();

        // Scenario 1: Game starts on scheme A, user switches to scheme B, exits game, returns to A
        let mut schemes = BTreeMap::from([
            ("A".to_string(), (full, efficient)),
            ("B".to_string(), (efficient, efficient)),
        ]);
        let mut coord = TurboCoordinator {
            app_profile_override: Some(gaming),
            ..Default::default()
        };
        coord
            .reconcile_all(
                Some("A"),
                schemes.get("A").copied(),
                |_| Ok(()),
                |s, ac, dc| {
                    schemes.insert(s.to_string(), (ac, dc));
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(schemes["A"], (gaming, gaming));

        // User switches Windows power plan to B, then exits game on B
        coord.app_profile_override = None;
        coord
            .reconcile_all(
                Some("B"),
                schemes.get("B").copied(),
                |_| Ok(()),
                |s, ac, dc| {
                    schemes.insert(s.to_string(), (ac, dc));
                    Ok(())
                },
            )
            .unwrap();
        // Both scheme A and scheme B have their original baselines restored!
        assert_eq!(schemes["A"], (full, efficient));
        assert_eq!(schemes["B"], (efficient, efficient));
        assert!(coord.baselines.is_empty());

        // Scenario 2: Crash while Gaming is active on A, restart on AC with no AutoSaver
        let mut crashed_schemes = BTreeMap::from([("A".to_string(), (gaming, gaming))]);
        let mut after_restart = TurboCoordinator {
            baselines: BTreeMap::from([("A".to_string(), (full, efficient))]),
            app_profile_override: None,
            auto_saver_active: false,
            auto_saver_disable_turbo: false,
        };
        // First attempt fails -> baseline must stay persisted for retry!
        let err =
            after_restart.reconcile_all(Some("A"), None, |_| Ok(()), |_, _, _| Err("busy".into()));
        assert!(err.is_err());
        assert!(after_restart.baselines.contains_key("A"));

        // Retry succeeds -> scheme A restored to (Full, Efficient) and baseline cleared
        after_restart
            .reconcile_all(
                Some("A"),
                None,
                |_| Ok(()),
                |s, ac, dc| {
                    crashed_schemes.insert(s.to_string(), (ac, dc));
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(crashed_schemes["A"], (full, efficient));
        assert!(after_restart.baselines.is_empty());
    }

    #[test]
    fn refuses_temporary_turbo_when_baseline_save_fails_and_migrates_legacy_guid_safely() {
        let full = encode_turbo_mode("full").unwrap();
        let efficient = encode_turbo_mode("efficient").unwrap();
        let gaming = encode_turbo_mode("gaming").unwrap();

        // Fail-closed: if persisting Power.BaseTurboMap fails, active scheme is NOT modified!
        let mut schemes = BTreeMap::from([("A".to_string(), (full, efficient))]);
        let mut coord = TurboCoordinator {
            app_profile_override: Some(gaming),
            ..Default::default()
        };
        let err = coord.reconcile_all(
            Some("A"),
            schemes.get("A").copied(),
            |_| Err("registry access denied".into()),
            |s, ac, dc| {
                schemes.insert(s.to_string(), (ac, dc));
                Ok(())
            },
        );
        assert!(err.is_err());
        assert_eq!(schemes["A"], (full, efficient));
        assert!(coord.baselines.is_empty());

        // Legacy GUID format (Debug hyphenated) normalizes cleanly to exact hex GUID of scheme A,
        // and never migrates blindly onto an unknown/different scheme B.
        let debug_a = format!("{SUB_PROCESSOR:?}");
        let hex_a = guid_to_hex(&SUB_PROCESSOR);
        assert_eq!(
            normalize_legacy_guid_hex(&debug_a).as_deref(),
            Some(hex_a.as_str())
        );

        let migrated = migrate_legacy_baselines(
            Some(&debug_a),
            Some("2:0"),
            Some("4:0"),
            None,
            Some("other"),
            Some((full, efficient)),
        );
        assert!(!migrated.deferred);
        assert_eq!(migrated.baselines.get(&hex_a), Some(&(full, efficient)));
        assert_eq!(migrated.baselines.len(), 1);

        // Invalid BaseTurboScheme GUID must NOT overwrite any scheme
        let bad_guid = migrate_legacy_baselines(
            Some("not-a-guid"),
            Some("2:0"),
            Some("4:0"),
            None,
            Some(&hex_a),
            Some((full, efficient)),
        );
        assert!(!bad_guid.deferred);
        assert!(bad_guid.baselines.is_empty());

        // Release 1.2.1 upgrade: AutoSaverActive=true, AutoSaverPrevTurbo="efficient", no BaseTurboScheme,
        // and both AC & DC left disabled (0,0) -> migrates onto active scheme and restores efficient on AC!
        let off = encode_turbo_mode("off").unwrap();
        let v121 = migrate_legacy_baselines(
            None,
            None,
            None,
            Some("efficient"),
            Some(&hex_a),
            Some((off, off)),
        );
        assert!(!v121.deferred);
        assert_eq!(v121.baselines.get(&hex_a), Some(&(efficient, efficient)));
        let mut live_121 = BTreeMap::from([(hex_a.clone(), (off, off))]);
        let mut coord_121 = TurboCoordinator {
            baselines: v121.baselines,
            app_profile_override: None,
            auto_saver_active: false,
            auto_saver_disable_turbo: true,
        };
        coord_121
            .reconcile_all(
                Some(&hex_a),
                None,
                |_| Ok(()),
                |s, ac, dc| {
                    live_121.insert(s.to_string(), (ac, dc));
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(live_121[&hex_a], (efficient, efficient));
        assert!(coord_121.baselines.is_empty());

        // Release 1.2.1 upgrade edge cases:
        // 1) AC=(0,0), DC=(2,2700) -> restores ONLY AC to efficient (4,0), preserves DC (2,2700)!
        let ac_only = migrate_legacy_baselines(
            None,
            None,
            None,
            Some("efficient"),
            Some(&hex_a),
            Some((off, (2, 2700))),
        );
        assert!(!ac_only.deferred);
        assert_eq!(ac_only.baselines.get(&hex_a), Some(&(efficient, (2, 2700))));

        // 2) AC=(2,0), DC=(0,0) -> preserves AC (2,0), restores ONLY DC to efficient (4,0)
        let dc_only = migrate_legacy_baselines(
            None,
            None,
            None,
            Some("efficient"),
            Some(&hex_a),
            Some((full, off)),
        );
        assert!(!dc_only.deferred);
        assert_eq!(dc_only.baselines.get(&hex_a), Some(&(full, efficient)));

        // 3) Neither AC nor DC is (0,0) -> no migration needed
        let none_disabled = migrate_legacy_baselines(
            None,
            None,
            None,
            Some("efficient"),
            Some(&hex_a),
            Some((full, (2, 2700))),
        );
        assert!(!none_disabled.deferred);
        assert!(none_disabled.baselines.is_empty());

        // 4) live_active == None (transient read error) -> MUST defer without overwriting or deleting legacy key
        let deferred =
            migrate_legacy_baselines(None, None, None, Some("efficient"), Some(&hex_a), None);
        assert!(deferred.deferred);
        assert!(deferred.baselines.is_empty());
    }

    #[test]
    fn retries_power_scheme_switch_reconciliation_after_transient_failure() {
        let mut last = Some("A".to_string());
        let mut pending = false;
        let mut attempts = 0usize;

        // First switch A -> B fails: last_scheme stays "A" and pending_retry becomes true!
        let ok1 = reconcile_scheme_change_with(
            &mut last,
            &mut pending,
            Some("B".to_string()),
            true,
            || {
                attempts += 1;
                Err("transient power API error".into())
            },
        );
        assert!(!ok1);
        assert_eq!(last.as_deref(), Some("A"));
        assert!(pending);
        assert_eq!(attempts, 1);

        // Second call on B retries and succeeds -> advances last_scheme to "B" and clears pending
        let ok2 = reconcile_scheme_change_with(
            &mut last,
            &mut pending,
            Some("B".to_string()),
            true,
            || {
                attempts += 1;
                Ok(())
            },
        );
        assert!(ok2);
        assert_eq!(last.as_deref(), Some("B"));
        assert!(!pending);
        assert_eq!(attempts, 2);

        // Third call on same scheme B is a no-op
        let ok3 = reconcile_scheme_change_with(
            &mut last,
            &mut pending,
            Some("B".to_string()),
            true,
            || {
                attempts += 1;
                Ok(())
            },
        );
        assert!(!ok3);
        assert_eq!(attempts, 2);

        // Transient active_scheme_guid() == None does not clobber last_scheme
        let ok4 = reconcile_scheme_change_with(&mut last, &mut pending, None, true, || {
            attempts += 1;
            Ok(())
        });
        assert!(!ok4);
        assert_eq!(last.as_deref(), Some("B"));
        assert_eq!(attempts, 2);
    }

    #[test]
    fn recovers_same_scheme_after_exit_failure_and_partial_entry_write() {
        let full = encode_turbo_mode("full").unwrap();
        let gaming = encode_turbo_mode("gaming").unwrap();
        let dc_base = (4, 2700); // Efficient + 2700 MHz cap on battery

        // Helper simulating sequential AC boost, AC freq, DC boost, DC freq writes like apply_turbo_raw_for_scheme
        #[derive(Clone, Copy)]
        enum FailMode {
            None,
            All,
            DcOnly,
            DcOnce,
        }
        let apply_seq = |schemes: &mut BTreeMap<String, TurboAcDc>,
                         writes: &mut usize,
                         fail: &mut FailMode,
                         s: &str,
                         ac: TurboPair,
                         dc: TurboPair|
         -> Result<(), String> {
            let entry = schemes.entry(s.to_string()).or_insert((full, dc_base));
            if matches!(*fail, FailMode::All) {
                return Err("write denied (all)".into());
            }
            entry.0 .0 = ac.0;
            *writes += 1;
            entry.0 .1 = ac.1;
            *writes += 1;
            match *fail {
                FailMode::DcOnly => return Err("write denied (dc)".into()),
                FailMode::DcOnce => {
                    *fail = FailMode::None;
                    return Err("write denied (dc once)".into());
                }
                FailMode::None | FailMode::All => {}
            }
            entry.1 .0 = dc.0;
            *writes += 1;
            entry.1 .1 = dc.1;
            *writes += 1;
            Ok(())
        };

        // --- Scenario 1: Exit fails on DC only (AC restored, DC stuck at Gaming) -> same-scheme retry recovers ---
        let mut schemes = BTreeMap::from([("A".to_string(), (full, dc_base))]);
        let mut coord = TurboCoordinator::default();
        let mut slot = None;
        let mut last = Some("A".to_string());
        let mut pending = false;
        let mut writes = 0usize;
        let mut fail = FailMode::None;

        // Enter Gaming
        apply_app_profile_override_with(&mut slot, Some(gaming), &mut pending, |ov| {
            coord.app_profile_override = ov;
            coord.reconcile_all(
                Some("A"),
                schemes.get("A").copied(),
                |_| Ok(()),
                |s, ac, dc| apply_seq(&mut schemes, &mut writes, &mut fail, s, ac, dc),
            )
        })
        .unwrap();
        assert_eq!(schemes["A"], (gaming, gaming));
        assert!(!pending);

        // Exit with DC denied: AC returns to Full, DC stuck at Gaming, baseline kept & pending_retry set
        fail = FailMode::DcOnly;
        let exit_err = apply_app_profile_override_with(&mut slot, None, &mut pending, |ov| {
            coord.app_profile_override = ov;
            coord.reconcile_all(
                Some("A"),
                schemes.get("A").copied(),
                |_| Ok(()),
                |s, ac, dc| apply_seq(&mut schemes, &mut writes, &mut fail, s, ac, dc),
            )
        });
        assert!(exit_err.is_err());
        assert!(pending);
        assert_eq!(schemes["A"], (full, gaming));
        assert!(coord.baselines.contains_key("A"));

        // Lift failure -> same-scheme check on "A" restores DC to (4, 2700) and clears BaseTurboMap!
        fail = FailMode::None;
        let has_work = coord.has_any_overlay() || !coord.baselines.is_empty();
        assert!(reconcile_scheme_change_with(
            &mut last,
            &mut pending,
            Some("A".to_string()),
            has_work,
            || {
                coord.reconcile_all(
                    Some("A"),
                    schemes.get("A").copied(),
                    |_| Ok(()),
                    |s, ac, dc| apply_seq(&mut schemes, &mut writes, &mut fail, s, ac, dc),
                )
            },
        ));
        assert_eq!(schemes["A"], (full, dc_base));
        assert!(coord.baselines.is_empty());
        assert!(!pending);

        // Subsequent check on same scheme "A" performs ZERO writes!
        let writes_after_recovery = writes;
        let has_work_now = coord.has_any_overlay() || !coord.baselines.is_empty();
        assert!(!reconcile_scheme_change_with(
            &mut last,
            &mut pending,
            Some("A".to_string()),
            has_work_now,
            || {
                coord.reconcile_all(
                    Some("A"),
                    schemes.get("A").copied(),
                    |_| Ok(()),
                    |s, ac, dc| apply_seq(&mut schemes, &mut writes, &mut fail, s, ac, dc),
                )
            },
        ));
        assert_eq!(writes, writes_after_recovery);

        // --- Scenario 2a: Partial write on entry (AC written to Gaming, DC fails once) -> immediate rollback ---
        fail = FailMode::DcOnce;
        let entry_err =
            apply_app_profile_override_with(&mut slot, Some(gaming), &mut pending, |ov| {
                coord.app_profile_override = ov;
                coord.reconcile_all(
                    Some("A"),
                    schemes.get("A").copied(),
                    |_| Ok(()),
                    |s, ac, dc| apply_seq(&mut schemes, &mut writes, &mut fail, s, ac, dc),
                )
            });
        assert!(entry_err.is_err());
        assert_eq!(slot, None);
        assert!(!pending);
        assert_eq!(schemes["A"], (full, dc_base));
        assert!(coord.baselines.is_empty());

        // --- Scenario 2b: Partial write on entry with sustained DC failure -> rollback also fails -> same-scheme retry recovers ---
        fail = FailMode::DcOnly;
        let entry_err2 =
            apply_app_profile_override_with(&mut slot, Some(gaming), &mut pending, |ov| {
                coord.app_profile_override = ov;
                coord.reconcile_all(
                    Some("A"),
                    schemes.get("A").copied(),
                    |_| Ok(()),
                    |s, ac, dc| apply_seq(&mut schemes, &mut writes, &mut fail, s, ac, dc),
                )
            });
        assert!(entry_err2.is_err());
        assert_eq!(slot, None);
        assert!(pending);
        assert!(coord.baselines.contains_key("A"));

        // Lift failure -> same-scheme retry finishes cleanly and clears BaseTurboMap
        fail = FailMode::None;
        assert!(reconcile_scheme_change_with(
            &mut last,
            &mut pending,
            Some("A".to_string()),
            true,
            || {
                coord.reconcile_all(
                    Some("A"),
                    schemes.get("A").copied(),
                    |_| Ok(()),
                    |s, ac, dc| apply_seq(&mut schemes, &mut writes, &mut fail, s, ac, dc),
                )
            },
        ));
        assert_eq!(schemes["A"], (full, dc_base));
        assert!(coord.baselines.is_empty());
        assert!(!pending);

        let writes_after_2b = writes;
        assert!(!reconcile_scheme_change_with(
            &mut last,
            &mut pending,
            Some("A".to_string()),
            false,
            || {
                coord.reconcile_all(
                    Some("A"),
                    schemes.get("A").copied(),
                    |_| Ok(()),
                    |s, ac, dc| apply_seq(&mut schemes, &mut writes, &mut fail, s, ac, dc),
                )
            },
        ));
        assert_eq!(writes, writes_after_2b);

        // --- Scenario 3: Pending retry respects newer Auto-Saver state instead of overwriting it ---
        apply_app_profile_override_with(&mut slot, Some(gaming), &mut pending, |ov| {
            coord.app_profile_override = ov;
            coord.reconcile_all(
                Some("A"),
                schemes.get("A").copied(),
                |_| Ok(()),
                |s, ac, dc| apply_seq(&mut schemes, &mut writes, &mut fail, s, ac, dc),
            )
        })
        .unwrap();
        fail = FailMode::All;
        assert!(
            apply_app_profile_override_with(&mut slot, None, &mut pending, |ov| {
                coord.app_profile_override = ov;
                coord.reconcile_all(
                    Some("A"),
                    schemes.get("A").copied(),
                    |_| Ok(()),
                    |s, ac, dc| apply_seq(&mut schemes, &mut writes, &mut fail, s, ac, dc),
                )
            })
            .is_err()
        );
        assert!(pending);

        // User unplugs charger -> Auto-Saver activates before retry runs
        coord.auto_saver_active = true;
        coord.auto_saver_disable_turbo = true;
        fail = FailMode::None;
        assert!(reconcile_scheme_change_with(
            &mut last,
            &mut pending,
            Some("A".to_string()),
            true,
            || {
                coord.reconcile_all(
                    Some("A"),
                    schemes.get("A").copied(),
                    |_| Ok(()),
                    |s, ac, dc| apply_seq(&mut schemes, &mut writes, &mut fail, s, ac, dc),
                )
            },
        ));
        // AC returned to Full, DC honors newer Auto-Saver (0,0), baseline kept until Auto-Saver ends
        assert_eq!(schemes["A"], (full, (0, 0)));
        assert!(coord.baselines.contains_key("A"));
        assert!(!pending);
    }

    #[test]
    fn requires_all_four_turbo_reads_and_reconciles_scheme_switch_during_active_game() {
        // Any missing read (including PROCFREQMAX) must return None instead of silently substituting 0
        assert_eq!(
            read_turbo_raw_from(None, Some(0), Some(4), Some(2700)),
            None
        );
        assert_eq!(
            read_turbo_raw_from(Some(2), None, Some(4), Some(2700)),
            None
        );
        assert_eq!(
            read_turbo_raw_from(Some(2), Some(0), None, Some(2700)),
            None
        );
        assert_eq!(read_turbo_raw_from(Some(2), Some(0), Some(4), None), None);
        // Genuine 0 (no cap) is preserved cleanly
        assert_eq!(
            read_turbo_raw_from(Some(2), Some(0), Some(4), Some(0)),
            Some(((2, 0), (4, 0)))
        );
        assert_eq!(
            read_turbo_raw_from(Some(2), Some(0), Some(4), Some(2700)),
            Some(((2, 0), (4, 2700)))
        );

        // Switching power plan A -> B while Gaming profile is STILL active:
        // A is immediately restored to (Full, Efficient) and B receives (Gaming, Gaming).
        let full = encode_turbo_mode("full").unwrap();
        let efficient = encode_turbo_mode("efficient").unwrap();
        let gaming = encode_turbo_mode("gaming").unwrap();
        let mut schemes = BTreeMap::from([
            ("A".to_string(), (full, efficient)),
            ("B".to_string(), (efficient, (4, 2700))),
        ]);
        let mut coord = TurboCoordinator {
            app_profile_override: Some(gaming),
            ..Default::default()
        };
        coord
            .reconcile_all(
                Some("A"),
                schemes.get("A").copied(),
                |_| Ok(()),
                |s, ac, dc| {
                    schemes.insert(s.to_string(), (ac, dc));
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(schemes["A"], (gaming, gaming));

        // Still inside game: user switches plan to B
        coord
            .reconcile_all(
                Some("B"),
                schemes.get("B").copied(),
                |_| Ok(()),
                |s, ac, dc| {
                    schemes.insert(s.to_string(), (ac, dc));
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(schemes["A"], (full, efficient));
        assert_eq!(schemes["B"], (gaming, gaming));

        // Exit game: B returns to (Efficient, 2700 MHz)
        coord.app_profile_override = None;
        coord
            .reconcile_all(
                Some("B"),
                schemes.get("B").copied(),
                |_| Ok(()),
                |s, ac, dc| {
                    schemes.insert(s.to_string(), (ac, dc));
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(schemes["A"], (full, efficient));
        assert_eq!(schemes["B"], (efficient, (4, 2700)));
        assert!(coord.baselines.is_empty());
    }
}
