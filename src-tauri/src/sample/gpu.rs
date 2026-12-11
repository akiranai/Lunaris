//! Graphics card readings. Each source reports the cards it can see; a source
//! that fails simply reports none, and the sample goes on without them.

use super::hwmon::{hwmons, temp_c};
use super::{read_trim, read_u64};
use serde::Serialize;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuKind {
    Discrete,
    Integrated,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Gpu {
    pub name: String,
    pub kind: GpuKind,
    pub load_pct: Option<f32>,
    pub temp_c: Option<f32>,
    pub watts: Option<f32>,
    pub clock_mhz: Option<f32>,
    pub vram_used_mb: Option<u64>,
    pub vram_total_mb: Option<u64>,
    pub volts: Option<f32>,
    /// The card's own power limit in watts, when the driver says one (the Overview shows "draw / limit").
    pub power_limit_w: Option<f32>,
}

/// A power limit written in micro-watts ("320000000"); "[N/A]", empty text, junk and zero are no limit.
pub fn parse_limit_micro_w(text: &str) -> Option<f32> {
    text.trim().parse::<u64>().ok().filter(|w| *w > 0).map(|w| w as f32 / 1_000_000.0)
}

pub trait GpuSource: Send {
    fn read(&mut self) -> Vec<Gpu>;
}

const MB: u64 = 1024 * 1024;
/// An AMD card with at least this much dedicated memory counts as discrete;
/// integrated graphics only carve a small slice out of main memory.
const DISCRETE_MIN_VRAM: u64 = 3 * 1024 * MB;
const RETRY_EVERY: Duration = Duration::from_secs(30);

/// amdgpu cards, read from sysfs.
pub struct AmdSysfsSource {
    root: PathBuf,
}

impl AmdSysfsSource {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }
}

impl GpuSource for AmdSysfsSource {
    fn read(&mut self) -> Vec<Gpu> {
        hwmons(&self.root)
            .into_iter()
            .filter(|h| h.name == "amdgpu")
            .map(|h| {
                let dev = h.dir.join("device");
                let vram_total = read_u64(&dev.join("mem_info_vram_total"));
                let micro_watts = read_u64(&h.dir.join("power1_input")).or_else(|| read_u64(&h.dir.join("power1_average")));
                Gpu {
                    name: read_trim(&dev.join("product_name")).filter(|n| !n.is_empty()).unwrap_or_else(|| "AMD Radeon Graphics".to_string()),
                    kind: if vram_total.is_some_and(|t| t >= DISCRETE_MIN_VRAM) { GpuKind::Discrete } else { GpuKind::Integrated },
                    load_pct: read_u64(&dev.join("gpu_busy_percent")).map(|p| p.min(100) as f32),
                    temp_c: temp_c(&h, 1),
                    watts: micro_watts.map(|w| w as f32 / 1_000_000.0),
                    clock_mhz: read_u64(&h.dir.join("freq1_input")).map(|hz| hz as f32 / 1_000_000.0),
                    vram_used_mb: read_u64(&dev.join("mem_info_vram_used")).map(|b| b / MB),
                    vram_total_mb: vram_total.map(|b| b / MB),
                    volts: read_u64(&h.dir.join("in0_input")).map(|mv| mv as f32 / 1000.0),
                    power_limit_w: read_trim(&h.dir.join("power1_cap")).and_then(|t| parse_limit_micro_w(&t)),
                }
            })
            .collect()
    }
}

/// NVIDIA cards through the driver's management library. The library is
/// loaded only when first needed; if it is missing or fails, there are simply
/// no NVIDIA cards, and loading is retried at most every 30 seconds.
pub struct NvmlSource {
    nvml: Option<nvml_wrapper::Nvml>,
    next_try: Option<Instant>,
}

impl NvmlSource {
    pub fn new() -> Self {
        Self { nvml: None, next_try: None }
    }

    fn read_cards(nvml: &nvml_wrapper::Nvml) -> Result<Vec<Gpu>, nvml_wrapper::error::NvmlError> {
        use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
        let mut out = Vec::new();
        for i in 0..nvml.device_count()? {
            let d = nvml.device_by_index(i)?;
            let mem = d.memory_info().ok();
            out.push(Gpu {
                name: d.name()?,
                kind: GpuKind::Discrete,
                load_pct: d.utilization_rates().ok().map(|u| u.gpu as f32),
                temp_c: d.temperature(TemperatureSensor::Gpu).ok().map(|t| t as f32),
                watts: d.power_usage().ok().map(|mw| mw as f32 / 1000.0),
                clock_mhz: d.clock_info(Clock::Graphics).ok().map(|m| m as f32),
                vram_used_mb: mem.as_ref().map(|m| m.used / MB),
                vram_total_mb: mem.as_ref().map(|m| m.total / MB),
                volts: None,
                power_limit_w: d.enforced_power_limit().ok().filter(|mw| *mw > 0).map(|mw| mw as f32 / 1000.0),
            });
        }
        Ok(out)
    }
}

impl Default for NvmlSource {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuSource for NvmlSource {
    fn read(&mut self) -> Vec<Gpu> {
        if self.nvml.is_none() {
            if self.next_try.is_some_and(|t| Instant::now() < t) {
                return Vec::new();
            }
            self.next_try = Some(Instant::now() + RETRY_EVERY);
            self.nvml = nvml_wrapper::Nvml::init().ok();
        }
        let Some(nvml) = &self.nvml else { return Vec::new() };
        match Self::read_cards(nvml) {
            Ok(cards) => cards,
            Err(_) => {
                // driver reloaded or went away: start over at the next retry
                self.nvml = None;
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::*;
    use super::*;

    #[test]
    fn amd_sysfs_reads_fixture() {
        let g = AmdSysfsSource::new(fixture("sysroot-amd")).read();
        assert_eq!(
            g,
            vec![Gpu {
                name: "AMD Radeon Graphics".into(),
                kind: GpuKind::Integrated,
                load_pct: Some(7.0),
                temp_c: Some(45.0),
                watts: Some(12.0),
                clock_mhz: Some(1800.0),
                vram_used_mb: Some(512),
                vram_total_mb: Some(2048),
                volts: Some(1.25),
                power_limit_w: None,
            }]
        );
    }

    #[test]
    fn amd_big_card_is_discrete_and_average_power_is_used() {
        let t = temp_copy("sysroot-amd");
        let h = "sys/class/hwmon/hwmon3";
        std::fs::remove_file(t.path().join(h).join("power1_input")).unwrap();
        put(t.path(), &format!("{h}/power1_average"), "30000000\n");
        put(t.path(), &format!("{h}/device/mem_info_vram_total"), "17163091968\n");
        put(t.path(), &format!("{h}/device/product_name"), "Test Card\n");
        let g = AmdSysfsSource::new(t.path().to_path_buf()).read();
        assert_eq!((g[0].kind, g[0].watts, g[0].name.as_str()), (GpuKind::Discrete, Some(30.0), "Test Card"));
    }

    #[test]
    fn the_power_limit_is_read_when_present_and_absent_otherwise() {
        let t = temp_copy("sysroot-amd");
        put(t.path(), "sys/class/hwmon/hwmon3/power1_cap", "45000000\n");
        assert_eq!(AmdSysfsSource::new(t.path().to_path_buf()).read()[0].power_limit_w, Some(45.0));
        put(t.path(), "sys/class/hwmon/hwmon3/power1_cap", "[N/A]\n");
        assert_eq!(AmdSysfsSource::new(t.path().to_path_buf()).read()[0].power_limit_w, None);
        assert_eq!(parse_limit_micro_w("320000000"), Some(320.0));
        for bad in ["[N/A]", "", "0", "-5", "abc", "N/A"] {
            assert_eq!(parse_limit_micro_w(bad), None, "{bad}");
        }
    }

    #[test]
    fn amd_missing_files_are_absent_not_errors() {
        assert!(AmdSysfsSource::new(fixture("sysroot-minimal")).read().is_empty());
        let t = temp_copy("sysroot-amd");
        std::fs::remove_dir_all(t.path().join("sys/class/hwmon/hwmon3/device")).unwrap();
        let g = AmdSysfsSource::new(t.path().to_path_buf()).read();
        assert_eq!((g[0].load_pct, g[0].vram_total_mb, g[0].temp_c), (None, None, Some(45.0)));
    }
}
