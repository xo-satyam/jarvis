//! System monitors (Plan §9).
//!
//! Battery / CPU / RAM snapshots via the `sysinfo` crate (cross-platform) plus
//! the safe-autonomous-action rules (Plan §9.3): JARVIS recommends, never
//! auto-executes destructive actions. Event-driven OS watchers (FSEvents /
//! inotify / power notifications) are wired by the Tauri shell; the threshold
//! logic that decides what to surface is pure and tested here.

use sysinfo::System;

#[derive(Debug, Clone, Copy)]
pub struct BatterySnapshot {
    pub percent: u8,
    pub on_ac: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct SystemSnapshot {
    pub cpu_percent: f32,
    pub used_ram_gb: f32,
    pub total_ram_gb: f32,
}

/// Read a system snapshot. `sysinfo` needs two CPU samples for an accurate
/// reading; for a one-shot we refresh once (good enough for a spoken summary).
pub fn system_snapshot() -> SystemSnapshot {
    let mut sys = System::new();
    sys.refresh_memory();
    sys.refresh_cpu_usage();
    let total = sys.total_memory() as f32 / 1024.0 / 1024.0 / 1024.0;
    let used = sys.used_memory() as f32 / 1024.0 / 1024.0 / 1024.0;
    let cpu = sys.global_cpu_info().cpu_usage();
    SystemSnapshot { cpu_percent: cpu, used_ram_gb: used, total_ram_gb: total }
}

/// Battery snapshot via the OS. macOS uses `pmset -g batt`; other platforms
/// return None until wired. Tests cover the recommendation logic below.
pub fn battery_snapshot() -> Option<BatterySnapshot> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("pmset").args(["-g", "batt"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        // e.g. "...drawing from 'AC Power'\n -InternalBattery-0 ... 85%; charging; ..."
        let percent = text
            .split('%')
            .next()
            .and_then(|s| s.rsplit(|c: char| !c.is_ascii_digit()).next())
            .and_then(|s| s.parse::<u8>().ok())?;
        let on_ac = text.contains("AC Power") || text.contains("charging") || text.contains("charged");
        return Some(BatterySnapshot { percent, on_ac });
    }
    #[allow(unreachable_code)]
    None
}

/// A recommendation JARVIS may surface (never auto-executed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recommendation {
    PowerSaving,
    HighCpu { hint: String },
    HighRam { hint: String },
    DiskCleanup,
    None,
}

/// Decide what (if anything) to recommend from current metrics (Plan §9.3).
pub fn recommend(
    battery_pct: Option<u8>,
    cpu_pct: f32,
    ram_pct: f32,
    disk_pct: f32,
) -> Recommendation {
    if disk_pct > 95.0 {
        return Recommendation::DiskCleanup;
    }
    if let Some(b) = battery_pct {
        if b < 10 {
            return Recommendation::PowerSaving;
        }
    }
    if cpu_pct > 90.0 {
        return Recommendation::HighCpu { hint: "a process is using most of the CPU".into() };
    }
    if ram_pct > 90.0 {
        return Recommendation::HighRam { hint: "memory is nearly full".into() };
    }
    Recommendation::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_battery_recommends_power_saving() {
        assert_eq!(recommend(Some(8), 10.0, 30.0, 40.0), Recommendation::PowerSaving);
    }

    #[test]
    fn high_cpu_recommends() {
        assert!(matches!(recommend(Some(80), 95.0, 30.0, 40.0), Recommendation::HighCpu { .. }));
    }

    #[test]
    fn disk_full_takes_priority() {
        assert_eq!(recommend(Some(5), 99.0, 99.0, 96.0), Recommendation::DiskCleanup);
    }

    #[test]
    fn nominal_recommends_nothing() {
        assert_eq!(recommend(Some(80), 20.0, 30.0, 40.0), Recommendation::None);
    }

    #[test]
    fn snapshot_returns_sane_values() {
        let s = system_snapshot();
        assert!(s.total_ram_gb > 0.0);
    }
}
